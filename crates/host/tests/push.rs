//! Waking phones, with a made-up chat server and a made-up Apple.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::routing::any;
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use rcgen::{CertificateParams, KeyPair, PublicKeyData};
use serde_json::{Value, json};
use spjallapp_host::{Apple, Authority, Host, Settings};
use spjallapp_push::{Key, PATH, QUIET_UNTIL, RING};
use tempfile::TempDir;

const DOMAIN: &str = "chat.example.com";
const PHONE: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
/// Apple does not know these.
const LOST: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
const BUSY: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

#[derive(Clone, Debug)]
struct Asked {
    path: String,
    headers: axum::http::HeaderMap,
    body: Value,
}

type All = Arc<Mutex<Vec<Asked>>>;

async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    address
}

/// Writes down what it is asked.
async fn apple() -> (SocketAddr, All) {
    let all = All::default();
    let seen = all.clone();
    let app = Router::new().fallback(any(async move |request: Request| {
        assert_eq!(request.version(), axum::http::Version::HTTP_2);
        let (parts, body) = request.into_parts();
        let path = parts.uri.path().to_owned();
        let body = serde_json::from_slice(&to_bytes(body, 9999).await.unwrap()).unwrap();
        let answer = match path.rsplit('/').next().unwrap() {
            LOST => (StatusCode::GONE, r#"{"reason":"Unregistered"}"#),
            BUSY => (StatusCode::SERVICE_UNAVAILABLE, r#"{"reason":"Shutdown"}"#),
            _ => (StatusCode::OK, ""),
        };
        seen.lock().unwrap().push(Asked { path, headers: parts.headers, body });
        answer
    }));
    (serve(app).await, all)
}

struct Running {
    host: Host,
    asked: All,
    /// What Apple would check the server's permission with.
    public: Vec<u8>,
    _folder: TempDir,
}

impl Running {
    async fn new(with_key: bool) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (apple, asked) = apple().await;
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let file = folder.path().join("key.p8");
        std::fs::write(&file, key.serialize_pem()).unwrap();
        let chat = Router::new().fallback(any(async |request: Request| request.into_body()));
        let mut settings = settings(folder.path(), serve(chat).await);
        settings.apple = with_key.then(|| Apple {
            key: file,
            key_id: "KEYKEYKEY1".into(),
            team: "TEAMTEAM12".into(),
            app: "app.spjall".into(),
            server: Some(format!("http://{apple}")),
        });
        let host = Host::start(settings).await.unwrap();
        Self { host, asked, public: key.der_bytes().to_vec(), _folder: folder }
    }

    fn client(&self) -> reqwest::Client {
        let client = reqwest::Client::builder().no_proxy().resolve(DOMAIN, self.host.listens[0]);
        let client = client.timeout(Duration::from_secs(5));
        client.tls_danger_accept_invalid_certs(true).build().unwrap()
    }

    async fn post(&self, path: &str, what: Value) -> (u16, Value) {
        let to = format!("https://{DOMAIN}{path}");
        let answer = self.client().post(to).json(&what).send().await.unwrap();
        let status = answer.status().as_u16();
        (status, answer.json().await.unwrap_or_default())
    }

    /// Only what Apple was asked since the last time.
    fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }
}

fn settings(folder: &Path, chat: SocketAddr) -> Settings {
    let port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (page, state) = (folder.join("page"), folder.join("state"));
    std::fs::create_dir_all(&page).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    for name in ["index.html", "page.js", "worker.js", "style.css"] {
        std::fs::write(page.join(name), name).unwrap();
    }
    let key = KeyPair::generate().unwrap();
    let certificate = CertificateParams::new([DOMAIN.into()]).unwrap().self_signed(&key).unwrap();
    let pem = format!("{}{}", certificate.pem(), key.serialize_pem());
    std::fs::write(state.join("certificate.pem"), pem).unwrap();
    Settings {
        domain: DOMAIN.into(),
        address: [127, 0, 0, 1].into(),
        listen: vec![([127, 0, 0, 1], port()).into()],
        port: 443,
        health: ([127, 0, 0, 1], port()).into(),
        chat: format!("http://{chat}"),
        page,
        state,
        call_key: "key".into(),
        call_secret: "a secret that is long enough for this".into(),
        links: Default::default(),
        certificates: Authority { elsewhere: true, ..Default::default() },
        apple: None,
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn device(app: &str, phone: &str, key: &Key) -> Value {
    json!({ "app_id": app, "pushkey": phone, "data": { "key": key.write() } })
}

fn message(devices: Value) -> Value {
    json!({ "notification": {
        "event_id": "$1", "room_id": "!a:x", "type": "m.room.encrypted", "sender": "@anna:x",
        "sender_display_name": "Anna", "prio": "high", "content": { "ciphertext": "AwgAEn" },
        "counts": { "unread": 3 }, "devices": devices,
    } })
}

fn call(rings: bool, until: u64, devices: Value) -> Value {
    json!({ "notification": {
        "event_id": "$2", "room_id": "!a:x", "type": RING, "sender": "@anna:x",
        "sender_display_name": "Anna", "devices": devices, "counts": {},
        "content": { "rings": rings, "video": true, "until": until },
    } })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_wakes_the_phone_and_apple_learns_nothing_of_it() {
    let running = Running::new(true).await;
    let key = Key::new().unwrap();
    let phones = json!([device("app.spjall", PHONE, &key), device("app.spjall.voip", PHONE, &key)]);
    let answer = running.post(PATH, message(phones)).await;
    assert_eq!(answer, (200, json!({ "rejected": [] })));
    let [asked] = &running.asked()[..] else { panic!("only the address for notices") };
    assert_eq!(asked.path, format!("/3/device/{PHONE}"));
    let is = |name: &str| asked.headers[name].to_str().unwrap().to_owned();
    assert_eq!((is("apns-topic"), is("apns-push-type")), ("app.spjall".into(), "alert".into()));
    assert_eq!(is("apns-collapse-id"), key.tag("!a:x"));
    assert_eq!(asked.body["aps"]["badge"], 3);
    assert_eq!(asked.body["aps"]["alert"]["body"], "New message");
    assert_eq!(asked.body["tag"], key.tag("!a:x"));
    let all = format!("{asked:?}").to_lowercase();
    for secret in ["anna", "!a", "$1", "awgaen", &key.write().to_lowercase()] {
        assert!(!all.contains(secret), "{secret}");
    }
    let news = key.open(asked.body["sealed"].as_str().unwrap()).unwrap();
    assert_eq!((&*news.room, news.name.as_deref()), ("!a:x", Some("Anna")));
    assert_eq!(news.content.unwrap()["ciphertext"], "AwgAEn");

    // Apple checks this with the key that it was given.
    let permission = is("authorization");
    let permission = permission.strip_prefix("bearer ").unwrap();
    let (said, signed) = permission.rsplit_once('.').unwrap();
    let signed = BASE64_URL_SAFE_NO_PAD.decode(signed).unwrap();
    let kind = &aws_lc_rs::signature::ECDSA_P256_SHA256_FIXED;
    let public = aws_lc_rs::signature::UnparsedPublicKey::new(kind, &running.public);
    public.verify(said.as_bytes(), &signed).unwrap();
    let read = |part: &str| {
        serde_json::from_slice::<Value>(&BASE64_URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
    };
    let (head, claims) = said.split_once('.').unwrap();
    assert_eq!(read(head), json!({ "alg": "ES256", "kid": "KEYKEYKEY1" }));
    assert_eq!(read(claims)["iss"], "TEAMTEAM12");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_rings_only_where_it_is_to() {
    let running = Running::new(true).await;
    let key = Key::new().unwrap();
    let phones =
        || json!([device("app.spjall", PHONE, &key), device("app.spjall.voip", PHONE, &key)]);
    let until = now() + 60_000;
    assert_eq!(running.post(PATH, call(true, until, phones())).await.0, 200);
    let [asked] = &running.asked()[..] else { panic!("only the address for calls") };
    assert_eq!(asked.headers["apns-topic"], "app.spjall.voip");
    assert_eq!(asked.headers["apns-push-type"], "voip");
    assert_eq!(asked.headers["apns-expiration"], (until / 1000).to_string());
    let news = key.open(asked.body["sealed"].as_str().unwrap()).unwrap();
    assert_eq!((&*news.kind, news.content.unwrap()["video"].clone()), (RING, json!(true)));

    // In a group it is said, and nobody's phone rings.
    assert_eq!(running.post(PATH, call(false, until, phones())).await.0, 200);
    let [asked] = &running.asked()[..] else { panic!("only the address for notices") };
    assert_eq!(asked.headers["apns-topic"], "app.spjall");
    assert_eq!(asked.body["aps"]["alert"]["body"], "A call has started");

    // The chat server was away for a while, and the caller has given up since.
    assert_eq!(running.post(PATH, call(true, now() - 5000, phones())).await.0, 200);
    assert!(running.asked().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_quiet_for_a_while_wakes_nobody() {
    let running = Running::new(true).await;
    let key = Key::new().unwrap();
    let quiet = |until: u64| {
        let mut phones =
            [device("app.spjall", PHONE, &key), device("app.spjall.voip", PHONE, &key)];
        for phone in &mut phones {
            phone["tweaks"] = json!({ QUIET_UNTIL: until });
        }
        json!(phones)
    };
    let later = quiet(now() + 60_000);
    let ok = (200, json!({ "rejected": [] }));
    assert_eq!(running.post(PATH, message(later.clone())).await, ok);
    assert_eq!(running.post(PATH, call(true, now() + 60_000, later)).await, ok);
    assert!(running.asked().is_empty());
    // Nobody has taken the rule away yet, but it is over.
    assert_eq!(running.post(PATH, message(quiet(now() - 1_000))).await, ok);
    assert_eq!(running.asked().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_apple_does_not_know_is_forgotten_and_what_fails_is_tried_again() {
    let running = Running::new(true).await;
    let key = Key::new().unwrap();
    let to = |app: &str, phone: &str| message(json!([device(app, phone, &key)]));
    let gone = running.post(PATH, to("app.spjall", LOST)).await;
    assert_eq!(gone, (200, json!({ "rejected": [LOST] })));
    assert_eq!(running.post(PATH, to("app.spjall", BUSY)).await.0, 502);
    assert_eq!(running.asked().len(), 2);
    // Another app's phone, no phone at all, and one whose app did not say how to talk to it.
    for (app, phone) in [("com.example", PHONE), ("app.spjallx", PHONE), ("app.spjall", "../x")] {
        let (status, answer) = running.post(PATH, to(app, phone)).await;
        assert_eq!((status, &answer["rejected"][0]), (200, &json!(phone)));
    }
    let no_key = message(json!([{ "app_id": "app.spjall", "pushkey": PHONE }]));
    assert_eq!(running.post(PATH, no_key).await.1["rejected"][0], PHONE);
    assert_eq!(running.post(PATH, json!({ "hello": 1 })).await.0, 400);
    assert!(running.asked().is_empty());
    // Read on another device.
    let read = json!({ "notification": {
        "counts": { "unread": 0 },
        "devices": [device("app.spjall", PHONE, &key), device("app.spjall.voip", PHONE, &key)],
    } });
    assert_eq!(running.post(PATH, read).await.0, 200);
    let [asked] = &running.asked()[..] else { panic!("only the address for notices") };
    assert_eq!(asked.body, json!({ "aps": { "badge": 0 } }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_message_still_fits() {
    let running = Running::new(true).await;
    let key = Key::new().unwrap();
    let mut long = message(json!([device("app.spjall", PHONE, &key)]));
    long["notification"]["content"]["ciphertext"] = "A".repeat(60_000).into();
    assert_eq!(running.post(PATH, long).await.0, 200);
    let asked = running.asked().remove(0);
    assert!(asked.body.to_string().len() < 4096);
    let news = key.open(asked.body["sealed"].as_str().unwrap()).unwrap();
    assert_eq!((news.content, news.name.as_deref()), (None, Some("Anna")));
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_told_but_us() {
    let set = "/_matrix/client/v3/pushers/set";
    let to = |url: &str| json!({ "kind": "http", "pushkey": "1", "data": { "url": url } });
    let ours = to(&format!("https://{DOMAIN}{PATH}"));
    let none = json!({ "kind": null, "pushkey": "1" });
    let running = Running::new(true).await;
    // The made-up chat server gives back what it gets.
    assert_eq!(running.post(set, ours.clone()).await, (200, ours.clone()));
    assert_eq!(running.post(set, none.clone()).await, (200, none.clone()));
    for url in ["https://example.com/_matrix/push/v1/notify", "http://chat:8008/", ""] {
        let (status, answer) = running.post(set, to(url)).await;
        assert_eq!((status, &answer["errcode"]), (403, &json!("M_FORBIDDEN")), "{url}");
    }
    assert_eq!(running.post(set, json!({ "kind": "email" })).await.0, 403);
    assert_eq!(running.post(set, json!({ "pushkey": "1" })).await.0, 403);
    let asks = running.client().get(format!("https://{DOMAIN}{PATH}")).send().await.unwrap();
    assert_eq!(asks.status(), 200);

    // Without a key nobody is woken, and an app can tell.
    let without = Running::new(false).await;
    let asks = without.client().get(format!("https://{DOMAIN}{PATH}")).send().await.unwrap();
    assert_eq!(asks.status(), 404);
    assert_eq!(without.post(set, ours).await.0, 403);
    assert_eq!(without.post(set, none).await.0, 200);
}
