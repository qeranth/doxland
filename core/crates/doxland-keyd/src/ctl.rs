use std::io::{self, BufRead, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use doxland_seal::keyring::{self, ID_LEN, PASSPHRASE_LEN, SHARE_CHECK_LEN};
use doxland_seal::proto::{
    self, Cursor, FRAME_MAX, LENGTH_LEN, Op, PASSPHRASE_MAX, RekeyMethods, SHARE_MAX, Status,
    Writer,
};
use doxland_seal::{KEY_LEN, PurposeKeyId};
use zeroize::{Zeroize, Zeroizing};

use crate::files;
use crate::status;

pub const EXIT_OK: u8 = 0;
pub const EXIT_REFUSED: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_UNREACHABLE: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    Text,
    Json,
    Textfile(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Status(Output),
    Unseal { share: bool },
    Seal,
    KekRotate,
    KekRetire(u32),
    KekDestroy(u32),
    PurposeRotate(PurposeKeyId),
    PurposeRetire(PurposeKeyId, u32),
    RekeyRoot(RekeyMethods),
}

pub const CALL_TIMEOUT: Duration = Duration::from_mins(2);

#[derive(Debug)]
pub enum CtlError {
    Usage(String),
    Unreachable(io::ErrorKind),
    Refused(Status),
    Protocol,
}

impl CtlError {
    pub fn exit_code(&self) -> u8 {
        match self {
            CtlError::Usage(_) => EXIT_USAGE,
            CtlError::Unreachable(_) => EXIT_UNREACHABLE,
            CtlError::Refused(_) | CtlError::Protocol => EXIT_REFUSED,
        }
    }

    pub fn message(&self) -> String {
        match self {
            CtlError::Usage(text) => text.clone(),
            CtlError::Unreachable(kind) => format!(
                "keyd is not reachable on that socket: {}",
                unreachable_reason(*kind)
            ),
            CtlError::Refused(status) => format!("keyd refused: {}", status.code()),
            CtlError::Protocol => "keyd sent an answer that does not parse".to_owned(),
        }
    }
}

fn usage(text: &str) -> CtlError {
    CtlError::Usage(text.to_owned())
}

pub fn unreachable_reason(kind: io::ErrorKind) -> &'static str {
    match kind {
        io::ErrorKind::NotFound => "no socket at that path",
        io::ErrorKind::ConnectionRefused => "nothing listens on the socket",
        io::ErrorKind::PermissionDenied => "this user may not use the socket",
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "keyd did not answer in time",
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::BrokenPipe
        | io::ErrorKind::UnexpectedEof => "keyd closed the connection",
        _ => "the connection failed",
    }
}

fn cut(error: &io::Error) -> CtlError {
    CtlError::Unreachable(error.kind())
}

pub fn parse_shares(value: &str) -> Option<(u8, u8)> {
    let (k, n) = value.split_once('/')?;
    let k: u8 = k.parse().ok()?;
    let n: u8 = n.parse().ok()?;
    (k >= 1 && k <= n && n <= keyring::SHARES_MAX).then_some((k, n))
}

fn number(value: Option<&String>, what: &str) -> Result<u32, CtlError> {
    value
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v > 0)
        .ok_or_else(|| usage(&format!("{what} must be a positive number")))
}

pub fn parse(args: &[String]) -> Result<Command, CtlError> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["status"] => Ok(Command::Status(Output::Text)),
        ["status", "--json"] => Ok(Command::Status(Output::Json)),
        ["status", "--textfile", path] => {
            Ok(Command::Status(Output::Textfile(PathBuf::from(path))))
        }
        ["unseal"] => Ok(Command::Unseal { share: false }),
        ["unseal", "--share"] => Ok(Command::Unseal { share: true }),
        ["seal"] => Ok(Command::Seal),
        ["kek", "rotate"] => Ok(Command::KekRotate),
        ["kek", "retire", _] => Ok(Command::KekRetire(number(args.get(2), "GEN")?)),
        ["kek", "destroy", _] => Ok(Command::KekDestroy(number(args.get(2), "GEN")?)),
        ["purpose", "rotate", name] => PurposeKeyId::parse(name)
            .filter(|key| key.epoch().is_none())
            .map(Command::PurposeRotate)
            .ok_or_else(|| usage("unknown or epoch purpose")),
        ["purpose", "retire", name, _] => {
            let key = PurposeKeyId::parse(name)
                .filter(|key| key.epoch().is_none())
                .ok_or_else(|| usage("unknown or epoch purpose"))?;
            Ok(Command::PurposeRetire(key, number(args.get(3), "VERSION")?))
        }
        ["rekey-root", rest @ ..] => {
            let mut methods = RekeyMethods {
                passphrase: false,
                shares: None,
            };
            let mut iter = rest.iter();
            while let Some(flag) = iter.next() {
                match *flag {
                    "--passphrase" if !methods.passphrase => methods.passphrase = true,
                    "--shares" if methods.shares.is_none() => {
                        methods.shares =
                            Some(iter.next().and_then(|v| parse_shares(v)).ok_or_else(|| {
                                usage("--shares takes K/N with 1 <= K <= N <= 7")
                            })?);
                    }
                    _ => return Err(usage("rekey-root takes --passphrase and --shares K/N")),
                }
            }
            if methods.valid() {
                Ok(Command::RekeyRoot(methods))
            } else {
                Err(usage("rekey-root needs --passphrase, --shares K/N or both"))
            }
        }
        _ => Err(usage(
            "commands: status [--json | --textfile PATH], unseal [--share], seal, kek rotate, kek retire GEN, kek destroy GEN, purpose rotate NAME, purpose retire NAME VERSION, rekey-root [--passphrase] [--shares K/N]",
        )),
    }
}

fn read_secret(prompt: &str, max: usize) -> Result<Zeroizing<Vec<u8>>, CtlError> {
    let stdin = io::stdin();
    let terminal = rustix::termios::isatty(&stdin);
    let mut out = Zeroizing::new(Vec::with_capacity(128));
    if terminal {
        let original = rustix::termios::tcgetattr(&stdin).map_err(|_| CtlError::Protocol)?;
        let mut silent = original.clone();
        silent.local_modes.remove(rustix::termios::LocalModes::ECHO);
        let _ = io::stderr().write_all(prompt.as_bytes());
        rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, &silent)
            .map_err(|_| CtlError::Protocol)?;
        let read = stdin.lock().read_until(b'\n', &mut out);
        let _ =
            rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, &original);
        let _ = io::stderr().write_all(b"\n");
        read.map_err(|_| usage("could not read the secret"))?;
    } else {
        stdin
            .lock()
            .take(u64::try_from(max + 2).unwrap_or(u64::MAX))
            .read_to_end(&mut out)
            .map_err(|_| usage("could not read the secret"))?;
    }
    while out.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
        out.pop();
    }
    if out.is_empty() || out.len() > max {
        return Err(usage("the secret is empty or too long"));
    }
    Ok(out)
}

pub fn call(socket: &Path, op: Op, fields: &[u8]) -> Result<Zeroizing<Vec<u8>>, CtlError> {
    let mut stream = UnixStream::connect(socket).map_err(|error| cut(&error))?;
    stream
        .set_read_timeout(Some(CALL_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(CALL_TIMEOUT)))
        .map_err(|error| cut(&error))?;
    let mut request = Zeroizing::new(vec![0u8; LENGTH_LEN + proto::HEADER_LEN + fields.len()]);
    let mut writer = Writer::request(&mut request, op, 1);
    writer.bytes(fields);
    let len = writer.finish().map_err(|_| CtlError::Protocol)?;
    stream
        .write_all(&request[..len])
        .map_err(|error| cut(&error))?;
    let mut prefix = [0u8; LENGTH_LEN];
    stream
        .read_exact(&mut prefix)
        .map_err(|error| cut(&error))?;
    let len = proto::frame_len(prefix).map_err(|_| CtlError::Protocol)?;
    if len > FRAME_MAX {
        return Err(CtlError::Protocol);
    }
    let mut body = Zeroizing::new(vec![0u8; len]);
    stream.read_exact(&mut body).map_err(|error| cut(&error))?;
    let (status, id, _) = proto::parse_response(&body).map_err(|_| CtlError::Protocol)?;
    if id != 1 {
        return Err(CtlError::Protocol);
    }
    if status != Status::Ok {
        return Err(CtlError::Refused(status));
    }
    Ok(body)
}

fn fields(body: &[u8]) -> &[u8] {
    body.get(proto::HEADER_LEN..).unwrap_or_default()
}

pub fn status(socket: &Path) -> Result<status::Status, CtlError> {
    let body = call(socket, Op::Status, &[])?;
    status::Status::parse(fields(&body)).map_err(|_| CtlError::Protocol)
}

pub fn render_material(fields: &[u8], id: &[u8; ID_LEN]) -> Result<Zeroizing<String>, CtlError> {
    let mut cursor = Cursor::new(fields);
    let methods = cursor.u8().map_err(|_| CtlError::Protocol)?;
    let mut out = Zeroizing::new(String::new());
    if methods & 1 != 0 {
        let passphrase = cursor
            .take(PASSPHRASE_LEN)
            .map_err(|_| CtlError::Protocol)?;
        out.push_str(&keyring::format_passphrase(passphrase));
        out.push('\n');
    }
    if methods & 2 != 0 {
        let k = cursor.u8().map_err(|_| CtlError::Protocol)?;
        let n = cursor.u8().map_err(|_| CtlError::Protocol)?;
        for _ in 0..n {
            let index = cursor.u8().map_err(|_| CtlError::Protocol)?;
            let secret: &[u8; KEY_LEN] = cursor.array().map_err(|_| CtlError::Protocol)?;
            let check = cursor
                .take(SHARE_CHECK_LEN)
                .map_err(|_| CtlError::Protocol)?;
            if check != keyring::share_check(id, index, secret) {
                return Err(CtlError::Protocol);
            }
            out.push_str(
                &keyring::format_share(id, k, n, index, secret).map_err(|_| CtlError::Protocol)?,
            );
            out.push('\n');
        }
    }
    cursor.finish().map_err(|_| CtlError::Protocol)?;
    Ok(out)
}

fn write_textfile(path: &Path, text: &str) -> Result<(), CtlError> {
    if !path.is_absolute() || path.extension().is_none_or(|ext| ext != "prom") {
        return Err(usage(
            "the textfile must be an absolute path ending in .prom",
        ));
    }
    files::write_atomic(path, text.as_bytes(), files::TEXTFILE_MODE, false).map_err(|error| {
        CtlError::Usage(format!(
            "could not write the textfile: {}",
            io::Error::from(error.kind())
        ))
    })
}

pub fn run(socket: &Path, command: &Command, stdout: &mut dyn Write) -> Result<(), CtlError> {
    let print = |out: &mut dyn Write, text: &str| {
        out.write_all(text.as_bytes())
            .map_err(|_| usage("could not write to stdout"))
    };
    match command {
        Command::Status(output) => {
            let found = status(socket)?;
            match output {
                Output::Text => print(stdout, &found.text()),
                Output::Json => print(stdout, &found.json()),
                Output::Textfile(path) => write_textfile(path, &found.textfile()),
            }
        }
        Command::Unseal { share } => {
            let (op, secret) = if *share {
                (Op::UnsealShare, read_secret("share: ", SHARE_MAX)?)
            } else {
                (
                    Op::UnsealPassphrase,
                    read_secret("passphrase: ", PASSPHRASE_MAX)?,
                )
            };
            let mut payload = Zeroizing::new(Vec::with_capacity(secret.len() + 2));
            if *share {
                payload.push(u8::try_from(secret.len()).map_err(|_| usage("share too long"))?);
            } else {
                payload.extend_from_slice(
                    &u16::try_from(secret.len())
                        .map_err(|_| usage("passphrase too long"))?
                        .to_be_bytes(),
                );
            }
            payload.extend_from_slice(&secret);
            let body = call(socket, op, &payload)?;
            payload.zeroize();
            let mut cursor = Cursor::new(fields(&body));
            let unsealed = cursor.u8().map_err(|_| CtlError::Protocol)? == 1;
            let have = cursor.u8().map_err(|_| CtlError::Protocol)?;
            let need = cursor.u8().map_err(|_| CtlError::Protocol)?;
            let revision = cursor.u64().map_err(|_| CtlError::Protocol)?;
            let text = if unsealed {
                format!("unsealed (keyring revision {revision})\n")
            } else {
                format!("share accepted: {have} of {need}\n")
            };
            let _ = io::stderr().write_all(text.as_bytes());
            Ok(())
        }
        Command::Seal => call(socket, Op::Seal, &[]).map(|_| ()),
        Command::KekRotate => {
            let body = call(socket, Op::KekRotate, &[])?;
            let mut cursor = Cursor::new(fields(&body));
            let generation = cursor.u32().map_err(|_| CtlError::Protocol)?;
            let revision = cursor.u64().map_err(|_| CtlError::Protocol)?;
            print(
                stdout,
                &format!("kek {generation} active, keyring revision {revision}\n"),
            )
        }
        Command::KekRetire(generation) => {
            call(socket, Op::KekRetire, &generation.to_be_bytes()).map(|_| ())
        }
        Command::KekDestroy(generation) => {
            call(socket, Op::KekDestroy, &generation.to_be_bytes()).map(|_| ())
        }
        Command::PurposeRotate(key) => {
            let body = call(socket, Op::PurposeRotate, &[key.id()])?;
            let mut cursor = Cursor::new(fields(&body));
            let version = cursor.u32().map_err(|_| CtlError::Protocol)?;
            print(stdout, &format!("{} v{version} active\n", key.name()))
        }
        Command::PurposeRetire(key, version) => {
            let mut payload = vec![key.id()];
            payload.extend_from_slice(&version.to_be_bytes());
            call(socket, Op::PurposeRetire, &payload).map(|_| ())
        }
        Command::RekeyRoot(methods) => {
            let id = status(socket)?.keyring_id;
            let mut payload = vec![methods.byte()];
            if let Some((k, n)) = methods.shares {
                payload.extend_from_slice(&[k, n]);
            }
            let body = call(socket, Op::RekeyRoot, &payload)?;
            let fields = fields(&body);
            let text = render_material(fields.get(8..).ok_or(CtlError::Protocol)?, &id)?;
            print(stdout, &text)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_owned()).collect()
    }

    #[test]
    fn command_line() {
        assert_eq!(
            parse(&args(&["status"])).unwrap(),
            Command::Status(Output::Text)
        );
        assert_eq!(
            parse(&args(&["status", "--json"])).unwrap(),
            Command::Status(Output::Json)
        );
        assert_eq!(
            parse(&args(&["unseal", "--share"])).unwrap(),
            Command::Unseal { share: true }
        );
        assert_eq!(
            parse(&args(&["kek", "retire", "3"])).unwrap(),
            Command::KekRetire(3)
        );
        assert!(parse(&args(&["kek", "retire", "0"])).is_err());
        assert!(parse(&args(&["kek", "retire", "x"])).is_err());
        assert_eq!(
            parse(&args(&["purpose", "rotate", "core.search"])).unwrap(),
            Command::PurposeRotate(PurposeKeyId::CoreSearch)
        );
        assert!(parse(&args(&["purpose", "rotate", "ip"])).is_err());
        assert_eq!(
            parse(&args(&["purpose", "retire", "core.search", "1"])).unwrap(),
            Command::PurposeRetire(PurposeKeyId::CoreSearch, 1)
        );
        assert_eq!(
            parse(&args(&["rekey-root", "--passphrase", "--shares", "2/3"])).unwrap(),
            Command::RekeyRoot(RekeyMethods {
                passphrase: true,
                shares: Some((2, 3))
            })
        );
        assert!(parse(&args(&["rekey-root"])).is_err());
        assert!(parse(&args(&["rekey-root", "--shares", "4/3"])).is_err());
        assert!(parse(&args(&["rekey-root", "--passphrase", "--passphrase"])).is_err());
        assert!(parse(&args(&["unknown"])).is_err());
        assert_eq!(parse_shares("2/3"), Some((2, 3)));
        assert_eq!(parse_shares("0/3"), None);
        assert_eq!(parse_shares("3/8"), None);
    }

    #[test]
    fn unreachable_errors_say_why() {
        let missing = CtlError::Unreachable(io::ErrorKind::NotFound);
        assert_eq!(missing.exit_code(), EXIT_UNREACHABLE);
        assert!(missing.message().ends_with("no socket at that path"));
        assert!(
            CtlError::Unreachable(io::ErrorKind::PermissionDenied)
                .message()
                .contains("may not use")
        );
        assert!(
            CtlError::Unreachable(io::ErrorKind::OutOfMemory)
                .message()
                .ends_with("the connection failed")
        );
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("admin.sock");
        match call(&socket, Op::Status, &[]) {
            Err(CtlError::Unreachable(io::ErrorKind::NotFound)) => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn textfiles_need_an_absolute_prom_path() {
        let dir = tempfile::tempdir().unwrap();
        for bad in [
            "relative.prom",
            "/tmp/doxland_keyd.txt",
            "/tmp/doxland_keyd",
        ] {
            assert!(
                matches!(
                    write_textfile(Path::new(bad), "x 1\n"),
                    Err(CtlError::Usage(_))
                ),
                "{bad}"
            );
        }
        let path = dir.path().join("doxland_keyd.prom");
        write_textfile(&path, "doxland_keyd_up 1\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "doxland_keyd_up 1\n"
        );
        let missing = dir.path().join("absent").join("doxland_keyd.prom");
        match write_textfile(&missing, "x 1\n") {
            Err(CtlError::Usage(text)) => assert!(text.contains("could not write")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn answer_fields_never_slice_past_a_short_body() {
        assert!(fields(&[]).is_empty());
        assert!(fields(&[1; proto::HEADER_LEN - 1]).is_empty());
        assert!(fields(&[1; proto::HEADER_LEN]).is_empty());
        assert_eq!(fields(&[7; proto::HEADER_LEN + 2]), &[7, 7]);
        assert!(status::Status::parse(fields(&[0; 3])).is_err());
    }
}
