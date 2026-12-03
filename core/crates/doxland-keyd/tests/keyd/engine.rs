use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use doxland_keyd::cli;
use doxland_keyd::engine::{Caller, DESTROY_FRESH, Engine, KEY_BACKUP_WINDOW, RETIRE_QUIET};
use doxland_keyd::files;
use doxland_keyd::status::Status as Report;
use doxland_keyd::sys::Arena;
use doxland_seal::dxw1::{WRAPPED_LEN, Wrapped};
use doxland_seal::proto::{self, LENGTH_LEN, Op, RekeyMethods, Status, Writer};
use doxland_seal::registry::Epoch;
use doxland_seal::{Domain, KEY_LEN, Principal, PurposeKeyId, Ref};

const START: u64 = 1_793_750_400;

struct Rig {
    engine: Engine,
    clock: Arc<AtomicU64>,
    share: String,
    dir: tempfile::TempDir,
}

fn rig_with(methods: RekeyMethods) -> (Rig, String) {
    let dir = tempfile::tempdir().unwrap();
    let mut printed = Vec::new();
    cli::create(dir.path(), methods, (65_536, 2), &mut printed).unwrap();
    let printed = String::from_utf8(printed).unwrap();
    let path = files::keyring_path(dir.path());
    let file = files::read_keyring(&path).unwrap();
    let clock = Arc::new(AtomicU64::new(START));
    let time = Arc::clone(&clock);
    let arena = Arena::new(8, true).unwrap();
    let engine = Engine::new(
        arena,
        path,
        file,
        Box::new(move || time.load(Ordering::SeqCst)),
        false,
    );
    let share = printed
        .lines()
        .find(|line| line.starts_with("dxs1-"))
        .unwrap_or_default()
        .to_owned();
    (
        Rig {
            engine,
            clock,
            share,
            dir,
        },
        printed,
    )
}

fn rig() -> Rig {
    rig_with(RekeyMethods {
        passphrase: false,
        shares: Some((1, 1)),
    })
    .0
}

fn frame(op: Op, fill: impl FnOnce(&mut Writer<'_>)) -> Vec<u8> {
    let mut buf = vec![0u8; LENGTH_LEN + proto::FRAME_MAX];
    let mut writer = Writer::request(&mut buf, op, 42);
    fill(&mut writer);
    let len = writer.finish().unwrap();
    buf[LENGTH_LEN..len].to_vec()
}

struct Answer {
    status: Status,
    fields: Vec<u8>,
    close: bool,
    sealed: bool,
}

impl Rig {
    fn call(&mut self, caller: Caller, request: &[u8]) -> Answer {
        let mut out = vec![0u8; LENGTH_LEN + proto::FRAME_MAX];
        let outcome = self.engine.handle(caller, request, &mut out);
        let (status, id, fields) = proto::parse_response(&out[LENGTH_LEN..outcome.len]).unwrap();
        assert!(id == 42 || status == Status::Malformed);
        Answer {
            status,
            fields: fields.to_vec(),
            close: outcome.close,
            sealed: outcome.sealed,
        }
    }

    fn unseal(&mut self) {
        let share = self.share.clone();
        let answer = self.call(
            Caller::Operator,
            &frame(Op::UnsealShare, |w| {
                w.u8(u8::try_from(share.len()).unwrap());
                w.bytes(share.as_bytes());
            }),
        );
        assert_eq!(answer.status, Status::Ok);
        assert_eq!(answer.fields[0], 1);
        assert!(self.engine.unsealed());
    }

    fn advance(&self, seconds: u64) {
        self.clock.fetch_add(seconds, Ordering::SeqCst);
    }

    fn new_dek(
        &mut self,
        principal: Principal,
        domain: Domain,
        reference: &str,
    ) -> (Vec<u8>, Wrapped) {
        let answer = self.call(
            Caller::Service(principal),
            &frame(Op::NewDek, |w| {
                w.u8(domain.id());
                w.reference(Ref::new(reference).unwrap());
            }),
        );
        assert_eq!(answer.status, Status::Ok, "{:?}", answer.status);
        (
            answer.fields[..KEY_LEN].to_vec(),
            Wrapped::parse(&answer.fields[KEY_LEN..]).unwrap(),
        )
    }

    fn unwrap(&mut self, principal: Principal, items: &[(Domain, &str, Wrapped)]) -> Answer {
        self.call(
            Caller::Service(principal),
            &frame(Op::Unwrap, |w| {
                w.u16(u16::try_from(items.len()).unwrap());
                for (domain, reference, wrapped) in items {
                    w.u8(domain.id());
                    w.reference(Ref::new(reference).unwrap());
                    w.bytes(wrapped.as_bytes());
                }
            }),
        )
    }

    fn purpose(&mut self, principal: Principal, key: PurposeKeyId, version: u32) -> Answer {
        self.call(
            Caller::Service(principal),
            &frame(Op::PurposeKey, |w| {
                w.u8(key.id());
                w.u32(version);
            }),
        )
    }

    fn admin(&mut self, op: Op, fill: impl FnOnce(&mut Writer<'_>)) -> Answer {
        self.call(Caller::Operator, &frame(op, fill))
    }

    fn status(&mut self) -> Report {
        let answer = self.admin(Op::Status, |_| {});
        assert_eq!(answer.status, Status::Ok);
        Report::parse(&answer.fields).unwrap()
    }

    fn usage(&mut self, principal: Principal, generation: u32, domain: Domain, rows: u64) {
        let answer = self.call(
            Caller::Service(principal),
            &frame(Op::GenUsage, |w| {
                w.u32(generation);
                w.u8(domain.id());
                w.u64(rows);
            }),
        );
        assert_eq!(answer.status, Status::Ok);
    }
}

#[test]
fn sealed_state_answers_only_hello() {
    let mut rig = rig();
    let hello = rig.call(Caller::Service(Principal::Core), &frame(Op::Hello, |_| {}));
    assert_eq!(hello.status, Status::Ok);
    let parsed = proto::Hello::parse(&hello.fields).unwrap();
    assert!(!parsed.unsealed);
    assert_eq!(parsed.principal, Principal::Core.id());
    assert_eq!(parsed.ip_epoch, Epoch::Day.number(START));
    let answer = rig.call(
        Caller::Service(Principal::Core),
        &frame(Op::NewDek, |w| {
            w.u8(1);
            w.reference(Ref::new("AbCdEfGh1234").unwrap());
        }),
    );
    assert_eq!(answer.status, Status::Sealed);
    assert!(!answer.close);
    assert_eq!(
        rig.purpose(Principal::Core, PurposeKeyId::CoreIds, 0)
            .status,
        Status::Sealed
    );
    let status = rig.status();
    assert!(!status.unsealed);
    assert_eq!(status.revision, 1);
    assert!(status.generations.is_empty());
}

#[test]
fn authorisation_matrix() {
    let mut rig = rig();
    rig.unseal();
    for principal in Principal::ALL {
        for domain_id in [
            0x00u8, 0x01, 0x0A, 0x1F, 0x20, 0x3F, 0x40, 0x5F, 0x60, 0x7F, 0x80, 0xFF,
        ] {
            let domain = Domain::new(domain_id);
            let answer = rig.call(
                Caller::Service(principal),
                &frame(Op::NewDek, |w| {
                    w.u8(domain_id);
                    w.reference(Ref::new("ref").unwrap());
                }),
            );
            if principal.owns_domain(domain) {
                assert_eq!(answer.status, Status::Ok, "{principal:?} {domain_id:#x}");
                assert!(!answer.close);
            } else {
                assert_eq!(
                    answer.status,
                    Status::Denied,
                    "{principal:?} {domain_id:#x}"
                );
                assert!(answer.close);
            }
        }
        for key in PurposeKeyId::ALL {
            let answer = rig.purpose(principal, key, 0);
            if principal.may_use(key) {
                assert_eq!(answer.status, Status::Ok, "{principal:?} {key:?}");
            } else {
                assert_eq!(answer.status, Status::Denied, "{principal:?} {key:?}");
                assert!(answer.close);
            }
        }
        for op in [
            Op::Status,
            Op::UnsealPassphrase,
            Op::Seal,
            Op::KekRotate,
            Op::RekeyRoot,
        ] {
            let answer = rig.call(
                Caller::Service(principal),
                &frame(op, |w| match op {
                    Op::UnsealPassphrase => {
                        w.u16(1);
                        w.u8(b'A');
                    }
                    Op::RekeyRoot => w.u8(1),
                    _ => {}
                }),
            );
            assert_eq!(answer.status, Status::Denied, "{principal:?} {op:?}");
            assert!(answer.close);
        }
    }
    for op in [Op::NewDek, Op::Unwrap, Op::PurposeKey, Op::GenUsage] {
        let answer = rig.call(
            Caller::Operator,
            &frame(op, |w| match op {
                Op::NewDek => {
                    w.u8(1);
                    w.reference(Ref::new("x").unwrap());
                }
                Op::PurposeKey => {
                    w.u8(1);
                    w.u32(0);
                }
                Op::GenUsage => {
                    w.u32(1);
                    w.u8(1);
                    w.u64(0);
                }
                _ => {}
            }),
        );
        assert!(answer.status == Status::Denied || answer.status == Status::Malformed);
        assert!(answer.close);
    }
    let (_, wrapped) = rig.new_dek(Principal::Core, Domain::PASTE, "AbCdEfGh1234");
    let mixed = rig.unwrap(
        Principal::Core,
        &[
            (Domain::PASTE, "AbCdEfGh1234", wrapped),
            (Domain::WEB_USER, "AbCdEfGh1234", wrapped),
        ],
    );
    assert_eq!(mixed.status, Status::Denied);
    assert!(mixed.close);
}

#[test]
fn data_keys_wrap_unwrap_and_bind() {
    let mut rig = rig();
    rig.unseal();
    let (dek, wrapped) = rig.new_dek(Principal::Core, Domain::PASTE, "AbCdEfGh1234");
    assert_eq!(wrapped.generation(), 1);
    let (other, _) = rig.new_dek(Principal::Core, Domain::PASTE, "AbCdEfGh1234");
    assert_ne!(dek, other);
    let answer = rig.unwrap(
        Principal::Core,
        &[
            (Domain::PASTE, "AbCdEfGh1234", wrapped),
            (Domain::PASTE, "AbCdEfGh1235", wrapped),
            (Domain::REPORT, "AbCdEfGh1234", wrapped),
        ],
    );
    assert_eq!(answer.status, Status::Ok);
    assert_eq!(answer.fields.len(), 3 * (1 + KEY_LEN));
    assert_eq!(answer.fields[0], Status::Ok.byte());
    assert_eq!(&answer.fields[1..=KEY_LEN], dek.as_slice());
    for item in answer.fields.chunks(1 + KEY_LEN).skip(1) {
        assert_eq!(item[0], Status::AuthFailed.byte());
        assert!(item[1..].iter().all(|b| *b == 0));
    }
    let mut unknown = *wrapped.as_bytes();
    unknown[5..9].copy_from_slice(&9u32.to_be_bytes());
    let unknown = Wrapped::parse(&unknown).unwrap();
    let answer = rig.unwrap(Principal::Core, &[(Domain::PASTE, "AbCdEfGh1234", unknown)]);
    assert_eq!(answer.fields[0], Status::UnknownGeneration.byte());
}

#[test]
fn kek_rotation_rewrap_retire_and_destroy() {
    let mut rig = rig();
    rig.unseal();
    let (dek, old) = rig.new_dek(Principal::Core, Domain::PASTE, "AbCdEfGh1234");
    let rotated = rig.admin(Op::KekRotate, |_| {});
    assert_eq!(rotated.status, Status::Ok);
    assert_eq!(
        u32::from_be_bytes(rotated.fields[..4].try_into().unwrap()),
        2
    );
    assert_eq!(rig.engine.revision(), 2);
    let (_, new) = rig.new_dek(Principal::Core, Domain::PASTE, "BbCdEfGh1234");
    assert_eq!(new.generation(), 2);
    let rewrap = rig.call(
        Caller::Service(Principal::Core),
        &frame(Op::Rewrap, |w| {
            w.u16(1);
            w.u8(Domain::PASTE.id());
            w.reference(Ref::new("AbCdEfGh1234").unwrap());
            w.bytes(old.as_bytes());
        }),
    );
    assert_eq!(rewrap.status, Status::Ok);
    assert_eq!(rewrap.fields[0], Status::Ok.byte());
    let moved = Wrapped::parse(&rewrap.fields[1..=WRAPPED_LEN]).unwrap();
    assert_eq!(moved.generation(), 2);
    let answer = rig.unwrap(Principal::Core, &[(Domain::PASTE, "AbCdEfGh1234", moved)]);
    assert_eq!(&answer.fields[1..], dek.as_slice());
    let early = rig.admin(Op::KekRetire, |w| w.u32(1));
    assert_eq!(early.status, Status::Limit);
    for principal in [Principal::Core, Principal::Web, Principal::Tgbot] {
        let domain = Domain::new(match principal {
            Principal::Core => 0x01,
            Principal::Web => 0x20,
            _ => 0x40,
        });
        rig.usage(principal, 1, domain, 0);
    }
    rig.usage(Principal::Pay, 1, Domain::new(0x60), 3);
    rig.advance(RETIRE_QUIET);
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Limit);
    rig.usage(Principal::Pay, 1, Domain::new(0x60), 0);
    rig.advance(RETIRE_QUIET - 1);
    report_zero(&mut rig, 1);
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Limit);
    rig.advance(1);
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Ok);
    let answer = rig.unwrap(Principal::Core, &[(Domain::PASTE, "AbCdEfGh1234", old)]);
    assert_eq!(answer.fields[0], Status::RetiredGeneration.byte());
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(2)).status, Status::Limit);
    assert_eq!(
        rig.admin(Op::KekDestroy, |w| w.u32(1)).status,
        Status::Limit
    );
    rig.advance(KEY_BACKUP_WINDOW);
    assert_eq!(
        rig.admin(Op::KekDestroy, |w| w.u32(1)).status,
        Status::Limit
    );
    report_zero(&mut rig, 1);
    rig.usage(Principal::Web, 1, Domain::new(0x21), 2);
    assert_eq!(
        rig.admin(Op::KekDestroy, |w| w.u32(1)).status,
        Status::Limit
    );
    rig.usage(Principal::Web, 1, Domain::new(0x21), 0);
    rig.advance(DESTROY_FRESH + 1);
    assert_eq!(
        rig.admin(Op::KekDestroy, |w| w.u32(1)).status,
        Status::Limit
    );
    report_zero(&mut rig, 1);
    rig.usage(Principal::Web, 1, Domain::new(0x21), 0);
    assert_eq!(rig.admin(Op::KekDestroy, |w| w.u32(1)).status, Status::Ok);
    let unknown = rig.call(
        Caller::Service(Principal::Core),
        &frame(Op::GenUsage, |w| {
            w.u32(1);
            w.u8(Domain::PASTE.id());
            w.u64(0);
        }),
    );
    assert_eq!(unknown.status, Status::UnknownGeneration);
    let answer = rig.unwrap(Principal::Core, &[(Domain::PASTE, "AbCdEfGh1234", old)]);
    assert_eq!(answer.fields[0], Status::UnknownGeneration.byte());
    assert_eq!(
        rig.admin(Op::KekDestroy, |w| w.u32(1)).status,
        Status::UnknownGeneration
    );
    let status = rig.status();
    assert_eq!(status.generations.len(), 1);
    assert_eq!(status.revision, 8);
    let file = files::read_keyring(&files::keyring_path(rig.dir.path())).unwrap();
    assert_eq!(file.version, doxland_seal::keyring::VERSION);
}

const REPORTERS: [(Principal, u8); 4] = [
    (Principal::Core, 0x01),
    (Principal::Web, 0x20),
    (Principal::Tgbot, 0x40),
    (Principal::Pay, 0x60),
];

fn report_zero(rig: &mut Rig, generation: u32) {
    for (principal, domain) in REPORTERS {
        rig.usage(principal, generation, Domain::new(domain), 0);
    }
}

fn restarted(rig: &Rig) -> Engine {
    let path = files::keyring_path(rig.dir.path());
    let file = files::read_keyring(&path).unwrap();
    let time = Arc::clone(&rig.clock);
    Engine::new(
        Arena::new(8, true).unwrap(),
        path,
        file,
        Box::new(move || time.load(Ordering::SeqCst)),
        false,
    )
}

#[test]
fn the_retirement_wait_survives_a_restart_and_restarts_only_on_rows() {
    let mut rig = rig();
    rig.unseal();
    assert_eq!(rig.admin(Op::KekRotate, |_| {}).status, Status::Ok);
    let before = rig.engine.revision();
    report_zero(&mut rig, 1);
    assert_eq!(rig.engine.revision(), before + 4);
    report_zero(&mut rig, 1);
    assert_eq!(
        rig.engine.revision(),
        before + 4,
        "a continuing run writes nothing"
    );
    rig.advance(RETIRE_QUIET / 2);
    rig.engine = restarted(&rig);
    assert!(!rig.engine.unsealed());
    rig.unseal();
    let kept = rig.status();
    let retiring = kept.generations.iter().find(|g| g.generation == 1).unwrap();
    assert_eq!(
        retiring.zero_runs.len(),
        4,
        "every run survived the restart"
    );
    assert!(
        retiring
            .zero_runs
            .iter()
            .all(|(_, since)| *since == START / 60 * 60)
    );
    assert!(
        kept.textfile()
            .contains("doxland_keyd_zero_run_seconds{principal=\"pay\"}")
    );
    rig.advance(RETIRE_QUIET / 2);
    assert_eq!(
        rig.admin(Op::KekRetire, |w| w.u32(1)).status,
        Status::Limit,
        "every reporter needs a zero report after the restart"
    );
    let ready = rig.engine.revision();
    rig.usage(Principal::Web, 1, Domain::new(0x21), 5);
    assert_eq!(rig.engine.revision(), ready + 1, "rows end the run at once");
    report_zero(&mut rig, 1);
    assert_eq!(rig.engine.revision(), ready + 1);
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Limit);
    rig.usage(Principal::Web, 1, Domain::new(0x21), 0);
    assert_eq!(rig.engine.revision(), ready + 2, "a new run begins");
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Limit);
    rig.advance(RETIRE_QUIET - 1);
    report_zero(&mut rig, 1);
    rig.usage(Principal::Web, 1, Domain::new(0x21), 0);
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Limit);
    rig.advance(1);
    rig.engine = restarted(&rig);
    rig.unseal();
    report_zero(&mut rig, 1);
    rig.usage(Principal::Web, 1, Domain::new(0x21), 0);
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Ok);
    let path = files::keyring_path(rig.dir.path());
    let file = files::read_keyring(&path).unwrap();
    assert_eq!(file.version, doxland_seal::keyring::VERSION);
    assert_eq!(file.revision, rig.engine.revision());
}

#[test]
fn a_run_dated_in_the_future_counts_as_beginning_now() {
    let mut rig = rig();
    rig.unseal();
    assert_eq!(rig.admin(Op::KekRotate, |_| {}).status, Status::Ok);
    rig.advance(10 * RETIRE_QUIET);
    report_zero(&mut rig, 1);
    rig.clock.fetch_sub(10 * RETIRE_QUIET, Ordering::SeqCst);
    let before = rig.engine.revision();
    report_zero(&mut rig, 1);
    assert_eq!(rig.engine.revision(), before + 4);
    rig.advance(RETIRE_QUIET - 1);
    report_zero(&mut rig, 1);
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Limit);
    rig.advance(1);
    report_zero(&mut rig, 1);
    assert_eq!(rig.admin(Op::KekRetire, |w| w.u32(1)).status, Status::Ok);
}

#[test]
fn only_retiring_generations_keep_runs() {
    let mut rig = rig();
    rig.unseal();
    let before = rig.engine.revision();
    report_zero(&mut rig, 1);
    assert_eq!(
        rig.engine.revision(),
        before,
        "the active generation keeps no run"
    );
    assert_eq!(rig.admin(Op::KekRotate, |_| {}).status, Status::Ok);
    report_zero(&mut rig, 2);
    assert_eq!(rig.engine.revision(), before + 1);
    let unknown = rig.call(
        Caller::Service(Principal::Core),
        &frame(Op::GenUsage, |w| {
            w.u32(9);
            w.u8(Domain::PASTE.id());
            w.u64(0);
        }),
    );
    assert_eq!(unknown.status, Status::UnknownGeneration);
    assert_eq!(rig.engine.revision(), before + 1);
}

#[test]
fn keyring_survives_a_restart() {
    let (mut rig, printed) = rig_with(RekeyMethods {
        passphrase: false,
        shares: Some((2, 3)),
    });
    let shares: Vec<String> = printed.lines().map(str::to_owned).collect();
    assert_eq!(shares.len(), 3);
    let submit = |rig: &mut Rig, share: &str| {
        rig.call(
            Caller::Operator,
            &frame(Op::UnsealShare, |w| {
                w.u8(u8::try_from(share.len()).unwrap());
                w.bytes(share.as_bytes());
            }),
        )
    };
    let first = submit(&mut rig, &shares[0]);
    assert_eq!(
        (
            first.status,
            first.fields[0],
            first.fields[1],
            first.fields[2]
        ),
        (Status::Ok, 0, 1, 2)
    );
    assert_eq!(submit(&mut rig, &shares[0]).fields[1], 1);
    let mut typo = shares[1].clone();
    let last = typo.pop().unwrap();
    typo.push(if last == 'A' { 'B' } else { 'A' });
    assert_eq!(submit(&mut rig, &typo).status, Status::AuthFailed);
    let done = submit(&mut rig, &shares[2]);
    assert_eq!((done.status, done.fields[0]), (Status::Ok, 1));
    assert!(rig.engine.unsealed());
    assert_eq!(rig.admin(Op::KekRotate, |_| {}).status, Status::Ok);
    let path = files::keyring_path(rig.dir.path());
    let file = files::read_keyring(&path).unwrap();
    assert_eq!(file.revision, 2);
    let mut fresh = Engine::new(
        Arena::new(8, true).unwrap(),
        path,
        file,
        Box::new(|| START),
        false,
    );
    let mut out = vec![0u8; LENGTH_LEN + proto::FRAME_MAX];
    for share in [&shares[1], &shares[2]] {
        let request = frame(Op::UnsealShare, |w| {
            w.u8(u8::try_from(share.len()).unwrap());
            w.bytes(share.as_bytes());
        });
        fresh.handle(Caller::Operator, &request, &mut out);
    }
    assert!(fresh.unsealed());
    assert_eq!(fresh.revision(), 2);
}

#[test]
fn foreign_shares_and_missing_methods_are_refused() {
    let mut rig = rig();
    let mut out = Vec::new();
    let dir = tempfile::tempdir().unwrap();
    cli::create(
        dir.path(),
        RekeyMethods {
            passphrase: false,
            shares: Some((1, 1)),
        },
        (65_536, 2),
        &mut out,
    )
    .unwrap();
    let foreign = String::from_utf8(out).unwrap().trim().to_owned();
    for _ in 0..5 {
        let answer = rig.call(
            Caller::Operator,
            &frame(Op::UnsealShare, |w| {
                w.u8(u8::try_from(foreign.len()).unwrap());
                w.bytes(foreign.as_bytes());
            }),
        );
        assert_eq!(answer.status, Status::AuthFailed);
    }
    let answer = rig.call(
        Caller::Operator,
        &frame(Op::UnsealPassphrase, |w| {
            w.u16(29);
            w.bytes(b"AAAAA-AAAAA-AAAAA-AAAAA-AAAAA");
        }),
    );
    assert_eq!(answer.status, Status::AuthFailed);
    assert!(!rig.engine.unsealed());
    rig.unseal();
}

#[test]
fn passphrase_unseal_and_backoff() {
    let (mut rig, printed) = rig_with(RekeyMethods {
        passphrase: true,
        shares: None,
    });
    let passphrase = printed.lines().next().unwrap().to_owned();
    assert_eq!(passphrase.len(), 29);
    let wrong = |rig: &mut Rig| {
        rig.call(
            Caller::Operator,
            &frame(Op::UnsealPassphrase, |w| {
                w.u16(29);
                w.bytes(b"AAAAA-AAAAA-AAAAA-AAAAA-AAAAA");
            }),
        )
    };
    for _ in 0..5 {
        assert_eq!(wrong(&mut rig).status, Status::AuthFailed);
    }
    assert_eq!(rig.status().failures, 5);
    assert!(rig.status().backoff >= 60);
    let blocked = rig.call(
        Caller::Operator,
        &frame(Op::UnsealPassphrase, |w| {
            w.u16(29);
            w.bytes(passphrase.as_bytes());
        }),
    );
    assert_eq!(blocked.status, Status::Limit);
    rig.advance(60);
    let lower = passphrase.to_ascii_lowercase().replace('-', " ");
    let answer = rig.call(
        Caller::Operator,
        &frame(Op::UnsealPassphrase, |w| {
            w.u16(u16::try_from(lower.len()).unwrap());
            w.bytes(lower.as_bytes());
        }),
    );
    assert_eq!(answer.status, Status::Ok);
    assert!(rig.engine.unsealed());
    assert_eq!(rig.status().failures, 0);
}

#[test]
fn purpose_and_epoch_keys() {
    let mut rig = rig();
    rig.unseal();
    let ids = rig.purpose(Principal::Core, PurposeKeyId::CoreIds, 0);
    assert_eq!(u32::from_be_bytes(ids.fields[..4].try_into().unwrap()), 1);
    assert_eq!(&ids.fields[4 + KEY_LEN..], &[0u8; 8]);
    let same = rig.purpose(Principal::Core, PurposeKeyId::CoreIds, 1);
    assert_eq!(same.fields, ids.fields);
    assert_eq!(
        rig.purpose(Principal::Core, PurposeKeyId::CoreIds, 2)
            .status,
        Status::UnknownGeneration
    );
    let rotated = rig.admin(Op::PurposeRotate, |w| w.u8(PurposeKeyId::CoreSearch.id()));
    assert_eq!(
        u32::from_be_bytes(rotated.fields[..4].try_into().unwrap()),
        2
    );
    let current = rig.purpose(Principal::Core, PurposeKeyId::CoreSearch, 0);
    assert_eq!(
        u32::from_be_bytes(current.fields[..4].try_into().unwrap()),
        2
    );
    assert_eq!(
        rig.purpose(Principal::Core, PurposeKeyId::CoreSearch, 1)
            .status,
        Status::Ok
    );
    assert_eq!(
        rig.admin(Op::PurposeRetire, |w| {
            w.u8(2);
            w.u32(2);
        })
        .status,
        Status::Limit
    );
    assert_eq!(
        rig.admin(Op::PurposeRetire, |w| {
            w.u8(2);
            w.u32(1);
        })
        .status,
        Status::Ok
    );
    assert_eq!(
        rig.purpose(Principal::Core, PurposeKeyId::CoreSearch, 1)
            .status,
        Status::RetiredGeneration
    );
    assert_eq!(
        rig.admin(Op::PurposeRotate, |w| w.u8(PurposeKeyId::Ip.id()))
            .status,
        Status::Limit
    );
    let day = Epoch::Day.number(START);
    let today = rig.purpose(Principal::Core, PurposeKeyId::Ip, 0);
    assert_eq!(
        u32::from_be_bytes(today.fields[..4].try_into().unwrap()),
        day
    );
    let web_today = rig.purpose(Principal::Web, PurposeKeyId::Ip, day);
    assert_eq!(web_today.fields, today.fields);
    assert_eq!(
        rig.purpose(Principal::Core, PurposeKeyId::Ip, day - 1)
            .status,
        Status::UnknownGeneration
    );
    rig.advance(86_400);
    let tomorrow = rig.purpose(Principal::Core, PurposeKeyId::Ip, 0);
    assert_ne!(
        tomorrow.fields[4..4 + KEY_LEN],
        today.fields[4..4 + KEY_LEN]
    );
    assert_eq!(
        rig.purpose(Principal::Core, PurposeKeyId::Ip, day).fields,
        today.fields
    );
    rig.advance(86_400);
    assert_eq!(
        rig.purpose(Principal::Core, PurposeKeyId::Ip, day).status,
        Status::UnknownGeneration
    );
    let hour = rig.purpose(Principal::Core, PurposeKeyId::CoreCache, 0);
    assert_eq!(
        u64::from_be_bytes(hour.fields[4 + KEY_LEN..].try_into().unwrap()),
        Epoch::Hour.not_after(u32::from_be_bytes(hour.fields[..4].try_into().unwrap()))
    );
}

#[test]
fn seal_wipes_and_rekey_issues_new_material() {
    let mut rig = rig();
    rig.unseal();
    let (_, wrapped) = rig.new_dek(Principal::Web, Domain::WEB_USER, "user");
    let rekey = rig.admin(Op::RekeyRoot, |w| {
        w.u8(0b10);
        w.u8(1);
        w.u8(1);
    });
    assert_eq!(rekey.status, Status::Ok);
    let id = rig.status().keyring_id;
    let material = doxland_keyd::ctl::render_material(&rekey.fields[8..], &id).unwrap();
    let new_share = material.trim().to_owned();
    assert_ne!(new_share, rig.share);
    let sealed = rig.admin(Op::Seal, |_| {});
    assert!(sealed.sealed);
    assert!(!rig.engine.unsealed());
    assert_eq!(
        rig.unwrap(Principal::Web, &[(Domain::WEB_USER, "user", wrapped)])
            .status,
        Status::Sealed
    );
    let old = rig.share.clone();
    let refused = rig.call(
        Caller::Operator,
        &frame(Op::UnsealShare, |w| {
            w.u8(u8::try_from(old.len()).unwrap());
            w.bytes(old.as_bytes());
        }),
    );
    assert_eq!(refused.status, Status::AuthFailed);
    rig.share = new_share;
    rig.unseal();
    let answer = rig.unwrap(Principal::Web, &[(Domain::WEB_USER, "user", wrapped)]);
    assert_eq!(answer.fields[0], Status::Ok.byte());
}

#[test]
fn malformed_frames_close() {
    let mut rig = rig();
    let mut out = vec![0u8; LENGTH_LEN + proto::FRAME_MAX];
    for bad in [
        &b""[..],
        b"DXK1",
        b"DXK1\x01\x00\x00\x00\x01\x00",
        b"XXXX\x01\x00\x00\x00\x01",
    ] {
        let outcome = rig
            .engine
            .handle(Caller::Service(Principal::Core), bad, &mut out);
        assert!(outcome.close);
        let (status, _, _) = proto::parse_response(&out[LENGTH_LEN..outcome.len]).unwrap();
        assert_eq!(status, Status::Malformed);
    }
}
