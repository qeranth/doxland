use std::io::Write;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use doxland_media::fixtures::{self, JpegColour, PngOptions};
use doxland_media::{Op, Role, Status, response};
use doxland_media_worker::{read_frame, write_frame};

const WORKER: &str = env!("CARGO_BIN_EXE_doxland-media-worker");

fn one_job(frame: &[u8]) -> (std::process::ExitStatus, Vec<u8>) {
    let mut child = Command::new(WORKER)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    write_frame(&mut stdin, frame).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    (out.status, out.stdout)
}

fn corpus() -> Vec<Vec<u8>> {
    let photo = fixtures::noise(640, 480, "worker photo");
    vec![
        fixtures::jpeg(&photo, 85, true, JpegColour::Rgb, None, 6),
        fixtures::png(&fixtures::shapes(500, 400, true), PngOptions::default()),
        fixtures::webp_lossless(&fixtures::bars(400, 300)),
        fixtures::gif(
            &[fixtures::bars(200, 100), fixtures::gradient(200, 100)],
            &[5, 5],
            None,
        ),
        fixtures::with_secondary_image(&photo, &fixtures::gradient(64, 48)),
        fixtures::over_pixel_limit(),
        fixtures::too_many_frames(),
        fixtures::svg(),
        fixtures::truncated(&fixtures::jpeg(&photo, 85, false, JpegColour::Rgb, None, 1)),
    ]
}

#[test]
fn the_real_worker_answers_the_whole_corpus_under_its_filter() {
    for input in corpus() {
        for (op, role) in [
            (Op::Probe, None),
            (Op::Strip, None),
            (Op::Transcode, Some(Role::PublicPhoto)),
            (Op::Transcode, Some(Role::ProtectedPhoto)),
            (Op::Ascii, None),
        ] {
            let frame = fixtures::request(op, role, &input);
            let (status, stdout) = one_job(&frame);
            assert!(status.success(), "{op:?}: {status:?} {:?}", status.signal());
            let answer = read_frame(&mut stdout.as_slice()).unwrap();
            assert_eq!(answer, doxland_media::run(&frame), "{op:?}");
        }
    }
}

#[test]
fn a_garbled_frame_gets_an_options_refusal_and_a_clean_exit() {
    let (status, stdout) = one_job(b"garbage that is not a frame");
    assert!(status.success());
    let answer = read_frame(&mut stdout.as_slice()).unwrap();
    assert_eq!(response::status(&answer), Ok(Status::Options));
}

#[test]
fn a_frame_announcing_more_than_the_cap_is_dropped_without_an_answer() {
    let mut child = Command::new(WORKER)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(&u32::MAX.to_be_bytes()).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(i32::from(doxland_media_worker::EXIT_IO))
    );
    assert!(out.stdout.is_empty());
}

struct Supervisor(Child);

impl Drop for Supervisor {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

fn connect(path: &std::path::Path) -> UnixStream {
    let started = Instant::now();
    loop {
        if let Ok(stream) = UnixStream::connect(path) {
            return stream;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "socket never appeared"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_qa_supervisor_runs_one_sandboxed_process_per_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("media.sock");
    let _supervisor = Supervisor(
        Command::new(WORKER)
            .args(["--listen", path.to_str().unwrap(), "--workers", "2"])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let input = fixtures::png(&fixtures::bars(320, 200), PngOptions::default());
    let frame = fixtures::request(Op::Transcode, Some(Role::PublicPhoto), &input);
    let mut streams: Vec<UnixStream> = (0..3).map(|_| connect(&path)).collect();
    for stream in &mut streams {
        write_frame(stream, &frame).unwrap();
    }
    for stream in &mut streams {
        let answer = read_frame(stream).unwrap();
        assert_eq!(answer, doxland_media::run(&frame));
    }
    let mut silent = connect(&path);
    silent
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let started = Instant::now();
    assert!(read_frame(&mut silent).is_err());
    assert!(started.elapsed() < Duration::from_secs(25));
}
