//! The call server. Everybody in a call sends their voice, camera and screen here once, and it
//! passes them on to the others. All of it is encrypted from one person to the other, and this
//! server has no key: it knows who is in a call, and how much they send.
//!
//! What is said to it and by it is in `crates/wire`. The chat server makes rooms and puts people out
//! in the words of LiveKit's server, as that is what it knows.

mod forward;
mod limits;
mod net;
mod peer;
mod room;
mod sdp;
#[cfg(test)]
mod tests;
mod token;
mod web;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use base64::prelude::{BASE64_STANDARD, Engine};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use net::Net;
pub use net::Reached;
use room::{Ask, Order, RoomHandle};
use token::{Claims, Key};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Where it listens for the web part, which is not encrypted: `127.0.0.1:7880`. Something else
    /// has to stand before it.
    pub listen: SocketAddr,
    /// Where it listens for voice and video, one address of each kind: `0.0.0.0:7882`.
    pub media: Vec<SocketAddr>,
    /// Under which addresses everybody reaches this machine.
    pub addresses: Vec<Reached>,
    /// The port for voice and video over TCP, for networks that let nothing else out.
    #[serde(default)]
    pub media_tcp: Option<u16>,
    /// Whether somebody else listens on that port, and hands the connections to
    /// [`Relay::serve_tcp`].
    #[serde(default)]
    pub media_tcp_elsewhere: bool,
    pub api_key: String,
    pub api_secret: String,
    /// Who is told when somebody comes or goes:
    /// `http://chat:8008/_tuwunel/livekit/webhook`.
    #[serde(default)]
    pub tell: Option<String>,
    /// Whether whoever may join a room can also be the first one there. Otherwise somebody who may
    /// make rooms has to do it before.
    #[serde(default)]
    pub auto_create: bool,
    /// How long a room stays when nobody came yet, and when everybody left, in seconds.
    #[serde(default = "before_first")]
    pub before_first: u64,
    #[serde(default = "after_last")]
    pub after_last: u64,
}

fn before_first() -> u64 {
    300
}

fn after_last() -> u64 {
    120
}

/// The permission for `who` to join a room and to do everything there, for programs that have the
/// secret of the server.
pub fn permission(api_key: &str, api_secret: &str, room: &str, who: &str) -> Result<String> {
    let video = token::Grant { room: room.into(), room_join: true, ..Default::default() };
    let claims = Claims { sub: who.into(), name: who.into(), video, ..Claims::default() };
    Ok(Key::new(api_key, api_secret)?.sign(&claims, 6 * 60 * 60))
}

/// The permission to make rooms.
pub fn permission_to_make_rooms(api_key: &str, api_secret: &str) -> Result<String> {
    let video = token::Grant { room_create: true, ..Default::default() };
    Ok(Key::new(api_key, api_secret)?.sign(&Claims { video, ..Claims::default() }, 60))
}

/// What every room and every request needs.
pub(crate) struct Shared {
    net: Arc<Net>,
    key: Key,
    rooms: Mutex<HashMap<String, RoomHandle>>,
    /// Who was put out of which room, and since when a permission counts again.
    put_out: Mutex<HashMap<(String, String), u64>>,
    auto_create: bool,
    before_first: Duration,
    after_last: Duration,
    events: Option<mpsc::Sender<String>>,
}

/// What waits for the chat server to hear of it.
const EVENTS: usize = 4096;

impl Shared {
    fn room(&self, name: &str) -> Option<RoomHandle> {
        self.rooms.lock().unwrap().get(name).cloned()
    }

    /// Whether they were put out of a room after they got the permission for it. Times are in whole
    /// seconds: one of the same second does not count any more.
    fn is_put_out(&self, claims: &Claims) -> bool {
        let who = (claims.video.room.clone(), claims.sub.clone());
        let since = self.put_out.lock().unwrap().get(&who).copied();
        since.is_some_and(|since| claims.since().is_none_or(|given| given <= since))
    }

    /// Permissions for them count again when they were given after `since`.
    fn put_out(&self, room: &str, who: &str, since: u64) {
        let now = token::now();
        let mut put_out = self.put_out.lock().unwrap();
        // No permission is good for longer than that.
        put_out.retain(|_, since| now.saturating_sub(*since) < 2 * 60 * 60);
        let there = put_out.entry((room.into(), who.into())).or_insert(since);
        *there = since.max(*there);
    }

    /// Takes a room away that is over. Not when somebody just asked it for something.
    fn end(
        &self,
        name: &str,
        sid: &str,
        asked: &mut mpsc::Receiver<Ask>,
        ordered: &mut mpsc::UnboundedReceiver<Order>,
    ) -> bool {
        let mut rooms = self.rooms.lock().unwrap();
        if !asked.is_empty() || !ordered.is_empty() {
            return false;
        }
        if rooms.get(name).is_some_and(|room| room.sid == sid) {
            rooms.remove(name);
        }
        asked.close();
        ordered.close();
        true
    }

    fn happened(&self, room: &str, who: &str, what: &str) {
        let Some(events) = &self.events else { return };
        let event = json!({
            "event": what,
            "room": { "name": room },
            "participant": { "identity": who },
            "createdAt": token::now().to_string(),
        });
        if events.try_send(event.to_string()).is_err() {
            log::error!("the chat server is too far behind to be told who is in a call");
        }
    }
}

/// Everything that serves web requests and the network. Runs until it is dropped.
pub struct Relay {
    pub address: SocketAddr,
    shared: Arc<Shared>,
    _tasks: tokio::task::JoinSet<()>,
}

impl Relay {
    pub async fn start(settings: Settings) -> Result<Self> {
        let key = Key::new(&settings.api_key, &settings.api_secret)?;
        let net = Arc::new(Net::new(&settings.media, &settings.addresses, settings.media_tcp)?);
        let mut tasks = tokio::task::JoinSet::new();
        let events = settings.tell.clone().map(|url| {
            let (events, happened) = mpsc::channel(EVENTS);
            tasks.spawn(tell(url, key.clone(), happened));
            events
        });
        let shared = Arc::new(Shared {
            net: net.clone(),
            key,
            rooms: Mutex::default(),
            put_out: Mutex::default(),
            auto_create: settings.auto_create,
            before_first: Duration::from_secs(settings.before_first),
            after_last: Duration::from_secs(settings.after_last),
            events,
        });
        tasks.spawn({
            let net = net.clone();
            async move {
                if let Err(error) = net.run().await {
                    log::error!("voice and video stopped: {error}");
                }
            }
        });
        if let Some(port) = settings.media_tcp.filter(|_| !settings.media_tcp_elsewhere) {
            for at in &settings.media {
                let at = SocketAddr::new(at.ip(), port);
                let listener = tokio::net::TcpListener::bind(at)
                    .await
                    .with_context(|| format!("listening on {at}"))?;
                let net = net.clone();
                tasks.spawn(async move {
                    loop {
                        match listener.accept().await {
                            Ok((stream, address)) => {
                                let _ = stream.set_nodelay(true);
                                let net = net.clone();
                                tokio::spawn(async move { net.serve_tcp(stream, address).await });
                            }
                            Err(error) => {
                                log::error!("the TCP port for calls: {error}");
                                tokio::time::sleep(Duration::from_millis(100)).await;
                            }
                        }
                    }
                });
            }
        }
        let listener = tokio::net::TcpListener::bind(settings.listen)
            .await
            .with_context(|| format!("listening on {}", settings.listen))?;
        let address = listener.local_addr()?;
        let router = web::router(shared.clone());
        tasks.spawn(async move {
            let listener = axum::serve::ListenerExt::tap_io(listener, |stream| {
                let _ = stream.set_nodelay(true);
            });
            if let Err(error) = axum::serve(listener, router).await {
                log::error!("the web part stopped: {error}");
            }
        });
        Ok(Self { address, shared, _tasks: tasks })
    }

    /// The web part, for whoever has it beside other things.
    pub fn router(&self) -> axum::Router {
        web::router(self.shared.clone())
    }

    /// Voice and video of somebody who connected with TCP. Whoever sends something else is let go.
    pub async fn serve_tcp(&self, stream: tokio::net::TcpStream, address: SocketAddr) {
        self.shared.net.serve_tcp(stream, address).await;
    }
}

/// Tells the chat server who comes and goes, one after the other and in order.
async fn tell(url: String, key: Key, mut happened: mpsc::Receiver<String>) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build();
    let client = match client {
        Ok(client) => client,
        Err(error) => return log::error!("nobody will be told of who is in a call: {error}"),
    };
    while let Some(body) = happened.recv().await {
        let sha256 = BASE64_STANDARD.encode(Sha256::digest(&body));
        for wait in [0, 1, 4] {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            let token = key.sign(&Claims { sha256: sha256.clone(), ..Claims::default() }, 300);
            let sent = client
                .post(&url)
                .header("Authorization", token)
                .header("Content-Type", "application/webhook+json")
                .body(body.clone())
                .send()
                .await;
            match sent {
                Ok(answer) if answer.status().is_success() => break,
                Ok(answer) => log::warn!("the chat server answered {}", answer.status()),
                Err(error) => log::warn!("the chat server: {}", error.without_url()),
            }
        }
    }
}
