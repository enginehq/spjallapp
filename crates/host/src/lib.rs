//! Everything that a Spjallapp server needs besides the chat server, in one program and behind one
//! port: the way in from the web with its certificate, the call server, and calls by link.
//!
//! What comes to port 443 goes here:
//! - `/_matrix/…` and `/.well-known/matrix/…` to the chat server, which is another program
//! - `/_matrix/push/v1/notify` is where that brings what phones are to be woken for
//! - `/calls/…` to the call server, and voice and video as well
//! - `/call/…` to calls by link, and the page for them
//! - nothing else anywhere
//!
//! What it writes to its log has no addresses of calls, no names and no permissions in it.

mod certificate;
mod door;
mod patient;
mod places;
mod proxy;
mod push;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use serde::Deserialize;
use spjallapp_guests::{Guests, Limits};
use spjallapp_relay::{Reached, Relay};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

pub use certificate::Authority;
pub use push::Apple;

/// The file for it is made from `server/host/templates/spjallapp.toml`.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// The name of this server: `chat.example.com`.
    pub domain: String,
    /// The address that everybody reaches it under.
    pub address: IpAddr,
    /// Where it listens, one address of each kind: `0.0.0.0:443`. With TCP for the web, and with UDP
    /// for voice and video.
    pub listen: Vec<SocketAddr>,
    /// The port that everybody reaches it under, when that is another one than it listens on.
    #[serde(default = "https")]
    pub port: u16,
    /// Where it says whether it is well, for [`healthy`].
    #[serde(default = "well")]
    pub health: SocketAddr,
    /// The chat server, as this program reaches it: `http://chat:8008`.
    pub chat: String,
    /// The folder with the page for calls by link: `web/dist` after `npm run build`.
    pub page: PathBuf,
    /// The folder that it keeps things in.
    pub state: PathBuf,
    /// What the chat server and the call server know of each other.
    pub call_key: String,
    pub call_secret: String,
    #[serde(default)]
    pub links: Limits,
    /// Who gives out certificates.
    #[serde(default)]
    pub certificates: Authority,
    /// How phones are woken. Left out, they hear of nothing while the app is closed.
    #[serde(default)]
    pub apple: Option<Apple>,
}

fn https() -> u16 {
    443
}

fn well() -> SocketAddr {
    (Ipv4Addr::LOCALHOST, 8080).into()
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

/// Runs until it is dropped.
pub struct Host {
    /// Where it listens, in the order of the settings.
    pub listens: Vec<SocketAddr>,
    _guests: Guests,
    _tasks: JoinSet<()>,
}

impl Host {
    pub async fn start(settings: Settings) -> Result<Self> {
        let domain = settings.domain.clone();
        let with_port = match settings.port {
            443 => domain.clone(),
            port => format!("{domain}:{port}"),
        };
        std::fs::create_dir_all(&settings.state)
            .with_context(|| format!("making {:?}", settings.state))?;
        let inside = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));

        let mut doors = Vec::new();
        for at in &settings.listen {
            doors.push(TcpListener::bind(at).await.with_context(|| format!("listening on {at}"))?);
        }
        let listens =
            doors.iter().map(TcpListener::local_addr).collect::<std::io::Result<Vec<_>>>()?;
        let chat = settings.chat.trim_end_matches('/').to_owned();
        let relay = Relay::start(spjallapp_relay::Settings {
            listen: inside,
            media: listens.clone(),
            addresses: vec![Reached::Port((settings.address, settings.port).into())],
            media_tcp: Some(settings.port),
            media_tcp_elsewhere: true,
            api_key: settings.call_key.clone(),
            api_secret: settings.call_secret.clone(),
            tell: Some(format!("{chat}/_tuwunel/livekit/webhook")),
            auto_create: false,
            before_first: 300,
            // Time to come back when everybody's connection is gone.
            after_last: 120,
        })
        .await?;
        let guests = Guests::start(spjallapp_guests::Settings {
            listen: inside,
            page: Some(settings.page.clone()),
            state: settings.state.join("links.toml"),
            calls: format!("wss://{with_port}/calls"),
            calls_inside: format!("http://{}", relay.address),
            chat_inside: chat.clone(),
            server_name: domain.clone(),
            api_key: settings.call_key.clone(),
            api_secret: settings.call_secret.clone(),
            behind_proxy: true,
            limits: settings.links.clone(),
        })?;

        let mut tasks = JoinSet::new();
        let certificate = Arc::new(certificate::Kept::open(&settings.state, &domain)?);
        tasks.spawn(certificate::keep(certificate.clone(), settings.certificates.clone()));
        let health = TcpListener::bind(settings.health)
            .await
            .with_context(|| format!("listening on {}", settings.health))?;
        tasks.spawn(door::say_how_it_is(health, certificate.clone()));
        let ways = proxy::Ways {
            host: with_port,
            chat: chat.parse().with_context(|| format!("{chat:?} is no address"))?,
            links: format!("http://{}", guests.address).parse()?,
            calls: relay.router(),
            push: settings.apple.clone().map(push::Push::new).transpose()?,
        };
        let house = Arc::new(door::House::new(relay, proxy::Proxy::new(ways)?, certificate)?);
        for door in doors {
            tasks.spawn(door::stand_at(door, house.clone()));
        }
        Ok(Self { listens, _guests: guests, _tasks: tasks })
    }
}

/// Whether the one that runs with these settings can be reached with a good certificate.
pub fn healthy(settings: &Settings) -> Result<()> {
    use std::io::{Read, Write};
    let wait = std::time::Duration::from_secs(3);
    let mut line =
        std::net::TcpStream::connect_timeout(&settings.health, wait).context("nobody answers")?;
    line.set_read_timeout(Some(wait))?;
    line.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut answer = String::new();
    line.read_to_string(&mut answer)?;
    anyhow::ensure!(answer.starts_with("HTTP/1.1 200"), "there is no certificate");
    Ok(())
}
