use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use doxland_media::limits::Variant;
use doxland_media::response::parse_transcode;
use doxland_media::{Op, Request, Role, Status, Transcoded};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::Semaphore;

use super::MediaConfig;

const JOB_DEADLINE: Duration = Duration::from_secs(22);
const QUEUE_WAIT: Duration = Duration::from_secs(30);
const RESPONSE_SLACK: usize = 65_536;

#[derive(Clone)]
pub struct Media {
    config: Arc<MediaConfig>,
    slots: Arc<Semaphore>,
}

impl std::fmt::Debug for Media {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Media")
            .field("public_photos", &self.config.public_photos)
            .field("worker", &self.config.socket.is_some())
            .finish_non_exhaustive()
    }
}

pub fn failure(status: Status) -> &'static str {
    match status {
        Status::Format => "format",
        Status::TooLarge => "too_large",
        Status::Pixels => "pixels",
        Status::Decode | Status::Trailing => "decode",
        Status::Ok | Status::Output | Status::Memory | Status::Options => "worker",
    }
}

pub const fn retryable(failure: &str) -> bool {
    matches!(failure.as_bytes(), b"worker" | b"timeout")
}

fn response_max() -> usize {
    Variant::ALL
        .iter()
        .map(|variant| variant.byte_cap())
        .sum::<usize>()
        + RESPONSE_SLACK
}

async fn exchange(path: &Path, frame: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut stream = UnixStream::connect(path).await.map_err(|_| "worker")?;
    let len = u32::try_from(frame.len()).map_err(|_| "too_large")?;
    stream
        .write_all(&len.to_be_bytes())
        .await
        .map_err(|_| "worker")?;
    stream.write_all(frame).await.map_err(|_| "worker")?;
    stream.flush().await.map_err(|_| "worker")?;
    let mut prefix = [0u8; 4];
    stream.read_exact(&mut prefix).await.map_err(|_| "worker")?;
    let len = usize::try_from(u32::from_be_bytes(prefix)).map_err(|_| "worker")?;
    if len == 0 || len > response_max() {
        return Err("worker");
    }
    let mut body = Vec::new();
    body.try_reserve_exact(len).map_err(|_| "worker")?;
    body.resize(len, 0);
    stream.read_exact(&mut body).await.map_err(|_| "worker")?;
    let mut extra = [0u8; 1];
    match stream.read(&mut extra).await {
        Ok(0) => Ok(body),
        _ => Err("worker"),
    }
}

impl Media {
    pub fn new(config: &MediaConfig) -> Media {
        Media {
            config: Arc::new(config.clone()),
            slots: Arc::new(Semaphore::new(usize::from(config.workers.max(1)))),
        }
    }

    pub fn config(&self) -> &MediaConfig {
        &self.config
    }

    pub fn available(&self) -> bool {
        self.config
            .socket
            .as_ref()
            .is_some_and(|path| path.exists())
    }

    pub fn accepts_public(&self) -> bool {
        self.config.public_photos && self.available()
    }

    fn socket(&self) -> Result<&PathBuf, &'static str> {
        self.config.socket.as_ref().ok_or("worker")
    }

    pub async fn transcode(
        &self,
        input: &[u8],
        orientation: u8,
    ) -> Result<Transcoded, &'static str> {
        let path = self.socket()?;
        let mut request = Request::new(Op::Transcode, Some(Role::PublicPhoto), input);
        request.orientation = orientation;
        let frame = request.encode().map_err(failure)?;
        let permit = tokio::time::timeout(QUEUE_WAIT, self.slots.acquire())
            .await
            .map_err(|_| "timeout")?
            .map_err(|_| "worker")?;
        let started = Instant::now();
        let outcome = tokio::time::timeout(JOB_DEADLINE, exchange(path, &frame)).await;
        drop(permit);
        metrics::histogram!("doxland_media_worker_seconds", "op" => "transcode")
            .record(started.elapsed().as_secs_f64());
        let response = match outcome {
            Ok(Ok(response)) => response,
            Ok(Err(reason)) => return Err(Self::counted(reason)),
            Err(_) => return Err(Self::counted("timeout")),
        };
        parse_transcode(&response, Role::PublicPhoto)
            .map_err(|status| Self::counted(failure(status)))
    }

    fn counted(reason: &'static str) -> &'static str {
        metrics::counter!("doxland_media_worker_failures_total", "reason" => reason).increment(1);
        reason
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_map_to_upload_failures() {
        assert_eq!(failure(Status::Format), "format");
        assert_eq!(failure(Status::TooLarge), "too_large");
        assert_eq!(failure(Status::Pixels), "pixels");
        assert_eq!(failure(Status::Decode), "decode");
        assert_eq!(failure(Status::Trailing), "decode");
        assert_eq!(failure(Status::Memory), "worker");
        assert!(retryable("worker") && retryable("timeout") && !retryable("decode"));
        assert!(response_max() > 12_000_000);
    }

    #[tokio::test]
    async fn a_missing_worker_is_reported_without_waiting() {
        let media = Media::new(&MediaConfig::default());
        assert!(!media.available());
        assert_eq!(
            media.transcode(&[0xFF, 0xD8, 0xFF], 1).await.unwrap_err(),
            "worker"
        );
        let dir = tempfile::tempdir().unwrap();
        let config = MediaConfig {
            socket: Some(dir.path().join("absent.sock")),
            ..MediaConfig::default()
        };
        assert_eq!(
            Media::new(&config)
                .transcode(&[1, 2, 3], 1)
                .await
                .unwrap_err(),
            "worker"
        );
    }

    #[tokio::test]
    async fn a_worker_answer_is_framed_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("media.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let config = MediaConfig {
            socket: Some(path),
            ..MediaConfig::default()
        };
        let server = tokio::spawn(async move {
            for answer in [vec![0u8; 0], b"DXMR\x01\x03".to_vec()] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut prefix = [0u8; 4];
                stream.read_exact(&mut prefix).await.unwrap();
                let mut frame = vec![0u8; usize::try_from(u32::from_be_bytes(prefix)).unwrap()];
                stream.read_exact(&mut frame).await.unwrap();
                assert!(Request::parse(&frame).is_ok());
                stream
                    .write_all(&u32::try_from(answer.len()).unwrap().to_be_bytes())
                    .await
                    .unwrap();
                stream.write_all(&answer).await.unwrap();
            }
        });
        let media = Media::new(&config);
        assert_eq!(
            media.transcode(&[0xFF, 0xD8, 0xFF], 1).await.unwrap_err(),
            "worker"
        );
        assert_eq!(
            media.transcode(&[0xFF, 0xD8, 0xFF], 1).await.unwrap_err(),
            "pixels"
        );
        server.await.unwrap();
    }
}
