//! What comes to the one port that everybody knows: the web, voice and video of people whose network
//! lets nothing else out, and whoever checks that this server is what it says it is.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use axum::body::Body;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto;
use rustls::ServerConfig;
use spjalla_relay::Relay;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_rustls::LazyConfigAcceptor;

use crate::certificate::{CHALLENGE, Kept, is_check};
use crate::proxy::Proxy;

/// The first byte of everything that is encrypted for the web. Voice and video begin with how long
/// the first packet is, which is far below 5,632 bytes.
const TLS: u8 = 22;
const PATIENCE: Duration = Duration::from_secs(10);
/// How long a connection may be there without a question.
const QUIET: Duration = Duration::from_secs(90);

pub struct House {
    relay: Relay,
    proxy: Proxy,
    /// For everybody, and for whoever gives out certificates.
    web: Arc<ServerConfig>,
    check: Arc<ServerConfig>,
}

impl House {
    pub fn new(relay: Relay, proxy: Proxy, certificate: Arc<Kept>) -> Result<Self> {
        let config = |protocols: &[&[u8]]| -> Result<Arc<ServerConfig>> {
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let mut config = ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()?
                .with_no_client_auth()
                .with_cert_resolver(certificate.clone());
            config.alpn_protocols = protocols.iter().map(|name| name.to_vec()).collect();
            Ok(Arc::new(config))
        };
        Ok(Self { relay, proxy, web: config(&[b"h2", b"http/1.1"])?, check: config(&[CHALLENGE])? })
    }
}

pub async fn stand_at(door: TcpListener, house: Arc<House>) {
    // They end with this.
    let mut lines = JoinSet::new();
    loop {
        tokio::select! {
            come = door.accept() => match come {
                Ok((line, from)) => {
                    // What goes wrong there goes wrong for them, and there is always somebody who
                    // tries things.
                    lines.spawn(house.clone().opens(line, from));
                }
                Err(error) => {
                    log::error!("the port for the web: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            Some(_) = lines.join_next() => {}
        }
    }
}

impl House {
    async fn opens(self: Arc<Self>, line: TcpStream, from: SocketAddr) -> io::Result<()> {
        line.set_nodelay(true)?;
        // Otherwise a phone that lost its network would be here for hours.
        let alive = socket2::TcpKeepalive::new()
            .with_time(Duration::from_secs(60))
            .with_interval(Duration::from_secs(15));
        socket2::SockRef::from(&line).set_tcp_keepalive(&alive)?;

        let mut first = [0];
        if tokio::time::timeout(PATIENCE, line.peek(&mut first)).await?? == 0 {
            return Ok(());
        }
        if first[0] != TLS {
            self.relay.serve_tcp(line, from).await;
            return Ok(());
        }
        let line = tokio::time::timeout(PATIENCE, async {
            let hello = LazyConfigAcceptor::new(Default::default(), line).await?;
            let check = is_check(&hello.client_hello());
            let config = if check { &self.check } else { &self.web };
            Ok::<_, io::Error>((check, hello.into_stream(config.clone()).await?))
        });
        let (check, mut line) = line.await??;
        if check {
            // They have seen what they came for.
            return line.shutdown().await;
        }
        let service = service_fn(|request: hyper::Request<hyper::body::Incoming>| {
            let house = self.clone();
            async move {
                Ok::<_, std::convert::Infallible>(
                    house.proxy.answer(from, request.map(Body::new)).await,
                )
            }
        });
        let mut server = auto::Builder::new(TokioExecutor::new());
        server.http1().timer(TokioTimer::new()).header_read_timeout(QUIET);
        server
            .http2()
            .timer(TokioTimer::new())
            .keep_alive_interval(QUIET)
            .keep_alive_timeout(PATIENCE)
            // One upload of a large file does not wait for the others.
            .adaptive_window(true)
            .max_concurrent_streams(100);
        server
            .serve_connection_with_upgrades(TokioIo::new(line), service)
            .await
            .map_err(io::Error::other)
    }
}

/// Tells whoever asks on this machine whether others can get in.
pub async fn say_how_it_is(listener: TcpListener, certificate: Arc<Kept>) {
    loop {
        let Ok((mut line, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let how = if certificate.is_good() { "200 OK" } else { "503 Service Unavailable" };
        let answer = format!("HTTP/1.1 {how}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            let _ = line.read(&mut [0; 1024]).await;
            let _ = line.write_all(answer.as_bytes()).await;
            line.shutdown().await
        })
        .await;
    }
}
