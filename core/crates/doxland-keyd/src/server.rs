use std::io;
use std::os::fd::OwnedFd;

use doxland_seal::Principal;
use doxland_seal::proto::{self, LENGTH_LEN, Status, Writer};
use rustix::buffer::spare_capacity;
use rustix::event::epoll::{self, CreateFlags, Event, EventData, EventFlags};
use rustix::io::Errno;
use rustix::net::{SocketFlags, accept_with, sockopt::socket_peercred};
use rustix::time::Timespec;
use zeroize::Zeroize;

use crate::config::Config;
use crate::engine::{Caller, Engine};
use crate::log;
use crate::sys::{Arena, Class, Slot};

pub const CONNECTIONS_MAX: usize = 256;
pub const PER_PRINCIPAL_MAX: usize = 64;
pub const IDLE_SECONDS: u64 = 300;
pub const RATE_PER_SECOND: u32 = 4_096;
const WAKE: u64 = u64::MAX;
const LISTENER_BASE: u64 = 1 << 32;
const OPERATOR: u8 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Service(Option<Principal>),
    Admin,
}

#[derive(Debug)]
pub struct Listener {
    pub fd: OwnedFd,
    pub role: Role,
}

#[derive(Debug, Clone)]
pub enum Auth {
    Production(Config),
    Qa { uid: u32 },
}

impl Auth {
    fn resolve(&self, role: Role, uid: u32) -> Option<Caller> {
        match (self, role) {
            (Auth::Production(config), Role::Admin) => {
                config.is_operator(uid).then_some(Caller::Operator)
            }
            (Auth::Production(config), Role::Service(None)) => {
                config.principal_of(uid).map(Caller::Service)
            }
            (Auth::Qa { uid: own }, Role::Admin) => (uid == *own).then_some(Caller::Operator),
            (Auth::Qa { uid: own }, Role::Service(Some(principal))) => {
                (uid == *own).then_some(Caller::Service(principal))
            }
            _ => None,
        }
    }
}

fn caller_key(caller: Caller) -> u8 {
    match caller {
        Caller::Service(principal) => principal.id(),
        Caller::Operator => OPERATOR,
    }
}

struct Conn {
    fd: OwnedFd,
    caller: Caller,
    input: Slot,
    filled: usize,
    output: Slot,
    sent: usize,
    pending: usize,
    last: u64,
    window: u64,
    count: u32,
    closing: bool,
    writing: bool,
}

pub struct Server<'a> {
    epoll: OwnedFd,
    listeners: Vec<Listener>,
    conns: Vec<Option<Conn>>,
    auth: Auth,
    arena: Arena,
    engine: &'a mut Engine,
    clock: &'a dyn Fn() -> u64,
    rejected: u64,
}

impl core::fmt::Debug for Server<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Server")
            .field("listeners", &self.listeners.len())
            .field("rejected", &self.rejected)
            .finish_non_exhaustive()
    }
}

fn would_block(error: Errno) -> bool {
    error == Errno::AGAIN || error == Errno::WOULDBLOCK
}

impl<'a> Server<'a> {
    pub fn new(
        engine: &'a mut Engine,
        arena: Arena,
        listeners: Vec<Listener>,
        auth: Auth,
        wake: &OwnedFd,
        clock: &'a dyn Fn() -> u64,
    ) -> io::Result<Server<'a>> {
        let epoll = epoll::create(CreateFlags::CLOEXEC)?;
        epoll::add(&epoll, wake, EventData::new_u64(WAKE), EventFlags::IN)?;
        for (index, listener) in listeners.iter().enumerate() {
            rustix::fs::fcntl_setfl(&listener.fd, rustix::fs::OFlags::NONBLOCK)?;
            let token =
                LISTENER_BASE + u64::try_from(index).map_err(|_| io::ErrorKind::InvalidInput)?;
            epoll::add(
                &epoll,
                &listener.fd,
                EventData::new_u64(token),
                EventFlags::IN,
            )?;
        }
        Ok(Server {
            epoll,
            listeners,
            conns: (0..CONNECTIONS_MAX).map(|_| None).collect(),
            auth,
            arena,
            engine,
            clock,
            rejected: 0,
        })
    }

    pub fn run(&mut self) -> io::Result<()> {
        let mut events: Vec<Event> = Vec::with_capacity(64);
        let tick = Timespec {
            tv_sec: 1,
            tv_nsec: 0,
        };
        loop {
            events.clear();
            match epoll::wait(&self.epoll, spare_capacity(&mut events), Some(&tick)) {
                Ok(_) => {}
                Err(error) if error == Errno::INTR => continue,
                Err(error) => return Err(error.into()),
            }
            let now = (self.clock)();
            for event in events.drain(..) {
                let token = event.data.u64();
                if token == WAKE {
                    self.shutdown();
                    return Ok(());
                }
                if token >= LISTENER_BASE {
                    let index = usize::try_from(token - LISTENER_BASE).unwrap_or(usize::MAX);
                    self.accept(index, now);
                } else if let Ok(index) = usize::try_from(token) {
                    self.on_conn(index, event.flags, now);
                }
            }
            self.engine.maintain(now);
            self.reap_idle(now);
        }
    }

    fn shutdown(&mut self) {
        for index in 0..self.conns.len() {
            self.close(index);
        }
        self.engine.seal();
        log::event(
            "info",
            "stopped",
            &[("rejected", &self.rejected.to_string())],
        );
    }

    fn count(&self, key: u8) -> usize {
        self.conns
            .iter()
            .flatten()
            .filter(|conn| caller_key(conn.caller) == key)
            .count()
    }

    fn publish_count(&mut self, key: u8) {
        let count = u16::try_from(self.count(key)).unwrap_or(u16::MAX);
        self.engine.set_connections(key, count);
    }

    fn accept(&mut self, index: usize, now: u64) {
        let Some(role) = self.listeners.get(index).map(|listener| listener.role) else {
            return;
        };
        loop {
            let accepted = accept_with(
                &self.listeners[index].fd,
                SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
            );
            let fd = match accepted {
                Ok(fd) => fd,
                Err(error) if error == Errno::INTR || error == Errno::CONNABORTED => continue,
                Err(_) => return,
            };
            let caller = socket_peercred(&fd)
                .ok()
                .and_then(|cred| self.auth.resolve(role, cred.uid.as_raw()));
            let Some(caller) = caller else {
                self.rejected += 1;
                continue;
            };
            let key = caller_key(caller);
            let total = self.conns.iter().flatten().count();
            let free = self.conns.iter().position(Option::is_none);
            let buffers = self.arena.available(Class::Buffer) >= 2;
            let (Some(slot), true, true) = (
                free,
                total < CONNECTIONS_MAX,
                self.count(key) < PER_PRINCIPAL_MAX && buffers,
            ) else {
                self.rejected += 1;
                continue;
            };
            let (Some(input), Some(output)) = (
                self.arena.take(Class::Buffer),
                self.arena.take(Class::Buffer),
            ) else {
                self.rejected += 1;
                continue;
            };
            let token = u64::try_from(slot).unwrap_or(WAKE);
            if epoll::add(
                &self.epoll,
                &fd,
                EventData::new_u64(token),
                EventFlags::IN | EventFlags::RDHUP,
            )
            .is_err()
            {
                continue;
            }
            self.conns[slot] = Some(Conn {
                fd,
                caller,
                input,
                filled: 0,
                output,
                sent: 0,
                pending: 0,
                last: now,
                window: now,
                count: 0,
                closing: false,
                writing: false,
            });
            self.publish_count(key);
        }
    }

    fn close(&mut self, index: usize) {
        if let Some(conn) = self.conns.get_mut(index).and_then(Option::take) {
            let key = caller_key(conn.caller);
            let _ = epoll::delete(&self.epoll, &conn.fd);
            drop(conn);
            self.publish_count(key);
        }
    }

    fn reap_idle(&mut self, now: u64) {
        let idle: Vec<usize> = self
            .conns
            .iter()
            .enumerate()
            .filter_map(|(index, conn)| {
                conn.as_ref()
                    .filter(|c| now.saturating_sub(c.last) >= IDLE_SECONDS)
                    .map(|_| index)
            })
            .collect();
        for index in idle {
            self.close(index);
        }
    }

    fn drop_services(&mut self) {
        let services: Vec<usize> = self
            .conns
            .iter()
            .enumerate()
            .filter_map(|(index, conn)| {
                conn.as_ref()
                    .filter(|c| matches!(c.caller, Caller::Service(_)))
                    .map(|_| index)
            })
            .collect();
        for index in services {
            self.close(index);
        }
    }

    fn on_conn(&mut self, index: usize, flags: EventFlags, now: u64) {
        let mut sealed = false;
        let keep = match self.conns.get_mut(index) {
            Some(Some(conn)) => {
                conn.last = now;
                if flags.contains(EventFlags::ERR) {
                    false
                } else {
                    let ok = service_conn(conn, self.engine, now, &mut sealed);
                    let wants = conn.pending > conn.sent;
                    if ok && wants != conn.writing {
                        conn.writing = wants;
                        let interest = if wants {
                            EventFlags::IN | EventFlags::OUT | EventFlags::RDHUP
                        } else {
                            EventFlags::IN | EventFlags::RDHUP
                        };
                        let token = u64::try_from(index).unwrap_or(WAKE);
                        epoll::modify(&self.epoll, &conn.fd, EventData::new_u64(token), interest)
                            .is_ok()
                    } else {
                        ok
                    }
                }
            }
            _ => return,
        };
        if !keep {
            self.close(index);
        }
        if sealed {
            self.drop_services();
            log::event("info", "sealed", &[("by", "operator")]);
        }
    }
}

fn flush(conn: &mut Conn) -> bool {
    while conn.sent < conn.pending {
        match rustix::io::write(&conn.fd, &conn.output[conn.sent..conn.pending]) {
            Ok(0) => return false,
            Ok(n) => conn.sent += n,
            Err(error) if error == Errno::INTR => {}
            Err(error) if would_block(error) => return true,
            Err(_) => return false,
        }
    }
    conn.output[..conn.pending].zeroize();
    conn.sent = 0;
    conn.pending = 0;
    true
}

fn service_conn(conn: &mut Conn, engine: &mut Engine, now: u64, sealed: &mut bool) -> bool {
    if !flush(conn) {
        return false;
    }
    loop {
        if conn.pending > 0 {
            return true;
        }
        if conn.closing {
            return false;
        }
        if !frames(conn, engine, now, sealed) {
            return false;
        }
        if conn.pending > 0 {
            if !flush(conn) {
                return false;
            }
            continue;
        }
        if conn.filled == conn.input.len() {
            return false;
        }
        match rustix::io::read(&conn.fd, &mut conn.input[conn.filled..]) {
            Ok(0) => return false,
            Ok(n) => conn.filled += n,
            Err(error) if error == Errno::INTR => {}
            Err(error) if would_block(error) => return true,
            Err(_) => return false,
        }
    }
}

fn frames(conn: &mut Conn, engine: &mut Engine, now: u64, sealed: &mut bool) -> bool {
    if conn.filled < LENGTH_LEN {
        return true;
    }
    let prefix = [conn.input[0], conn.input[1], conn.input[2], conn.input[3]];
    let Ok(len) = proto::frame_len(prefix) else {
        conn.pending = Writer::response(&mut conn.output, Status::Malformed, 0)
            .finish()
            .unwrap_or(0);
        conn.closing = true;
        return conn.pending > 0;
    };
    let end = LENGTH_LEN + len;
    if conn.filled < end {
        return true;
    }
    if now != conn.window {
        conn.window = now;
        conn.count = 0;
    }
    conn.count = conn.count.saturating_add(1);
    let outcome = if conn.count > RATE_PER_SECOND {
        let id = proto::request_id(&conn.input[LENGTH_LEN..end]);
        let len = Writer::response(&mut conn.output, Status::Busy, id)
            .finish()
            .unwrap_or(0);
        crate::engine::Outcome {
            len,
            close: false,
            sealed: false,
        }
    } else {
        engine.handle(conn.caller, &conn.input[LENGTH_LEN..end], &mut conn.output)
    };
    let filled = conn.filled;
    conn.input.copy_within(end..filled, 0);
    conn.filled = filled - end;
    conn.input[conn.filled..filled].zeroize();
    conn.pending = outcome.len;
    conn.sent = 0;
    conn.closing |= outcome.close;
    *sealed |= outcome.sealed;
    outcome.len > 0 || !outcome.close
}

pub fn wake_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let (a, b) = rustix::net::socketpair(
        rustix::net::AddressFamily::UNIX,
        rustix::net::SocketType::STREAM,
        rustix::net::SocketFlags::CLOEXEC,
        None,
    )?;
    Ok((a, b))
}
