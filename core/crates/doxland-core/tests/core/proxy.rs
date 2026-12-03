use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub struct Proxy {
    pub addr: SocketAddr,
    up: Arc<AtomicBool>,
    links: Arc<Mutex<Vec<JoinHandle<()>>>>,
    _accept: Arc<JoinHandle<()>>,
}

impl Proxy {
    pub async fn start(target: SocketAddr) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let up = Arc::new(AtomicBool::new(true));
        let links: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
        let accept = {
            let up = Arc::clone(&up);
            let links = Arc::clone(&links);
            tokio::spawn(async move {
                while let Ok((mut inbound, _)) = listener.accept().await {
                    if !up.load(Ordering::Acquire) {
                        drop(inbound);
                        continue;
                    }
                    let link = tokio::spawn(async move {
                        if let Ok(mut outbound) = TcpStream::connect(target).await {
                            let _ =
                                tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                        }
                    });
                    links.lock().await.push(link);
                }
            })
        };
        Proxy {
            addr,
            up,
            links,
            _accept: Arc::new(accept),
        }
    }

    pub async fn cut(&self) {
        self.up.store(false, Ordering::Release);
        for link in self.links.lock().await.drain(..) {
            link.abort();
        }
    }

    pub fn restore(&self) {
        self.up.store(true, Ordering::Release);
    }
}

pub fn target_of(url: &str) -> (SocketAddr, String, String) {
    let (scheme, rest) = url.split_once("://").unwrap();
    let (credentials, rest) = rest.rsplit_once('@').unwrap();
    let (authority, tail) = rest.split_once('/').map_or((rest, ""), |(a, t)| (a, t));
    let addr: SocketAddr = authority.parse().unwrap();
    (
        addr,
        format!("{scheme}://{credentials}@"),
        format!("/{tail}"),
    )
}

#[derive(Debug, Clone)]
pub struct Gate {
    pub addr: SocketAddr,
    target: SocketAddr,
    accept: Arc<Mutex<Option<JoinHandle<()>>>>,
    links: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl Gate {
    pub async fn start(target: SocketAddr) -> Gate {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let gate = Gate {
            addr,
            target,
            accept: Arc::new(Mutex::new(None)),
            links: Arc::new(Mutex::new(Vec::new())),
        };
        gate.serve(listener).await;
        gate
    }

    async fn serve(&self, listener: TcpListener) {
        let target = self.target;
        let links = Arc::clone(&self.links);
        let accept = tokio::spawn(async move {
            while let Ok((mut inbound, _)) = listener.accept().await {
                let link = tokio::spawn(async move {
                    if let Ok(mut outbound) = TcpStream::connect(target).await {
                        let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                    }
                });
                links.lock().await.push(link);
            }
        });
        *self.accept.lock().await = Some(accept);
    }

    pub async fn close(&self) {
        if let Some(accept) = self.accept.lock().await.take() {
            accept.abort();
            let _ = accept.await;
        }
        for link in self.links.lock().await.drain(..) {
            link.abort();
        }
    }

    pub async fn open(&self) {
        self.serve(TcpListener::bind(self.addr).await.unwrap())
            .await;
    }
}
