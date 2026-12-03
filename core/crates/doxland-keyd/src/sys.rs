use core::fmt;
use core::ops::{Deref, DerefMut};
use core::ptr::NonNull;
use std::cell::RefCell;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd};
use std::rc::Rc;

use rustix::mm::{
    Advice, MapFlags, MprotectFlags, ProtFlags, madvise, mmap, mmap_anonymous, mprotect, munmap,
};
use zeroize::Zeroize;

pub const BUFFER_LEN: usize = 33_792;
pub const REGION_LEN: usize = 196_608;
pub const KEY_SLOT_LEN: usize = 64;
pub const REGIONS: usize = 3;
pub const KEY_SLOTS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaKind {
    Secretmem,
    Anonymous,
}

impl ArenaKind {
    pub const fn byte(self) -> u8 {
        match self {
            ArenaKind::Secretmem => 1,
            ArenaKind::Anonymous => 2,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            ArenaKind::Secretmem => "secretmem",
            ArenaKind::Anonymous => "anonymous",
        }
    }
}

struct Mapping {
    base: NonNull<u8>,
    total: usize,
    page: usize,
    usable: usize,
    kind: ArenaKind,
}

fn round_up(value: usize, to: usize) -> usize {
    value.div_ceil(to) * to
}

fn secret_fd() -> io::Result<OwnedFd> {
    let raw = unsafe { libc::syscall(libc::SYS_memfd_secret, libc::O_CLOEXEC) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = i32::try_from(raw).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

impl Mapping {
    fn new(usable: usize, prefer_secret: bool) -> io::Result<Mapping> {
        let page = rustix::param::page_size();
        let usable = round_up(usable, page);
        let total = usable + 2 * page;
        if prefer_secret && let Ok(mapping) = Mapping::secret(usable, total, page) {
            return Ok(mapping);
        }
        Mapping::anonymous(usable, total, page)
    }

    fn secret(usable: usize, total: usize, page: usize) -> io::Result<Mapping> {
        let fd = secret_fd()?;
        rustix::fs::ftruncate(
            &fd,
            u64::try_from(total).map_err(|_| io::ErrorKind::InvalidInput)?,
        )?;
        let ptr = unsafe {
            mmap(
                core::ptr::null_mut(),
                total,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &fd,
                0,
            )?
        };
        drop(fd);
        Mapping::guard(ptr, usable, total, page, ArenaKind::Secretmem)
    }

    fn anonymous(usable: usize, total: usize, page: usize) -> io::Result<Mapping> {
        let ptr = unsafe {
            mmap_anonymous(
                core::ptr::null_mut(),
                total,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::PRIVATE,
            )?
        };
        let advised = unsafe {
            madvise(ptr, total, Advice::LinuxDontDump)
                .and_then(|()| madvise(ptr, total, Advice::LinuxWipeOnFork))
        };
        if let Err(error) = advised {
            unsafe {
                let _ = munmap(ptr, total);
            }
            return Err(error.into());
        }
        Mapping::guard(ptr, usable, total, page, ArenaKind::Anonymous)
    }

    fn guard(
        ptr: *mut core::ffi::c_void,
        usable: usize,
        total: usize,
        page: usize,
        kind: ArenaKind,
    ) -> io::Result<Mapping> {
        let guarded = unsafe {
            mprotect(ptr, page, MprotectFlags::empty()).and_then(|()| {
                mprotect(
                    ptr.cast::<u8>().add(page + usable).cast(),
                    page,
                    MprotectFlags::empty(),
                )
            })
        };
        let Some(base) = NonNull::new(ptr.cast::<u8>()) else {
            return Err(io::ErrorKind::OutOfMemory.into());
        };
        let mapping = Mapping {
            base,
            total,
            page,
            usable,
            kind,
        };
        guarded?;
        Ok(mapping)
    }

    fn start(&self) -> *mut u8 {
        unsafe { self.base.as_ptr().add(self.page) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let usable = unsafe { core::slice::from_raw_parts_mut(self.start(), self.usable) };
        usable.zeroize();
        unsafe {
            let _ = munmap(self.base.as_ptr().cast(), self.total);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Buffer,
    Region,
    Key,
}

struct Pool {
    offset: usize,
    size: usize,
    free: RefCell<Vec<usize>>,
}

struct Shared {
    mapping: Mapping,
    pools: [Pool; 3],
}

impl Shared {
    fn pool(&self, class: Class) -> &Pool {
        match class {
            Class::Buffer => &self.pools[0],
            Class::Region => &self.pools[1],
            Class::Key => &self.pools[2],
        }
    }
}

#[derive(Clone)]
pub struct Arena {
    shared: Rc<Shared>,
}

impl fmt::Debug for Arena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Arena")
            .field("kind", &self.shared.mapping.kind)
            .field("bytes", &self.shared.mapping.usable)
            .finish()
    }
}

impl Arena {
    pub fn new(buffers: usize, prefer_secret: bool) -> io::Result<Arena> {
        let sizes = [
            (BUFFER_LEN, buffers),
            (REGION_LEN, REGIONS),
            (KEY_SLOT_LEN, KEY_SLOTS),
        ];
        let mut offset = 0usize;
        let mut layout = Vec::with_capacity(3);
        for (size, count) in sizes {
            layout.push((offset, size, count));
            offset += size * count;
        }
        let mapping = Mapping::new(offset, prefer_secret)?;
        let pool = |(offset, size, count): (usize, usize, usize)| Pool {
            offset,
            size,
            free: RefCell::new((0..count).rev().collect()),
        };
        Ok(Arena {
            shared: Rc::new(Shared {
                mapping,
                pools: [pool(layout[0]), pool(layout[1]), pool(layout[2])],
            }),
        })
    }

    pub fn kind(&self) -> ArenaKind {
        self.shared.mapping.kind
    }

    pub fn bytes(&self) -> usize {
        self.shared.mapping.usable
    }

    pub fn take(&self, class: Class) -> Option<Slot> {
        let pool = self.shared.pool(class);
        let index = pool.free.borrow_mut().pop()?;
        let ptr = unsafe {
            NonNull::new_unchecked(
                self.shared
                    .mapping
                    .start()
                    .add(pool.offset + index * pool.size),
            )
        };
        Some(Slot {
            shared: Rc::clone(&self.shared),
            class,
            index,
            ptr,
            len: pool.size,
        })
    }

    pub fn available(&self, class: Class) -> usize {
        self.shared.pool(class).free.borrow().len()
    }
}

pub struct Slot {
    shared: Rc<Shared>,
    class: Class,
    index: usize,
    ptr: NonNull<u8>,
    len: usize,
}

impl fmt::Debug for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Slot({:?} {} bytes, redacted)", self.class, self.len)
    }
}

impl Deref for Slot {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        unsafe { core::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl DerefMut for Slot {
    fn deref_mut(&mut self) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.deref_mut().zeroize();
        self.shared
            .pool(self.class)
            .free
            .borrow_mut()
            .push(self.index);
    }
}

pub fn adopt_listener(raw: i32) -> io::Result<OwnedFd> {
    if raw < 3 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let borrowed = unsafe { std::os::fd::BorrowedFd::borrow_raw(raw) };
    let stat = rustix::fs::fstat(borrowed)?;
    let is_socket =
        rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::Socket;
    let listening = rustix::net::sockopt::socket_acceptconn(borrowed)?;
    let domain = rustix::net::sockopt::socket_domain(borrowed)?;
    let kind = rustix::net::sockopt::socket_type(borrowed)?;
    if !is_socket
        || !listening
        || domain != rustix::net::AddressFamily::UNIX
        || kind != rustix::net::SocketType::STREAM
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "an inherited descriptor is not a listening unix stream socket",
        ));
    }
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    rustix::io::fcntl_setfd(&owned, rustix::io::FdFlags::CLOEXEC)?;
    Ok(owned)
}

pub fn termination_signals() -> io::Result<OwnedFd> {
    let fd = unsafe {
        let mut mask: libc::sigset_t = core::mem::zeroed();
        if libc::sigemptyset(&raw mut mask) != 0
            || libc::sigaddset(&raw mut mask, libc::SIGTERM) != 0
            || libc::sigaddset(&raw mut mask, libc::SIGINT) != 0
            || libc::sigaddset(&raw mut mask, libc::SIGHUP) != 0
            || libc::sigprocmask(libc::SIG_BLOCK, &raw const mask, core::ptr::null_mut()) != 0
        {
            return Err(io::Error::last_os_error());
        }
        libc::signalfd(-1, &raw const mask, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC)
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_disjoint_zeroed_and_recycled() {
        let arena = Arena::new(4, true).unwrap();
        assert!(arena.bytes() >= 4 * BUFFER_LEN + REGIONS * REGION_LEN);
        let mut a = arena.take(Class::Buffer).unwrap();
        let mut b = arena.take(Class::Buffer).unwrap();
        a.fill(0xAA);
        b.fill(0xBB);
        assert!(a.iter().all(|byte| *byte == 0xAA));
        assert!(b.iter().all(|byte| *byte == 0xBB));
        assert_eq!(arena.available(Class::Buffer), 2);
        drop(a);
        assert_eq!(arena.available(Class::Buffer), 3);
        let again = arena.take(Class::Buffer).unwrap();
        assert!(again.iter().all(|byte| *byte == 0));
        let mut keys: Vec<Slot> = (0..KEY_SLOTS)
            .map(|_| arena.take(Class::Key).unwrap())
            .collect();
        assert!(arena.take(Class::Key).is_none());
        keys[0][..4].copy_from_slice(b"key!");
        assert_eq!(&keys[0][..4], b"key!");
        assert_eq!(format!("{:?}", keys[0]), "Slot(Key 64 bytes, redacted)");
        keys.clear();
        assert_eq!(arena.available(Class::Key), KEY_SLOTS);
        let region = arena.take(Class::Region).unwrap();
        assert_eq!(region.len(), REGION_LEN);
    }

    #[test]
    fn anonymous_fallback_works() {
        let arena = Arena::new(1, false).unwrap();
        assert_eq!(arena.kind(), ArenaKind::Anonymous);
        let mut slot = arena.take(Class::Region).unwrap();
        slot.fill(1);
        assert_eq!(slot[REGION_LEN - 1], 1);
    }
}
