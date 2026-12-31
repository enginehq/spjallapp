//! Asks Apple to wake phones. The chat server brings what happened, as Matrix has it for push
//! gateways, and this passes it on: a call to the address that makes the phone ring, everything else
//! to the one for notices. What Apple is given to pass on is sealed, see `spjallapp-push`.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use futures_util::future::join_all;
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioTimer};
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::pki_types::pem::PemObject;
use serde::Deserialize;
use serde_json::{Value, json};
use spjallapp_push::{CALLS, Key, News, Phone, QUIET_UNTIL, RING, Ring, SEALED, TAG};

/// More than any chat server says of one message.
const MOST: usize = 256 * 1024;
/// Apple takes 4096 bytes for a notice, and this is not all of it yet.
const ROOM: usize = 3000;
const PATIENCE: Duration = Duration::from_secs(10);
/// Apple wants a new permission after 20 minutes at the earliest, and after an hour at the latest.
const RENEWS: Duration = Duration::from_secs(40 * 60);
/// How long Apple keeps a notice for a phone that is off.
const KEPT: u64 = 24 * 60 * 60;

/// The app's address and the key for it. The key is made on Apple's developer site, under Keys, for
/// the Apple Push Notifications service.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Apple {
    /// The `.p8` file.
    pub key: PathBuf,
    /// Its name with Apple: ten letters.
    pub key_id: String,
    pub team: String,
    pub app: String,
    /// Where Apple listens, for tests.
    #[serde(default)]
    pub server: Option<String>,
}

pub struct Push {
    settings: Apple,
    key: EcdsaKeyPair,
    permission: Mutex<Option<(Instant, String)>>,
    client: Client<HttpsConnector<HttpConnector>, Body>,
}

/// What the chat server says.
#[derive(Deserialize)]
struct Told {
    notification: Notification,
}

#[derive(Deserialize)]
struct Notification {
    event_id: Option<String>,
    room_id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    sender: Option<String>,
    sender_display_name: Option<String>,
    room_name: Option<String>,
    content: Option<Value>,
    #[serde(default)]
    counts: Counts,
    devices: Vec<Device>,
}

#[derive(Default, Deserialize)]
struct Counts {
    unread: Option<u32>,
}

#[derive(Deserialize)]
struct Device {
    app_id: String,
    pushkey: String,
    #[serde(default)]
    data: Value,
    /// What the rule says that this was let through by.
    #[serde(default)]
    tweaks: Value,
}

/// One thing to ask of Apple.
#[derive(Debug, PartialEq)]
struct Ask {
    topic: String,
    kind: &'static str,
    priority: u16,
    /// In seconds since 1970. After that it is of no use.
    until: u64,
    /// A newer one takes the place of the last.
    replaces: Option<String>,
    body: Value,
}

/// What became of it.
#[derive(Debug, PartialEq)]
enum Done {
    Taken,
    /// There is no such phone any more, or never was.
    Gone,
    /// Later it may work.
    Failed,
}

impl Push {
    pub fn new(settings: Apple) -> Result<Self> {
        let key = read_key(&settings.key)
            .with_context(|| format!("the key for Apple in {:?}", settings.key))?;
        let mut tcp = HttpConnector::new();
        tcp.set_connect_timeout(Some(PATIENCE));
        tcp.enforce_http(false);
        let provider = rustls::crypto::aws_lc_rs::default_provider();
        let connector = HttpsConnectorBuilder::new()
            .with_provider_and_webpki_roots(provider)?
            .https_or_http()
            .enable_http2()
            .wrap_connector(tcp);
        // Apple wants one connection that stays, and nothing older than HTTP/2.
        let client = Client::builder(TokioExecutor::new())
            .timer(TokioTimer::new())
            .pool_timer(TokioTimer::new())
            .http2_only(true)
            .http2_keep_alive_interval(Duration::from_secs(60))
            .http2_keep_alive_timeout(PATIENCE)
            .build(connector);
        Ok(Self { settings, key, permission: Mutex::default(), client })
    }

    pub async fn answer(&self, request: Request<Body>) -> Response {
        match *request.method() {
            // An app asks before it tells the chat server to come here.
            Method::GET => return said(json!({ "gateway": "matrix" })),
            Method::POST => {}
            _ => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
        }
        let told = to_bytes(request.into_body(), MOST).await.ok();
        let told = told.and_then(|told| serde_json::from_slice::<Told>(&told).ok());
        let Some(Told { notification }) = told else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let sent = notification.devices.iter().map(async |device| {
            let done = match self.ask(&notification, device) {
                Ok(Some((phone, ask))) => self.send(&device.pushkey, &phone, ask).await,
                Ok(None) => Done::Taken,
                Err(()) => Done::Gone,
            };
            (&device.pushkey, done)
        });
        let sent = join_all(sent).await;
        // The chat server tries again then, and nobody hears of anything twice: Apple puts the same
        // in the place of the same.
        if sent.iter().any(|(_, done)| *done == Done::Failed) {
            return StatusCode::BAD_GATEWAY.into_response();
        }
        let gone = sent.iter().filter(|(_, done)| *done == Done::Gone).map(|(phone, _)| phone);
        said(json!({ "rejected": gone.collect::<Vec<_>>() }))
    }

    /// What Apple is to tell this phone, if anything. An error when it is none of ours.
    fn ask(&self, news: &Notification, device: &Device) -> Result<Option<(Phone, Ask)>, ()> {
        let phone: Phone = serde_json::from_value(device.data.clone()).map_err(drop)?;
        let key = Key::read(&phone.key).ok_or(())?;
        let known = device.pushkey.len() <= 200
            && device.pushkey.len() >= 32
            && device.pushkey.bytes().all(|byte| byte.is_ascii_hexdigit());
        let app = &self.settings.app;
        let calls = match device.app_id.strip_prefix(app.as_str()) {
            Some("") => false,
            Some(CALLS) => true,
            _ => return Err(()),
        };
        if !known {
            return Err(());
        }
        let now = now();
        let topic = device.app_id.clone();
        let Some(room) = &news.room_id else {
            // Something was read elsewhere, so only the number on the app is another one.
            let badge = news.counts.unread.filter(|_| !calls);
            return Ok(badge.map(|unread| {
                let body = json!({ "aps": { "badge": unread } });
                let until = now + KEPT;
                (phone, Ask { topic, kind: "alert", priority: 5, until, replaces: None, body })
            }));
        };
        // Its owner does not want to be disturbed by this chat for a while.
        if device.tweaks[QUIET_UNTIL].as_u64().is_some_and(|until| until > now_ms()) {
            return Ok(None);
        }
        let kind = news.kind.clone().unwrap_or_default();
        let ring = (kind == RING).then(|| {
            let content = news.content.clone().unwrap_or_default();
            serde_json::from_value::<Ring>(content).ok().filter(|ring| ring.until / 1000 > now)
        });
        let until = match &ring {
            Some(Some(ring)) if ring.rings == calls => ring.until / 1000,
            // For the phone's other address, or over by now.
            Some(_) => return Ok(None),
            None if calls => return Ok(None),
            None => now + KEPT,
        };
        let mut sealed = News {
            room: room.clone(),
            event: news.event_id.clone(),
            sender: news.sender.clone(),
            name: news.sender_display_name.clone(),
            chat: news.room_name.clone(),
            content: news.content.clone(),
            kind,
        };
        let fits = |news: &News| serde_json::to_vec(news).is_ok_and(|all| all.len() * 4 / 3 < ROOM);
        if !fits(&sealed) {
            // The phone can ask our server for it.
            sealed.content = None;
        }
        if !fits(&sealed) {
            (sealed.name, sealed.chat) = (None, None);
        }
        let tag = key.tag(room);
        let text = match &*sealed.kind {
            RING => "A call has started",
            "m.room.member" => "Somebody wants to chat with you",
            _ => "New message",
        };
        let sealed = key.seal(&sealed).ok_or(())?;
        let ask = if calls {
            let body = json!({ "aps": {}, SEALED: sealed });
            Ask { topic, kind: "voip", priority: 10, until, replaces: None, body }
        } else {
            let mut aps = json!({
                "alert": { "title": "Spjallapp", "body": text },
                "sound": "default",
                "thread-id": tag,
                "mutable-content": 1,
            });
            if let Some(unread) = news.counts.unread {
                aps["badge"] = unread.into();
            }
            let body = json!({ "aps": aps, SEALED: sealed, TAG: tag });
            Ask { topic, kind: "alert", priority: 10, until, replaces: Some(tag), body }
        };
        Ok(Some((phone, ask)))
    }

    async fn send(&self, address: &str, phone: &Phone, ask: Ask) -> Done {
        let server = match &self.settings.server {
            Some(server) => server,
            None if phone.trying => "https://api.sandbox.push.apple.com",
            None => "https://api.push.apple.com",
        };
        let mut request = Request::post(format!("{server}/3/device/{address}"))
            .header("authorization", format!("bearer {}", self.permission()))
            .header("apns-topic", ask.topic)
            .header("apns-push-type", ask.kind)
            .header("apns-priority", ask.priority)
            .header("apns-expiration", ask.until);
        if let Some(name) = ask.replaces {
            request = request.header("apns-collapse-id", name);
        }
        let request = match request.body(Body::from(ask.body.to_string())) {
            Ok(request) => request,
            Err(error) => {
                log::error!("asking Apple: {error}");
                return Done::Failed;
            }
        };
        let asked = async {
            let answer = self.client.request(request).await?;
            let status = answer.status();
            let why = to_bytes(Body::new(answer.into_body()), 4096).await?;
            let why = serde_json::from_slice::<Value>(&why).unwrap_or_default();
            Ok::<_, axum::BoxError>((status, why["reason"].as_str().unwrap_or("").to_owned()))
        };
        // Neither the phone's address nor what was said to it goes into the log.
        let (status, why) = match tokio::time::timeout(PATIENCE, asked).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(error)) => {
                log::warn!("Apple does not answer: {error}");
                return Done::Failed;
            }
            Err(_) => {
                log::warn!("Apple does not answer");
                return Done::Failed;
            }
        };
        match (status.as_u16(), &*why) {
            (200, _) => Done::Taken,
            (410, _) | (400, "BadDeviceToken" | "DeviceTokenNotForTopic") => Done::Gone,
            (403, "ExpiredProviderToken") => {
                *self.permission.lock().unwrap() = None;
                Done::Failed
            }
            // Trying again would change nothing.
            (400 | 413, _) => {
                log::error!("Apple does not take a notice: {status} {why}");
                Done::Taken
            }
            _ => {
                log::error!("Apple refuses: {status} {why}");
                Done::Failed
            }
        }
    }

    /// Says to Apple who we are, as a JSON Web Token.
    fn permission(&self) -> String {
        let mut permission = self.permission.lock().unwrap();
        if let Some((_, known)) = permission.as_ref().filter(|(at, _)| at.elapsed() < RENEWS) {
            return known.clone();
        }
        let part = |value: Value| BASE64_URL_SAFE_NO_PAD.encode(value.to_string());
        let head = part(json!({ "alg": "ES256", "kid": self.settings.key_id }));
        let said = part(json!({ "iss": self.settings.team, "iat": now() }));
        let all = format!("{head}.{said}");
        let signed = self.key.sign(&SystemRandom::new(), all.as_bytes());
        // It fails only without randomness, and then Apple says no.
        let signed = signed.map(|signed| BASE64_URL_SAFE_NO_PAD.encode(signed));
        let all = format!("{all}.{}", signed.unwrap_or_default());
        *permission = Some((Instant::now(), all.clone()));
        all
    }
}

fn read_key(file: &Path) -> Result<EcdsaKeyPair> {
    let text = std::fs::read(file)?;
    // The error could show some of it.
    let Ok(key) = PrivatePkcs8KeyDer::from_pem_slice(&text) else { bail!("is no key") };
    let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, key.secret_pkcs8_der());
    key.map_err(|why| anyhow::anyhow!("is a key of another kind: {why}"))
}

fn said(what: Value) -> Response {
    ([("content-type", "application/json")], what.to_string()).into_response()
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis().try_into().unwrap_or(u64::MAX)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// Whether an app may have the chat server bring its news there. Only to us: it would tell anybody
/// else who writes to whom, and could be sent to places that only this server can reach.
pub fn may_go(asked: &[u8], here: Option<&str>) -> bool {
    let Ok(asked) = serde_json::from_slice::<Value>(asked) else { return false };
    // Nowhere any more.
    if asked.get("kind").is_some_and(Value::is_null) {
        return true;
    }
    asked["kind"] == "http" && here.is_some_and(|here| asked["data"]["url"] == here)
}
