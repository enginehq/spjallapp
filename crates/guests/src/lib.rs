//! Call links: `https://<server>/call/<id>#<secret>`. Somebody with an account makes one, sends it
//! to anybody, and whoever opens it is in the call, in a browser and without an account.
//!
//! This service stands beside the chat server and the call server, and does four things: it
//! remembers which links there are, lets people into the call of a link and of nothing else, ends
//! links, and hands out the page. It never sees the secret, which browsers keep to themselves, so
//! it can let people in but not listen. What it writes to its log has no ids, names or tokens.

mod book;
mod calls;
mod pace;
mod page;
mod service;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::sync::watch;

pub use calls::room_of;

/// Where everything is. The file for it is made from `server/host/templates/guests.toml`.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Where it listens.
    pub listen: SocketAddr,
    /// The folder with the page: `web/dist` after `npm run build`. Only tests go without one.
    pub page: Option<PathBuf>,
    /// The file it remembers the links in.
    pub state: PathBuf,
    /// The call server, as people reach it: `wss://chat.example.com/calls`.
    pub calls: String,
    /// The call server, as this service reaches it: `http://calls:7880`.
    pub calls_inside: String,
    /// The chat server, as this service reaches it. It says who somebody is.
    pub chat_inside: String,
    /// The end of the names of everybody who may make links: `chat.example.com`.
    pub server_name: String,
    pub api_key: String,
    pub api_secret: String,
    /// Whether everybody comes through a web server of ours that says from where: then the last
    /// address in `X-Forwarded-For` counts. Without one anybody could write anything there.
    #[serde(default)]
    pub behind_proxy: bool,
    #[serde(default)]
    pub limits: Limits,
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// How many people fit in one call.
    pub people: u32,
    /// How many links one person can have at a time.
    pub links_each: usize,
    /// How many there can be of everybody together.
    pub links: usize,
    /// How long a link may last, in seconds.
    pub shortest: u64,
    pub longest: u64,
    /// How often one address may ask to join, or whether a link is still good, each minute.
    pub joins: u32,
    /// How often one address may make or end a link each minute.
    pub changes: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            people: 16,
            links_each: 20,
            links: 10_000,
            shortest: 60,
            longest: 30 * 24 * 60 * 60,
            joins: 40,
            changes: 12,
        }
    }
}

impl Settings {
    pub fn read(file: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(file).with_context(|| format!("reading {file:?}"))?;
        // Not the error itself: it shows the line that is wrong, which may be the secret.
        toml::from_str(&text).map_err(|error: toml::de::Error| {
            anyhow::anyhow!("{file:?} is not right: {}", error.message())
        })
    }
}

/// Runs until it is dropped, on a thread of its own.
pub struct Guests {
    pub address: SocketAddr,
    stop: Option<watch::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Guests {
    pub fn start(settings: Settings) -> Result<Self> {
        let listener = std::net::TcpListener::bind(settings.listen)
            .with_context(|| format!("listening on {}", settings.listen))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let service = service::Service::new(settings)?;
        let (stop, stopped) = watch::channel(());
        let thread = std::thread::Builder::new().name("call links".into()).spawn(move || {
            let run = || -> Result<()> {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
                let done = runtime.block_on(async {
                    service.run(TcpListener::from_std(listener)?, stopped).await
                });
                // Whatever is still being asked elsewhere is not waited for.
                runtime.shutdown_timeout(Duration::from_millis(100));
                done
            };
            if let Err(error) = run() {
                eprintln!("call links stopped: {error:#}");
            }
        })?;
        Ok(Self { address, stop: Some(stop), thread: Some(thread) })
    }

    /// Waits until the system asks it to stop. In a container nothing else would end it.
    pub fn wait(self) -> Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        runtime.block_on(async {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{SignalKind, signal};
                let mut end = signal(SignalKind::terminate())?;
                tokio::select! {
                    _ = end.recv() => {}
                    done = tokio::signal::ctrl_c() => done?,
                    () = self.died() => anyhow::bail!("it stopped by itself"),
                }
            }
            #[cfg(not(unix))]
            tokio::signal::ctrl_c().await?;
            Ok(())
        })
    }

    #[cfg(unix)]
    async fn died(&self) {
        while self.thread.as_ref().is_some_and(|thread| !thread.is_finished()) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

impl Drop for Guests {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
