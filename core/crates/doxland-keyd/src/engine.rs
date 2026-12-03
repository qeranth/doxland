use std::collections::BTreeMap;
use std::path::PathBuf;

use doxland_seal::dxw1::{self, WRAPPED_LEN, WrapKey, Wrapped};
use doxland_seal::keyring::{
    self, ARGON_M_DEFAULT, ARGON_T_DEFAULT, ENTRY_LEN, EntryKind, EntryState, EntryView,
    KeyringFile, SALT_LEN, ZeroRun,
};
use doxland_seal::proto::{
    self, Batch, Hello, Op, PURPOSE_KEY_LEN, RekeyMethods, Request, Status, Writer,
};
use doxland_seal::registry::Epoch;
use doxland_seal::{Domain, KEY_LEN, Principal, PurposeKeyId, Ref, random_array};
use zeroize::{Zeroize, Zeroizing};

use crate::files;
use crate::status::{self, Generation, PurposeVersion, Report};
use crate::sys::{Arena, Class, Slot};

pub const KEY_BACKUP_WINDOW: u64 = 7 * 86_400;
pub const RETIRE_QUIET: u64 = 86_400;
pub const DESTROY_FRESH: u64 = 3_600;
pub const SHARES_TTL: u64 = 600;
pub const FAILURES_FREE: u32 = 5;
pub const BACKOFF_BASE: u64 = 60;
pub const BACKOFF_MAX: u64 = 3_600;
pub const EPOCH_KEYS: [PurposeKeyId; 4] = [
    PurposeKeyId::Ip,
    PurposeKeyId::CoreCache,
    PurposeKeyId::WebCache,
    PurposeKeyId::WebSession,
];
pub const ALWAYS_REPORT: [Principal; 4] = [
    Principal::Core,
    Principal::Web,
    Principal::Tgbot,
    Principal::Pay,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    Service(Principal),
    Operator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub len: usize,
    pub close: bool,
    pub sealed: bool,
}

pub type Clock = Box<dyn Fn() -> u64>;

struct Open {
    body: Slot,
    len: usize,
    root: Slot,
}

struct EpochEntry {
    key: PurposeKeyId,
    number: u32,
    slot: Slot,
}

pub struct Engine {
    arena: Arena,
    path: PathBuf,
    file: KeyringFile,
    open: Option<Open>,
    epochs: Vec<EpochEntry>,
    usage: BTreeMap<(u32, Principal, u8), (u64, u64)>,
    failures: u32,
    backoff_until: u64,
    shares: Vec<(u8, Slot)>,
    shares_since: u64,
    unsealed_at: u64,
    clock: Clock,
    memory_locked: bool,
    connections: BTreeMap<u8, u16>,
}

impl core::fmt::Debug for Engine {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Engine")
            .field("unsealed", &self.open.is_some())
            .field("revision", &self.file.revision)
            .finish_non_exhaustive()
    }
}

fn key_ref(bytes: &[u8]) -> Option<&[u8; KEY_LEN]> {
    bytes.get(..KEY_LEN)?.try_into().ok()
}

fn key_mut(bytes: &mut [u8]) -> Option<&mut [u8; KEY_LEN]> {
    bytes.get_mut(..KEY_LEN)?.try_into().ok()
}

fn fill_random(out: &mut [u8]) -> Result<(), Status> {
    getrandom::fill(out).map_err(|_| Status::Busy)?;
    if out.iter().all(|byte| *byte == 0) {
        return Err(Status::Busy);
    }
    Ok(())
}

enum Change {
    State(EntryKind, u32, EntryState),
    Remove(EntryKind, u32),
    Insert(EntryKind, u32),
    RunStart(u32, Principal),
    RunEnd(u32, Principal),
}

fn run_minute(now: u64) -> u64 {
    (now / 60).max(1)
}

impl Engine {
    pub fn new(
        arena: Arena,
        path: PathBuf,
        file: KeyringFile,
        clock: Clock,
        memory_locked: bool,
    ) -> Engine {
        Engine {
            arena,
            path,
            file,
            open: None,
            epochs: Vec::new(),
            usage: BTreeMap::new(),
            failures: 0,
            backoff_until: 0,
            shares: Vec::new(),
            shares_since: 0,
            unsealed_at: 0,
            clock,
            memory_locked,
            connections: BTreeMap::new(),
        }
    }

    pub fn unsealed(&self) -> bool {
        self.open.is_some()
    }

    pub fn revision(&self) -> u64 {
        self.file.revision
    }

    pub fn set_connections(&mut self, principal: u8, count: u16) {
        if count == 0 {
            self.connections.remove(&principal);
        } else {
            self.connections.insert(principal, count);
        }
    }

    pub fn seal(&mut self) {
        self.open = None;
        self.epochs.clear();
        self.shares.clear();
        self.shares_since = 0;
        self.unsealed_at = 0;
    }

    fn body(&self) -> &[u8] {
        match &self.open {
            Some(open) => &open.body[..open.len],
            None => &[],
        }
    }

    fn entries(&self) -> impl Iterator<Item = EntryView<'_>> {
        keyring::entries(self.body())
    }

    fn kek(&self, generation: u32) -> Option<(EntryState, &[u8; KEY_LEN])> {
        self.entries()
            .find(|e| e.kind == EntryKind::Kek && e.id == generation)
            .map(|e| (e.state, e.key))
    }

    fn active_generation(&self) -> Option<u32> {
        self.entries()
            .find(|e| e.kind == EntryKind::Kek && e.state == EntryState::Active)
            .map(|e| e.id)
    }

    fn purpose(
        &self,
        key: PurposeKeyId,
        version: u32,
    ) -> Option<(u32, EntryState, &[u8; KEY_LEN])> {
        self.entries().find_map(|e| {
            let (purpose, v) = e.purpose()?;
            let wanted = if version == 0 {
                e.state == EntryState::Active
            } else {
                v == version
            };
            (purpose == key && wanted).then_some((v, e.state, e.key))
        })
    }

    pub fn maintain(&mut self, now: u64) {
        if self.shares_since > 0 && now.saturating_sub(self.shares_since) >= SHARES_TTL {
            self.shares.clear();
            self.shares_since = 0;
        }
        if self.open.is_none() {
            return;
        }
        for key in EPOCH_KEYS {
            let Some(period) = key.epoch() else { continue };
            let current = period.number(now);
            self.epochs.retain(|entry| {
                entry.key != key || (entry.number <= current && entry.number + 1 >= current)
            });
            if self
                .epochs
                .iter()
                .any(|entry| entry.key == key && entry.number == current)
            {
                continue;
            }
            let Some(mut slot) = self.arena.take(Class::Key) else {
                continue;
            };
            if fill_random(&mut slot[..KEY_LEN]).is_ok() {
                self.epochs.push(EpochEntry {
                    key,
                    number: current,
                    slot,
                });
            }
        }
    }

    pub fn handle(&mut self, caller: Caller, frame: &[u8], out: &mut [u8]) -> Outcome {
        let now = (self.clock)();
        self.maintain(now);
        let fallback = proto::request_id(frame);
        let Ok((id, request)) = proto::parse_request(frame) else {
            return respond(out, Status::Malformed, fallback, true);
        };
        let op = request.op();
        let allowed = match caller {
            Caller::Service(_) => !op.is_admin(),
            Caller::Operator => op.is_admin() || op == Op::Hello,
        };
        if !allowed {
            return respond(out, Status::Denied, id, true);
        }
        match caller {
            Caller::Service(principal) => self.service(principal, id, &request, out, now),
            Caller::Operator => self.admin(id, &request, out, now),
        }
    }

    fn hello(&self, principal: u8, id: u32, out: &mut [u8], now: u64) -> Outcome {
        let mut writer = Writer::response(out, Status::Ok, id);
        Hello {
            unsealed: self.open.is_some(),
            principal,
            current_gen: self.active_generation().unwrap_or(0),
            keyring_revision: self.file.revision,
            ip_epoch: Epoch::Day.number(now),
            cache_epoch: Epoch::Hour.number(now),
        }
        .write(&mut writer);
        finish(writer, false)
    }

    fn service(
        &mut self,
        principal: Principal,
        id: u32,
        request: &Request<'_>,
        out: &mut [u8],
        now: u64,
    ) -> Outcome {
        if let Request::Hello = request {
            return self.hello(principal.id(), id, out, now);
        }
        let owns = |domain: Domain| principal.owns_domain(domain);
        let denied = match request {
            Request::NewDek { domain, .. } | Request::GenUsage { domain, .. } => !owns(*domain),
            Request::Unwrap(batch) | Request::Rewrap(batch) => {
                !batch.iter().all(|(d, _, _)| owns(d))
            }
            Request::PurposeKey { key, .. } => {
                !PurposeKeyId::from_id(*key).is_some_and(|k| principal.may_use(k))
            }
            _ => true,
        };
        if denied {
            return respond(out, Status::Denied, id, true);
        }
        if self.open.is_none() {
            return respond(out, Status::Sealed, id, false);
        }
        let result = match request {
            Request::NewDek { domain, reference } => self.new_dek(*domain, *reference, id, out),
            Request::Unwrap(batch) => self.unwrap_batch(batch, id, out),
            Request::Rewrap(batch) => self.rewrap_batch(batch, id, out),
            Request::PurposeKey { key, version } => self.purpose_key(*key, *version, id, out, now),
            Request::GenUsage {
                generation,
                domain,
                rows,
            } => self
                .gen_usage(principal, *generation, *domain, *rows, now)
                .map(|()| finish(Writer::response(out, Status::Ok, id), false)),
            _ => Err(Status::Denied),
        };
        result.unwrap_or_else(|status| respond(out, status, id, status == Status::Denied))
    }

    fn wrap_key(&self, generation: u32) -> Result<WrapKey, Status> {
        match self.kek(generation) {
            None => Err(Status::UnknownGeneration),
            Some((EntryState::Retired, _)) => Err(Status::RetiredGeneration),
            Some((_, kek)) => WrapKey::derive_raw(kek).map_err(|_| Status::AuthFailed),
        }
    }

    fn new_dek(
        &self,
        domain: Domain,
        reference: Ref<'_>,
        id: u32,
        out: &mut [u8],
    ) -> Result<Outcome, Status> {
        let generation = self.active_generation().ok_or(Status::UnknownGeneration)?;
        let key = self.wrap_key(generation)?;
        let nonce = random_array().map_err(|_| Status::Busy)?;
        let mut writer = Writer::response(out, Status::Ok, id);
        let slot = writer
            .slot(KEY_LEN + WRAPPED_LEN)
            .ok_or(Status::Malformed)?;
        let (dek, wrapped_out) = slot.split_at_mut(KEY_LEN);
        fill_random(dek)?;
        let dek: &[u8; KEY_LEN] = key_ref(dek).ok_or(Status::Malformed)?;
        let wrapped = dxw1::wrap_raw(&key, generation, domain, reference, dek, nonce)
            .map_err(|_| Status::Busy)?;
        wrapped_out.copy_from_slice(wrapped.as_bytes());
        Ok(finish(writer, false))
    }

    fn unwrap_batch(&self, batch: &Batch<'_>, id: u32, out: &mut [u8]) -> Result<Outcome, Status> {
        let mut keys: Vec<(u32, Result<WrapKey, Status>)> = Vec::new();
        let mut writer = Writer::response(out, Status::Ok, id);
        for (domain, reference, wrapped) in batch.iter() {
            let generation = wrapped.generation();
            if !keys.iter().any(|(g, _)| *g == generation) {
                keys.push((generation, self.wrap_key(generation)));
            }
            let key = keys
                .iter()
                .find(|(g, _)| *g == generation)
                .map(|(_, k)| k.clone())
                .ok_or(Status::Malformed)?;
            let slot = writer.slot(1 + KEY_LEN).ok_or(Status::Malformed)?;
            let (status, dek) = slot.split_at_mut(1);
            let dek = key_mut(dek).ok_or(Status::Malformed)?;
            status[0] = match key {
                Ok(key) => match dxw1::unwrap_into(&key, domain, reference, &wrapped, dek) {
                    Ok(()) => Status::Ok.byte(),
                    Err(_) => Status::AuthFailed.byte(),
                },
                Err(status) => status.byte(),
            };
        }
        Ok(finish(writer, false))
    }

    fn rewrap_batch(&self, batch: &Batch<'_>, id: u32, out: &mut [u8]) -> Result<Outcome, Status> {
        let current = self.active_generation().ok_or(Status::UnknownGeneration)?;
        let target = self.wrap_key(current)?;
        let mut scratch = self.arena.take(Class::Key).ok_or(Status::Busy)?;
        let mut writer = Writer::response(out, Status::Ok, id);
        for (domain, reference, wrapped) in batch.iter() {
            let item: Result<Wrapped, Status> = (|| {
                let key = self.wrap_key(wrapped.generation())?;
                let dek = key_mut(&mut scratch).ok_or(Status::Malformed)?;
                dxw1::unwrap_into(&key, domain, reference, &wrapped, dek)
                    .map_err(|_| Status::AuthFailed)?;
                let nonce = random_array().map_err(|_| Status::Busy)?;
                let rewrapped = dxw1::wrap_raw(&target, current, domain, reference, dek, nonce)
                    .map_err(|_| Status::Busy);
                dek.zeroize();
                rewrapped
            })();
            let slot = writer.slot(1 + WRAPPED_LEN).ok_or(Status::Malformed)?;
            match item {
                Ok(wrapped) => {
                    slot[0] = Status::Ok.byte();
                    slot[1..].copy_from_slice(wrapped.as_bytes());
                }
                Err(status) => slot[0] = status.byte(),
            }
        }
        Ok(finish(writer, false))
    }

    fn purpose_key(
        &self,
        key: u8,
        version: u32,
        id: u32,
        out: &mut [u8],
        now: u64,
    ) -> Result<Outcome, Status> {
        let key = PurposeKeyId::from_id(key).ok_or(Status::Malformed)?;
        let mut writer = Writer::response(out, Status::Ok, id);
        let slot = writer.slot(PURPOSE_KEY_LEN).ok_or(Status::Malformed)?;
        if let Some(period) = key.epoch() {
            let current = period.number(now);
            let number = if version == 0 { current } else { version };
            let entry = self
                .epochs
                .iter()
                .find(|e| e.key == key && e.number == number)
                .ok_or(Status::UnknownGeneration)?;
            slot[..4].copy_from_slice(&number.to_be_bytes());
            slot[4..4 + KEY_LEN].copy_from_slice(&entry.slot[..KEY_LEN]);
            slot[4 + KEY_LEN..].copy_from_slice(&period.not_after(number).to_be_bytes());
        } else {
            let (got, state, secret) = self
                .purpose(key, version)
                .ok_or(Status::UnknownGeneration)?;
            if state == EntryState::Retired {
                return Err(Status::RetiredGeneration);
            }
            slot[..4].copy_from_slice(&got.to_be_bytes());
            slot[4..4 + KEY_LEN].copy_from_slice(secret);
            slot[4 + KEY_LEN..].copy_from_slice(&0u64.to_be_bytes());
        }
        Ok(finish(writer, false))
    }

    fn gen_usage(
        &mut self,
        principal: Principal,
        generation: u32,
        domain: Domain,
        rows: u64,
        now: u64,
    ) -> Result<(), Status> {
        let Some((state, _)) = self.kek(generation) else {
            return Err(Status::UnknownGeneration);
        };
        self.usage
            .insert((generation, principal, domain.id()), (rows, now));
        if state == EntryState::Retiring {
            self.sync_run(generation, principal, now)?;
        }
        Ok(())
    }

    fn all_zero(&self, generation: u32, principal: Principal) -> bool {
        let mut reports = self
            .usage
            .range((generation, principal, 0)..=(generation, principal, u8::MAX))
            .peekable();
        reports.peek().is_some() && reports.all(|(_, (rows, _))| *rows == 0)
    }

    fn latest_report(&self, generation: u32, principal: Principal) -> Option<u64> {
        self.usage
            .range((generation, principal, 0)..=(generation, principal, u8::MAX))
            .map(|(_, (_, at))| *at)
            .max()
    }

    fn run_start(&self, generation: u32, principal: Principal) -> Option<u64> {
        keyring::zero_runs(self.body())
            .find(|run| run.generation == generation && run.principal == principal)
            .map(|run| run.minute.saturating_mul(60))
    }

    fn sync_run(&mut self, generation: u32, principal: Principal, now: u64) -> Result<(), Status> {
        let change = match (
            self.all_zero(generation, principal),
            self.run_start(generation, principal),
        ) {
            (true, None) => Change::RunStart(generation, principal),
            (true, Some(start)) if start > now => Change::RunStart(generation, principal),
            (false, Some(_)) => Change::RunEnd(generation, principal),
            (true, Some(_)) | (false, None) => return Ok(()),
        };
        self.rewrite(&[change], now)
    }

    fn reporters(&self, generation: u32) -> Vec<Principal> {
        let mut required: Vec<Principal> = ALWAYS_REPORT.to_vec();
        for (g, principal, _) in self.usage.keys() {
            if *g == generation && !required.contains(principal) {
                required.push(*principal);
            }
        }
        required
    }

    fn fresh_zero(&self, generation: u32, principal: Principal, now: u64) -> bool {
        self.all_zero(generation, principal)
            && self
                .latest_report(generation, principal)
                .is_some_and(|at| now.saturating_sub(at) <= DESTROY_FRESH)
    }

    fn retire_allowed(&self, generation: u32, now: u64) -> bool {
        self.reporters(generation).iter().all(|principal| {
            self.fresh_zero(generation, *principal, now)
                && self
                    .run_start(generation, *principal)
                    .is_some_and(|start| start <= now && now - start >= RETIRE_QUIET)
        })
    }

    fn destroy_allowed(&self, generation: u32, now: u64) -> bool {
        self.reporters(generation)
            .iter()
            .all(|principal| self.fresh_zero(generation, *principal, now))
    }

    fn admin(&mut self, id: u32, request: &Request<'_>, out: &mut [u8], now: u64) -> Outcome {
        let result = match request {
            Request::Hello => return self.hello(0, id, out, now),
            Request::Status => Ok(self.status(id, out, now)),
            Request::UnsealPassphrase(passphrase) => {
                self.unseal_passphrase(passphrase, id, out, now)
            }
            Request::UnsealShare(share) => self.unseal_share(share, id, out, now),
            Request::Seal => {
                self.seal();
                let mut outcome = finish(Writer::response(out, Status::Ok, id), false);
                outcome.sealed = true;
                Ok(outcome)
            }
            _ if self.open.is_none() => Err(Status::Sealed),
            Request::KekRotate => self.kek_rotate(id, out, now),
            Request::KekRetire(generation) => self.kek_retire(*generation, id, out, now),
            Request::KekDestroy(generation) => self.kek_destroy(*generation, id, out, now),
            Request::PurposeRotate(key) => self.purpose_rotate(*key, id, out, now),
            Request::PurposeRetire { key, version } => {
                self.purpose_retire(*key, *version, id, out, now)
            }
            Request::RekeyRoot(methods) => self.rekey_root(*methods, id, out),
            _ => Err(Status::Denied),
        };
        result.unwrap_or_else(|status| respond(out, status, id, status == Status::Denied))
    }

    fn status(&self, id: u32, out: &mut [u8], now: u64) -> Outcome {
        let mut generations: Vec<Generation> = self
            .entries()
            .filter(|e| e.kind == EntryKind::Kek)
            .map(|e| Generation {
                generation: e.id,
                state: e.state.byte(),
                since: e.since,
                reports: Vec::new(),
                zero_runs: keyring::zero_runs(self.body())
                    .filter(|run| run.generation == e.id)
                    .map(|run| (run.principal.id(), run.minute.saturating_mul(60)))
                    .collect(),
            })
            .collect();
        for ((generation, principal, domain), (rows, at)) in &self.usage {
            if let Some(entry) = generations.iter_mut().find(|g| g.generation == *generation) {
                entry.reports.push(Report {
                    principal: principal.id(),
                    domain: *domain,
                    rows: *rows,
                    age: now.saturating_sub(*at),
                });
            }
        }
        let purposes = self
            .entries()
            .filter_map(|e| {
                let (key, version) = e.purpose()?;
                Some(PurposeVersion {
                    key: key.id(),
                    version,
                    state: e.state.byte(),
                    since: e.since,
                })
            })
            .collect();
        let report = status::Status {
            unsealed: self.open.is_some(),
            arena: self.arena.kind().byte(),
            memory_locked: self.memory_locked,
            keyring_id: self.file.id,
            revision: self.file.revision,
            methods: self.file.methods(),
            unsealed_for: if self.open.is_some() {
                now.saturating_sub(self.unsealed_at)
            } else {
                0
            },
            failures: self.failures,
            backoff: self.backoff_until.saturating_sub(now),
            shares_have: u8::try_from(self.shares.len()).unwrap_or(u8::MAX),
            shares_need: self.file.shares.as_ref().map_or(0, |s| s.k),
            generations,
            purposes,
            connections: self.connections.iter().map(|(p, n)| (*p, *n)).collect(),
            now,
        };
        let mut writer = Writer::response(out, Status::Ok, id);
        report.write(&mut writer);
        finish(writer, false)
    }

    fn failed(&mut self, now: u64) {
        self.failures = self.failures.saturating_add(1);
        if self.failures >= FAILURES_FREE {
            let doublings = (self.failures - FAILURES_FREE).min(6);
            let delay = (BACKOFF_BASE << doublings).min(BACKOFF_MAX);
            self.backoff_until = now + delay;
        }
    }

    fn unseal_reply(&self, id: u32, out: &mut [u8]) -> Outcome {
        let mut writer = Writer::response(out, Status::Ok, id);
        writer.u8(u8::from(self.open.is_some()));
        writer.u8(u8::try_from(self.shares.len()).unwrap_or(u8::MAX));
        writer.u8(self.file.shares.as_ref().map_or(0, |s| s.k));
        writer.u64(self.file.revision);
        finish(writer, false)
    }

    fn finish_unseal(&mut self, root: Slot, now: u64) -> Result<(), Status> {
        let root_key = key_ref(&root).ok_or(Status::Malformed)?;
        let ring = keyring::ring_key(root_key, &self.file.id).map_err(|_| Status::AuthFailed)?;
        let mut body = self.arena.take(Class::Region).ok_or(Status::Busy)?;
        let len =
            keyring::open_body(&self.file, &ring, &mut body).map_err(|_| Status::AuthFailed)?;
        self.open = Some(Open { body, len, root });
        self.failures = 0;
        self.backoff_until = 0;
        self.unsealed_at = now;
        self.shares.clear();
        self.shares_since = 0;
        self.maintain(now);
        Ok(())
    }

    fn unseal_passphrase(
        &mut self,
        passphrase: &[u8],
        id: u32,
        out: &mut [u8],
        now: u64,
    ) -> Result<Outcome, Status> {
        if self.open.is_some() {
            return Ok(self.unseal_reply(id, out));
        }
        if now < self.backoff_until {
            return Err(Status::Limit);
        }
        let Some(block) = self.file.passphrase.clone() else {
            return Err(Status::AuthFailed);
        };
        let attempt = (|| {
            let normalised =
                keyring::normalise_passphrase(passphrase).map_err(|_| Status::AuthFailed)?;
            let argon = keyring::argon2id(&normalised, &block.salt, block.m_kib, block.t)
                .map_err(|_| Status::Busy)?;
            let mut root = self.arena.take(Class::Key).ok_or(Status::Busy)?;
            let root_key = key_mut(&mut root).ok_or(Status::Malformed)?;
            keyring::open_with_passphrase_key(&self.file, &argon, root_key)
                .map_err(|_| Status::AuthFailed)?;
            Ok(root)
        })();
        match attempt.and_then(|root| self.finish_unseal(root, now)) {
            Ok(()) => Ok(self.unseal_reply(id, out)),
            Err(status) => {
                if status == Status::AuthFailed {
                    self.failed(now);
                }
                Err(status)
            }
        }
    }

    fn unseal_share(
        &mut self,
        text: &[u8],
        id: u32,
        out: &mut [u8],
        now: u64,
    ) -> Result<Outcome, Status> {
        if self.open.is_some() {
            return Ok(self.unseal_reply(id, out));
        }
        if now < self.backoff_until {
            return Err(Status::Limit);
        }
        let Some(block) = self.file.shares.clone() else {
            return Err(Status::AuthFailed);
        };
        let share = keyring::parse_share(text).map_err(|_| Status::AuthFailed)?;
        if share.k != block.k || share.n != block.n || !share.verify(&self.file.id) {
            return Err(Status::AuthFailed);
        }
        if !self.shares.iter().any(|(index, _)| *index == share.index) {
            let mut slot = self.arena.take(Class::Key).ok_or(Status::Busy)?;
            slot[..KEY_LEN].copy_from_slice(&*share.secret);
            if self.shares.is_empty() {
                self.shares_since = now;
            }
            self.shares.push((share.index, slot));
        }
        drop(share);
        if self.shares.len() < usize::from(block.k) {
            return Ok(self.unseal_reply(id, out));
        }
        self.shares.sort_by_key(|(index, _)| *index);
        let mut chosen: Vec<(u8, [u8; KEY_LEN])> = Vec::with_capacity(self.shares.len());
        for (index, slot) in &self.shares {
            chosen.push((*index, *key_ref(slot).ok_or(Status::Malformed)?));
        }
        let mut root = self.arena.take(Class::Key).ok_or(Status::Busy)?;
        let opened = key_mut(&mut root)
            .ok_or(Status::Malformed)
            .and_then(|root_key| {
                keyring::open_with_shares(&self.file, &chosen, root_key)
                    .map_err(|_| Status::AuthFailed)
            });
        for (_, secret) in &mut chosen {
            secret.zeroize();
        }
        self.shares.clear();
        self.shares_since = 0;
        match opened.and_then(|()| self.finish_unseal(root, now)) {
            Ok(()) => Ok(self.unseal_reply(id, out)),
            Err(status) => {
                self.failed(now);
                Err(status)
            }
        }
    }

    fn rewrite(&mut self, changes: &[Change], now: u64) -> Result<(), Status> {
        let Some(open) = &self.open else {
            return Err(Status::Sealed);
        };
        let ring = keyring::ring_key(key_ref(&open.root).ok_or(Status::Malformed)?, &self.file.id)
            .map_err(|_| Status::AuthFailed)?;
        let mut scratch = self.arena.take(Class::Region).ok_or(Status::Busy)?;
        let mut rows: Vec<(EntryKind, u32, EntryState, u64, Option<usize>)> = Vec::new();
        let mut runs: Vec<ZeroRun> = Vec::new();
        for (index, chunk) in open.body[..open.len].chunks_exact(ENTRY_LEN).enumerate() {
            let Some(view) = keyring::entries(chunk).next() else {
                let run = keyring::zero_runs(chunk).next().ok_or(Status::Malformed)?;
                runs.push(run);
                continue;
            };
            if changes
                .iter()
                .any(|c| matches!(c, Change::Remove(k, i) if *k == view.kind && *i == view.id))
            {
                continue;
            }
            let mut state = view.state;
            let mut since = view.since;
            for change in changes {
                if let Change::State(k, i, s) = change
                    && *k == view.kind
                    && *i == view.id
                {
                    state = *s;
                    since = now;
                }
            }
            rows.push((view.kind, view.id, state, since, Some(index)));
        }
        for change in changes {
            match change {
                Change::Insert(kind, id) => {
                    if rows.iter().any(|(k, i, ..)| k == kind && i == id) {
                        return Err(Status::Malformed);
                    }
                    rows.push((*kind, *id, EntryState::Active, now, None));
                }
                Change::RunStart(generation, principal) | Change::RunEnd(generation, principal) => {
                    runs.retain(|run| run.generation != *generation || run.principal != *principal);
                    if matches!(change, Change::RunStart(..)) {
                        runs.push(ZeroRun {
                            generation: *generation,
                            principal: *principal,
                            minute: run_minute(now),
                        });
                    }
                }
                Change::Remove(EntryKind::Kek, generation)
                | Change::State(EntryKind::Kek, generation, EntryState::Retired) => {
                    runs.retain(|run| run.generation != *generation);
                }
                Change::Remove(..) | Change::State(..) => {}
            }
        }
        rows.sort_by_key(|(kind, id, ..)| (kind.byte(), *id));
        runs.sort_by_key(|run| (run.generation, run.principal.id()));
        let len = (rows.len() + runs.len()) * ENTRY_LEN;
        if len > scratch.len() || len > keyring::BODY_MAX {
            return Err(Status::Limit);
        }
        let mut targets = scratch[..len].chunks_exact_mut(ENTRY_LEN);
        for ((kind, id, state, since, source), target) in rows.into_iter().zip(targets.by_ref()) {
            let mut key = [0u8; KEY_LEN];
            match source {
                Some(index) => {
                    key.copy_from_slice(
                        &open.body[index * ENTRY_LEN + 14..(index + 1) * ENTRY_LEN],
                    );
                }
                None => fill_random(&mut key)?,
            }
            let written = keyring::write_entry(target, kind, id, state, since, &key);
            key.zeroize();
            written.map_err(|_| Status::Malformed)?;
        }
        for (run, target) in runs.iter().zip(targets) {
            keyring::write_zero_run(target, run).map_err(|_| Status::Malformed)?;
        }
        keyring::validate_body(&scratch[..len]).map_err(|_| Status::Malformed)?;
        let mut file = self.file.clone();
        file.version = keyring::VERSION;
        file.revision = file.revision.saturating_add(1);
        let nonce = random_array().map_err(|_| Status::Busy)?;
        keyring::seal_body(&mut file, &ring, &scratch[..len], nonce).map_err(|_| Status::Busy)?;
        self.persist(&file)?;
        self.file = file;
        if let Some(open) = &mut self.open {
            core::mem::swap(&mut open.body, &mut scratch);
            open.len = len;
        }
        Ok(())
    }

    fn persist(&self, file: &KeyringFile) -> Result<(), Status> {
        let bytes = file.to_bytes().map_err(|_| Status::Busy)?;
        files::write_atomic(&self.path, &bytes, files::KEYRING_MODE, false)
            .map_err(|_| Status::Busy)
    }

    fn revision_reply(&self, id: u32, out: &mut [u8], value: Option<u32>) -> Outcome {
        let mut writer = Writer::response(out, Status::Ok, id);
        if let Some(value) = value {
            writer.u32(value);
        }
        writer.u64(self.file.revision);
        finish(writer, false)
    }

    fn kek_rotate(&mut self, id: u32, out: &mut [u8], now: u64) -> Result<Outcome, Status> {
        let next = self
            .entries()
            .filter(|e| e.kind == EntryKind::Kek)
            .map(|e| e.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(Status::Limit)?;
        let mut changes = vec![Change::Insert(EntryKind::Kek, next)];
        if let Some(active) = self.active_generation() {
            changes.push(Change::State(EntryKind::Kek, active, EntryState::Retiring));
        }
        self.rewrite(&changes, now)?;
        Ok(self.revision_reply(id, out, Some(next)))
    }

    fn kek_retire(
        &mut self,
        generation: u32,
        id: u32,
        out: &mut [u8],
        now: u64,
    ) -> Result<Outcome, Status> {
        match self.kek(generation) {
            None => return Err(Status::UnknownGeneration),
            Some((EntryState::Retiring, _)) => {}
            Some(_) => return Err(Status::Limit),
        }
        if !self.retire_allowed(generation, now) {
            return Err(Status::Limit);
        }
        self.rewrite(
            &[Change::State(
                EntryKind::Kek,
                generation,
                EntryState::Retired,
            )],
            now,
        )?;
        Ok(self.revision_reply(id, out, None))
    }

    fn kek_destroy(
        &mut self,
        generation: u32,
        id: u32,
        out: &mut [u8],
        now: u64,
    ) -> Result<Outcome, Status> {
        let since = self
            .entries()
            .find(|e| e.kind == EntryKind::Kek && e.id == generation)
            .map(|e| (e.state, e.since))
            .ok_or(Status::UnknownGeneration)?;
        if since.0 != EntryState::Retired
            || now.saturating_sub(since.1) < KEY_BACKUP_WINDOW
            || !self.destroy_allowed(generation, now)
        {
            return Err(Status::Limit);
        }
        self.rewrite(&[Change::Remove(EntryKind::Kek, generation)], now)?;
        self.usage.retain(|(g, _, _), _| *g != generation);
        Ok(self.revision_reply(id, out, None))
    }

    fn purpose_rotate(
        &mut self,
        key: u8,
        id: u32,
        out: &mut [u8],
        now: u64,
    ) -> Result<Outcome, Status> {
        let key = PurposeKeyId::from_id(key).ok_or(Status::Malformed)?;
        if key.epoch().is_some() {
            return Err(Status::Limit);
        }
        let current = self.purpose(key, 0).map(|(v, ..)| v);
        let latest = self
            .entries()
            .filter_map(|e| e.purpose())
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .max()
            .unwrap_or(0);
        let next = latest.checked_add(1).ok_or(Status::Limit)?;
        let next_id = keyring::purpose_entry_id(key, next).ok_or(Status::Limit)?;
        let mut changes = vec![Change::Insert(EntryKind::Purpose, next_id)];
        if let Some(version) = current {
            let current_id = keyring::purpose_entry_id(key, version).ok_or(Status::Malformed)?;
            changes.push(Change::State(
                EntryKind::Purpose,
                current_id,
                EntryState::Retiring,
            ));
        }
        self.rewrite(&changes, now)?;
        Ok(self.revision_reply(id, out, Some(next)))
    }

    fn purpose_retire(
        &mut self,
        key: u8,
        version: u32,
        id: u32,
        out: &mut [u8],
        now: u64,
    ) -> Result<Outcome, Status> {
        let key = PurposeKeyId::from_id(key).ok_or(Status::Malformed)?;
        let entry = keyring::purpose_entry_id(key, version).ok_or(Status::Malformed)?;
        match self.purpose(key, version) {
            None => return Err(Status::UnknownGeneration),
            Some((_, EntryState::Retiring, _)) => {}
            Some(_) => return Err(Status::Limit),
        }
        self.rewrite(
            &[Change::State(
                EntryKind::Purpose,
                entry,
                EntryState::Retired,
            )],
            now,
        )?;
        Ok(self.revision_reply(id, out, None))
    }

    fn rekey_root(
        &mut self,
        methods: RekeyMethods,
        id: u32,
        out: &mut [u8],
    ) -> Result<Outcome, Status> {
        if self.open.is_none() {
            return Err(Status::Sealed);
        }
        let mut root = self.arena.take(Class::Key).ok_or(Status::Busy)?;
        fill_random(&mut root[..KEY_LEN])?;
        let root_key = Zeroizing::new(*key_ref(&root).ok_or(Status::Malformed)?);
        let material = UnsealMaterial::draw(&self.arena, methods)?;
        let argon = self
            .file
            .passphrase
            .as_ref()
            .map(|block| (block.m_kib, block.t));
        let mut file = self.file.clone();
        file.version = keyring::VERSION;
        file.revision = file.revision.saturating_add(1);
        material.apply(&mut file, &root_key, argon)?;
        let ring = keyring::ring_key(&root_key, &file.id).map_err(|_| Status::AuthFailed)?;
        let nonce = random_array().map_err(|_| Status::Busy)?;
        keyring::seal_body(&mut file, &ring, self.body(), nonce).map_err(|_| Status::Busy)?;
        self.persist(&file)?;
        self.file = file;
        if let Some(open) = &mut self.open {
            open.root = root;
        }
        let mut writer = Writer::response(out, Status::Ok, id);
        writer.u64(self.file.revision);
        material.write(&mut writer, &self.file.id);
        Ok(finish(writer, false))
    }
}

pub struct UnsealMaterial {
    methods: RekeyMethods,
    passphrase: Option<Slot>,
    shares: Vec<Slot>,
}

impl core::fmt::Debug for UnsealMaterial {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UnsealMaterial")
            .field("methods", &self.methods)
            .finish_non_exhaustive()
    }
}

impl UnsealMaterial {
    pub fn draw(arena: &Arena, methods: RekeyMethods) -> Result<UnsealMaterial, Status> {
        if !methods.valid() {
            return Err(Status::Malformed);
        }
        let passphrase = if methods.passphrase {
            let mut slot = arena.take(Class::Key).ok_or(Status::Busy)?;
            let generated = keyring::generate_passphrase().map_err(|_| Status::Busy)?;
            slot[..keyring::PASSPHRASE_LEN].copy_from_slice(&generated);
            Some(slot)
        } else {
            None
        };
        let mut shares = Vec::new();
        if let Some((_, n)) = methods.shares {
            for _ in 0..n {
                let mut slot = arena.take(Class::Key).ok_or(Status::Busy)?;
                fill_random(&mut slot[..KEY_LEN])?;
                shares.push(slot);
            }
        }
        Ok(UnsealMaterial {
            methods,
            passphrase,
            shares,
        })
    }

    pub fn apply(
        &self,
        file: &mut KeyringFile,
        root: &[u8; KEY_LEN],
        argon: Option<(u32, u8)>,
    ) -> Result<(), Status> {
        file.passphrase = match &self.passphrase {
            Some(slot) => {
                let (m_kib, t) = argon.unwrap_or((ARGON_M_DEFAULT, ARGON_T_DEFAULT));
                let salt: [u8; SALT_LEN] = random_array().map_err(|_| Status::Busy)?;
                let output = keyring::argon2id(&slot[..keyring::PASSPHRASE_LEN], &salt, m_kib, t)
                    .map_err(|_| Status::Busy)?;
                let nonce = random_array().map_err(|_| Status::Busy)?;
                Some(
                    keyring::pass_block(&file.id, &output, salt, m_kib, t, root, nonce)
                        .map_err(|_| Status::Busy)?,
                )
            }
            None => None,
        };
        file.shares = match self.methods.shares {
            Some((k, n)) => {
                let mut secrets: Vec<[u8; KEY_LEN]> = Vec::with_capacity(self.shares.len());
                for slot in &self.shares {
                    secrets.push(*key_ref(slot).ok_or(Status::Malformed)?);
                }
                let block = keyring::shares_block(&file.id, k, n, &secrets, root, random_array)
                    .map_err(|_| Status::Busy);
                for secret in &mut secrets {
                    secret.zeroize();
                }
                Some(block?)
            }
            None => None,
        };
        Ok(())
    }

    pub fn write(&self, writer: &mut Writer<'_>, id: &[u8; keyring::ID_LEN]) {
        writer.u8(self.methods.byte());
        if let Some(slot) = &self.passphrase {
            writer.bytes(&slot[..keyring::PASSPHRASE_LEN]);
        }
        if let Some((k, n)) = self.methods.shares {
            writer.u8(k);
            writer.u8(n);
            for (index, slot) in (1u8..).zip(&self.shares) {
                if let Some(secret) = key_ref(slot) {
                    writer.u8(index);
                    writer.bytes(secret);
                    writer.bytes(&keyring::share_check(id, index, secret));
                }
            }
        }
    }

    pub fn passphrase(&self) -> Option<&[u8]> {
        self.passphrase
            .as_deref()
            .map(|slot| &slot[..keyring::PASSPHRASE_LEN])
    }

    pub fn share_secrets(&self) -> impl Iterator<Item = &[u8; KEY_LEN]> {
        self.shares.iter().filter_map(|slot| key_ref(slot))
    }
}

fn finish(writer: Writer<'_>, close: bool) -> Outcome {
    match writer.finish() {
        Ok(len) => Outcome {
            len,
            close,
            sealed: false,
        },
        Err(_) => Outcome {
            len: 0,
            close: true,
            sealed: false,
        },
    }
}

fn respond(out: &mut [u8], status: Status, id: u32, close: bool) -> Outcome {
    finish(Writer::response(out, status, id), close)
}

pub fn new_keyring(
    arena: &Arena,
    methods: RekeyMethods,
    argon: Option<(u32, u8)>,
    now: u64,
) -> Result<(KeyringFile, UnsealMaterial), Status> {
    let id_bytes: [u8; keyring::ID_LEN] = random_array().map_err(|_| Status::Busy)?;
    let mut root = arena.take(Class::Key).ok_or(Status::Busy)?;
    fill_random(&mut root[..KEY_LEN])?;
    let root_key = Zeroizing::new(*key_ref(&root).ok_or(Status::Malformed)?);
    let material = UnsealMaterial::draw(arena, methods)?;
    let mut file = KeyringFile {
        version: keyring::VERSION,
        id: id_bytes,
        revision: 1,
        passphrase: None,
        shares: None,
        body_nonce: [1; 24],
        body: Vec::new(),
    };
    material.apply(&mut file, &root_key, argon)?;
    let mut plain = arena.take(Class::Region).ok_or(Status::Busy)?;
    let mut rows: Vec<(EntryKind, u32)> = vec![(EntryKind::Kek, 1)];
    for key in PurposeKeyId::PERSISTENT {
        rows.push((
            EntryKind::Purpose,
            keyring::purpose_entry_id(key, 1).ok_or(Status::Malformed)?,
        ));
    }
    rows.sort_by_key(|(kind, id)| (kind.byte(), *id));
    for (position, (kind, id)) in rows.iter().enumerate() {
        let mut key = [0u8; KEY_LEN];
        fill_random(&mut key)?;
        let written = keyring::write_entry(
            &mut plain[position * ENTRY_LEN..(position + 1) * ENTRY_LEN],
            *kind,
            *id,
            EntryState::Active,
            now,
            &key,
        );
        key.zeroize();
        written.map_err(|_| Status::Malformed)?;
    }
    let len = rows.len() * ENTRY_LEN;
    let ring = keyring::ring_key(&root_key, &file.id).map_err(|_| Status::AuthFailed)?;
    let nonce = random_array().map_err(|_| Status::Busy)?;
    keyring::seal_body(&mut file, &ring, &plain[..len], nonce).map_err(|_| Status::Busy)?;
    Ok((file, material))
}
