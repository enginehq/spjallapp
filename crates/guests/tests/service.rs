//! The service between a chat server and a call server that are made up, and note what they are
//! asked. The real ones are in crates/meet/tests/link.rs.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use serde_json::{Value, json};
use spjallapp_guests::{Guests, Limits, Settings, room_of};
use tempfile::TempDir;

/// Both servers in one.
#[derive(Default)]
struct Made {
    rooms: BTreeSet<String>,
    people: usize,
    down: bool,
    /// Opening a room takes so long.
    slow_open: Duration,
    /// Closing a room takes so long.
    slow: Duration,
    /// Saying who is in a room takes so long.
    slow_look: Duration,
    asked: Vec<(String, Value, Value)>,
}

type Others = Arc<Mutex<Made>>;

async fn userinfo(
    Query(asked): Query<std::collections::HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    match asked["access_token"].as_str() {
        "anna" => (StatusCode::OK, Json(json!({ "sub": "@anna:spjallapp.test" }))),
        "bjorn" => (StatusCode::OK, Json(json!({ "sub": "@bjorn:spjallapp.test" }))),
        "stranger" => (StatusCode::OK, Json(json!({ "sub": "@anna:elsewhere.test" }))),
        _ => (StatusCode::UNAUTHORIZED, Json(json!({ "errcode": "M_UNKNOWN_TOKEN" }))),
    }
}

async fn room_service(
    State(others): State<Others>,
    Path(what): Path<String>,
    headers: HeaderMap,
    Json(ask): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let slow = match (what.as_str(), others.lock().unwrap()) {
        ("CreateRoom", others) => others.slow_open,
        ("DeleteRoom", others) => others.slow,
        ("ListParticipants", others) => others.slow_look,
        _ => Duration::ZERO,
    };
    tokio::time::sleep(slow).await;
    let mut others = others.lock().unwrap();
    if others.down {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "code": "unavailable" })));
    }
    let token = headers["authorization"].to_str().unwrap().strip_prefix("Bearer ").unwrap();
    others.asked.push((what.clone(), claims(token), ask.clone()));
    let missing = (StatusCode::NOT_FOUND, Json(json!({ "code": "not_found" })));
    match what.as_str() {
        "CreateRoom" => {
            others.rooms.insert(ask["name"].as_str().unwrap().into());
            (StatusCode::OK, Json(json!({ "name": ask["name"] })))
        }
        "ListParticipants" if others.rooms.contains(ask["room"].as_str().unwrap()) => {
            let people: Vec<_> =
                (0..others.people).map(|i| json!({ "identity": i.to_string() })).collect();
            (StatusCode::OK, Json(json!({ "participants": people })))
        }
        "DeleteRoom" if others.rooms.remove(ask["room"].as_str().unwrap()) => {
            (StatusCode::OK, Json(json!({})))
        }
        _ => missing,
    }
}

fn claims(token: &str) -> Value {
    let part = token.split('.').nth(1).unwrap();
    serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(part).unwrap()).unwrap()
}

struct Test {
    guests: Option<Guests>,
    others: Others,
    settings: Settings,
    client: reqwest::Client,
    folder: TempDir,
}

impl Test {
    async fn new(change: impl FnOnce(&mut Settings)) -> Self {
        let others = Others::default();
        let routes = Router::new()
            .route("/_matrix/federation/v1/openid/userinfo", get(userinfo))
            .route("/twirp/livekit.RoomService/{what}", post(room_service))
            .with_state(others.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let inside = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, routes).await });
        let folder = tempfile::tempdir().unwrap();
        let page = folder.path().join("page");
        std::fs::create_dir(&page).unwrap();
        std::fs::write(page.join("index.html"), "<!doctype html>").unwrap();
        for name in ["page.js", "worker.js", "style.css"] {
            std::fs::write(page.join(name), "1").unwrap();
        }
        let mut settings = Settings {
            listen: "127.0.0.1:0".parse().unwrap(),
            page: Some(page),
            state: folder.path().join("links.json"),
            calls: "wss://calls.test/calls".into(),
            calls_inside: inside.clone(),
            chat_inside: inside,
            server_name: "spjallapp.test".into(),
            api_key: "key".into(),
            api_secret: "secret".into(),
            behind_proxy: true,
            limits: Limits { shortest: 1, joins: 1000, changes: 1000, ..Default::default() },
        };
        change(&mut settings);
        let guests = Some(Guests::start(settings.clone()).unwrap());
        Self { guests, others, settings, client: reqwest::Client::new(), folder }
    }

    async fn send(&self, what: &str, from: &str, ask: String) -> (u16, Value) {
        let address = self.guests.as_ref().unwrap().address;
        let answer = self
            .client
            .post(format!("http://{address}/call/api/{what}"))
            .header("content-type", "application/json")
            .header("x-forwarded-for", from)
            .body(ask)
            .send()
            .await
            .unwrap();
        (answer.status().as_u16(), answer.json().await.unwrap_or_default())
    }

    async fn ask(&self, what: &str, ask: Value) -> (u16, Value) {
        self.send(what, "192.0.2.1", ask.to_string()).await
    }

    async fn make(&self, who: &str, lasts: u64) -> String {
        let (status, made) = self.ask("make", json!({ "token": who, "lasts": lasts })).await;
        assert_eq!(status, 200, "{made}");
        made["id"].as_str().unwrap().to_owned()
    }

    async fn join(&self, id: &str) -> (u16, Value) {
        self.ask("join", json!({ "id": id, "name": "Dora" })).await
    }

    fn restart(&mut self) {
        self.guests.take();
        self.guests = Some(Guests::start(self.settings.clone()).unwrap());
    }

    fn rooms(&self) -> usize {
        self.others.lock().unwrap().rooms.len()
    }

    async fn closes(&self) {
        self.until("the call to be closed", || self.rooms() == 0).await;
    }

    async fn until(&self, what: &str, is: impl Fn() -> bool) {
        for _ in 0..100 {
            if is() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("waited in vain for {what}");
    }
}

fn error(answer: &(u16, Value)) -> (u16, &str) {
    (answer.0, answer.1["error"].as_str().unwrap_or("none"))
}

#[tokio::test]
async fn only_our_own_people_make_links() {
    let test = Test::new(|_| {}).await;
    for token in ["", "guess", "stranger"] {
        let answer = test.ask("make", json!({ "token": token, "lasts": 60 })).await;
        assert_eq!(error(&answer), (401, "who-are-you"), "{token}");
    }
    for lasts in [0, 30 * 24 * 60 * 60 + 1] {
        let answer = test.ask("make", json!({ "token": "anna", "lasts": lasts })).await;
        assert_eq!(error(&answer), (400, "unreadable"), "{lasts}");
    }
    let id = test.make("anna", 60).await;
    assert_eq!(BASE64_URL_SAFE_NO_PAD.decode(&id).unwrap().len(), 16);
    assert_ne!(id, test.make("anna", 60).await);
    let kept = std::fs::read_to_string(&test.settings.state).unwrap();
    assert!(!kept.contains(&id), "the file would let whoever reads it join");
}

#[tokio::test]
async fn a_permission_is_for_one_room_and_little_else() {
    let test = Test::new(|_| {}).await;
    let id = test.make("anna", 60).await;
    let (status, got) = test.join(&id).await;
    assert_eq!((status, got["url"].as_str()), (200, Some("wss://calls.test/calls")));
    // Without anybody's clock: what is left of the minute it was made for.
    let left = got["left"].as_u64().unwrap();
    assert!((50_000..=60_000).contains(&left), "{left} ms are left");
    let claims = claims(got["token"].as_str().unwrap());
    assert_eq!(
        claims["video"],
        json!({
            "room": room_of(&id),
            "roomJoin": true,
            "canSubscribe": true,
            "canPublish": true,
            "canPublishSources": ["camera", "microphone", "screen_share"],
            "canPublishData": false,
            "canUpdateOwnMetadata": false,
        })
    );
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs();
    assert!(claims["exp"].as_u64().unwrap() <= now + 120);
    assert_eq!((&claims["sub"], claims["name"].as_str()), (&got["who"], Some("Dora")));
    assert_ne!(got["who"], test.join(&id).await.1["who"]);
    let others = test.others.lock().unwrap();
    let (what, grant, ask) = &others.asked[0];
    assert_eq!((what.as_str(), &grant["video"]), ("CreateRoom", &json!({ "roomCreate": true })));
    assert_eq!(ask, &json!({ "name": room_of(&id), "max_participants": 16 }));
}

#[tokio::test]
async fn a_link_that_never_was_and_one_that_is_over_look_the_same() {
    let test = Test::new(|_| {}).await;
    let id = test.make("anna", 60).await;
    assert_eq!(test.ask("look", json!({ "id": id })).await.0, 200);
    assert_eq!(test.join(&id).await.0, 200);
    assert_eq!(test.rooms(), 1);

    // Not everybody can end it.
    let answer = test.ask("end", json!({ "token": "bjorn", "id": id })).await;
    assert_eq!(error(&answer), (404, "over"));
    let answer = test.ask("end", json!({ "token": "guess", "id": id })).await;
    assert_eq!(error(&answer), (401, "who-are-you"));
    assert_eq!(test.join(&id).await.0, 200);

    assert_eq!(test.ask("end", json!({ "token": "anna", "id": id })).await.0, 200);
    test.closes().await;
    let (over, never) = (test.join(&id).await, test.join("AAAAAAAAAAAAAAAAAAAAAA").await);
    assert_eq!(error(&over), (404, "over"));
    assert_eq!(over, never);
    assert_eq!(test.rooms(), 0, "a room was made for nobody");
}

#[tokio::test]
async fn it_ends_by_itself() {
    let test = Test::new(|_| {}).await;
    let id = test.make("anna", 1).await;
    assert_eq!(test.join(&id).await.0, 200);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(error(&test.join(&id).await), (404, "over"));
    test.closes().await;
}

/// The call server takes its time to say who is there, and meanwhile the link is over.
#[tokio::test]
async fn nobody_gets_in_who_asked_just_before_the_end() {
    let test = Test::new(|_| {}).await;
    let look = Duration::from_millis(1500);
    let (before, after) = (test.make("anna", 60).await, test.make("anna", 60).await);
    let (gone, ends) = (test.make("anna", 60).await, test.make("anna", 1).await);
    test.others.lock().unwrap().slow_look = look;
    // It runs out. Its room may still be there.
    assert_eq!(error(&test.join(&ends).await), (404, "over"));
    // It is ended by hand, and its room is closed before the answer or after it.
    for (id, slow) in [(&before, Duration::ZERO), (&after, 2 * look)] {
        test.others.lock().unwrap().slow = slow;
        let end = async {
            tokio::time::sleep(look / 3).await;
            test.ask("end", json!({ "token": "anna", "id": id })).await
        };
        let (join, end) = tokio::join!(test.join(id), end);
        assert_eq!((error(&join), end.0), ((404, "over"), 200), "{slow:?}");
    }
    // The link is good, but the call server has lost the room: nobody could join it.
    let lose = async {
        tokio::time::sleep(look / 3).await;
        test.others.lock().unwrap().rooms.remove(&room_of(&gone));
    };
    assert_eq!(error(&tokio::join!(test.join(&gone), lose).0), (502, "try-again"));
    test.others.lock().unwrap().slow_look = Duration::ZERO;
    assert_eq!(test.join(&gone).await.0, 200);
}

/// The link is over while its room is still being opened, and closing it does not work at first.
#[tokio::test]
async fn a_room_that_opens_too_late_is_closed_all_the_same() {
    let test = Test::new(|_| {}).await;
    let id = test.make("anna", 60).await;
    test.others.lock().unwrap().slow_open = Duration::from_millis(900);
    let end = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let ended = test.ask("end", json!({ "token": "anna", "id": id })).await;
        // Time enough to close what is not there yet, and to forget it.
        tokio::time::sleep(Duration::from_millis(300)).await;
        ended
    };
    let (join, end) = tokio::join!(test.join(&id), end);
    assert_eq!((error(&join), end.0), ((404, "over"), 200));
    test.closes().await;
    let others = test.others.lock().unwrap();
    let asked: Vec<_> = others.asked.iter().map(|(what, ..)| what.as_str()).collect();
    assert_eq!(asked, ["CreateRoom", "DeleteRoom"]);
}

#[tokio::test]
async fn a_restart_forgets_nothing() {
    let mut test = Test::new(|_| {}).await;
    let (kept, ended) = (test.make("anna", 60).await, test.make("anna", 60).await);
    assert_eq!(test.join(&ended).await.0, 200);
    // The call server is away while the link is ended, and the service with it afterwards.
    test.others.lock().unwrap().down = true;
    assert_eq!(test.ask("end", json!({ "token": "anna", "id": ended })).await.0, 200);
    assert_eq!(error(&test.join(&kept).await), (502, "try-again"));
    test.restart();
    assert_eq!(error(&test.join(&ended).await), (404, "over"));
    assert_eq!(test.rooms(), 1);
    test.others.lock().unwrap().down = false;
    test.closes().await;
    assert_eq!(test.join(&kept).await.0, 200);
    // Whoever lost their links can end them all the same.
    let (_, answer) = test.ask("end", json!({ "token": "anna" })).await;
    assert_eq!(answer["ended"], 1);
    assert_eq!(error(&test.join(&kept).await), (404, "over"));
    assert!(test.folder.path().join("links.json").exists());
}

#[tokio::test]
async fn limits() {
    let test = Test::new(|settings| {
        settings.limits.links_each = 2;
        settings.limits.links = 3;
        settings.limits.people = 3;
        settings.limits.joins = 20;
        settings.limits.changes = 7;
    })
    .await;
    let id = test.make("anna", 60).await;
    test.make("anna", 60).await;
    let make = |who: &str| json!({ "token": who, "lasts": 60 });
    assert_eq!(error(&test.ask("make", make("anna")).await), (409, "too-many-links"));
    test.make("bjorn", 60).await;
    assert_eq!(error(&test.ask("make", make("bjorn")).await), (409, "too-many-links"));

    test.others.lock().unwrap().people = 2;
    assert_eq!(test.join(&id).await.0, 200);
    test.others.lock().unwrap().people = 3;
    assert_eq!(error(&test.join(&id).await), (409, "full"));

    // What somebody says of where they are does not count, only what our own web server adds.
    let join = json!({ "id": "guess", "name": "x" }).to_string();
    for i in 0..=20 {
        let (status, _) =
            test.send("join", &format!("198.51.100.{i}, 192.0.2.9"), join.clone()).await;
        assert_eq!(status, if i < 20 { 404 } else { 429 }, "try {i}");
    }
    assert_eq!(test.send("join", "192.0.2.10", join.clone()).await.0, 404);
    test.ask("end", json!({ "token": "guess" })).await;
    test.ask("end", json!({ "token": "guess" })).await;
    assert_eq!(error(&test.ask("make", make("bjorn")).await), (429, "too-fast"));

    let long = json!({ "id": id, "name": "x".repeat(5000) }).to_string();
    assert_eq!(test.send("join", "192.0.2.11", long).await.0, 400);
    for bad in ["", "{", "[]", r#"{"id":"x"}"#, r#"{"id":"x","name":" "}"#] {
        assert_eq!(test.send("join", "192.0.2.11", bad.into()).await.0, 400, "{bad}");
    }
}

#[tokio::test]
async fn the_page() {
    let test = Test::new(|_| {}).await;
    let address = test.guests.as_ref().unwrap().address;
    let get = |path: &str| test.client.get(format!("http://{address}{path}")).send();
    let page = get("/call/whatever").await.unwrap();
    assert_eq!(page.status(), 200);
    let policy = page.headers()["content-security-policy"].to_str().unwrap();
    assert!(policy.starts_with("default-src 'none'; script-src 'self'; "), "{policy}");
    assert!(policy.contains("connect-src 'self' wss://calls.test https://calls.test;"), "{policy}");
    assert!(!policy.contains("unsafe"));
    assert_eq!(page.headers()["referrer-policy"], "no-referrer");
    assert_eq!(page.text().await.unwrap(), "<!doctype html>");
    assert_eq!(get("/call/page/page.js").await.unwrap().status(), 200);
    for path in ["/", "/call/", "/call/page/..%2flinks.json", "/call/page/links.json"] {
        assert_eq!(get(path).await.unwrap().status(), 404, "{path}");
    }
}

/// It would look well, and nobody could open a link.
#[tokio::test]
async fn it_does_not_start_with_half_a_page() {
    let mut test = Test::new(|_| {}).await;
    test.guests.take();
    let page = test.settings.page.clone().unwrap();
    std::fs::write(page.join("worker.js"), "").unwrap();
    assert!(Guests::start(test.settings.clone()).is_err());
    std::fs::remove_dir_all(page).unwrap();
    assert!(Guests::start(test.settings.clone()).is_err());
    test.settings.page = None;
    test.restart();
    assert_eq!(test.ask("look", json!({ "id": "guess" })).await.0, 404);
}

#[tokio::test]
async fn many_calls_that_close_slowly_hold_up_nobody() {
    const MANY: usize = 60;
    let test = Test::new(|settings| settings.limits.links_each = 100).await;
    let kept = test.make("bjorn", 60).await;
    assert_eq!(test.join(&kept).await.0, 200);
    test.others.lock().unwrap().slow = Duration::from_secs(1);
    for _ in 0..MANY {
        let id = test.make("anna", 3).await;
        assert_eq!(test.join(&id).await.0, 200);
    }
    // They run out, and are closed so many at a time.
    test.until("the first to be closed", || test.rooms() <= MANY).await;
    let start = std::time::Instant::now();
    assert!(test.rooms() > 20, "too few are left, so this says nothing");
    test.ask("end", json!({ "token": "bjorn", "id": kept })).await;
    let room = room_of(&kept);
    test.until("it to be closed", || !test.others.lock().unwrap().rooms.contains(&room)).await;
    assert!(start.elapsed() < Duration::from_millis(2700), "{:?}", start.elapsed());
    assert!(test.rooms() > 0, "it was the last one");
    test.closes().await;
}

/// The file cannot be written for a while, as when the disk is full.
#[cfg(unix)]
#[tokio::test]
async fn what_could_not_be_written_is_written_later() {
    use std::os::unix::fs::PermissionsExt;
    let mut test = Test::new(|settings| {
        let folder = settings.state.with_file_name("state");
        std::fs::create_dir(&folder).unwrap();
        settings.state = folder.join("links.json");
    })
    .await;
    let id = test.make("anna", 60).await;
    assert_eq!(test.join(&id).await.0, 200);
    let folder = test.settings.state.parent().unwrap().to_owned();
    let allow = |mode| std::fs::set_permissions(&folder, PermissionsExt::from_mode(mode)).unwrap();
    let kept = || std::fs::read_to_string(&test.settings.state).unwrap();
    allow(0o500);
    assert_eq!(
        error(&test.ask("end", json!({ "token": "anna", "id": id })).await),
        (502, "try-again")
    );
    let refused = test.ask("make", json!({ "token": "anna", "lasts": 60 })).await;
    assert_eq!(error(&refused), (502, "try-again"));
    // It is over all the same, and everybody is put out.
    assert_eq!(error(&test.join(&id).await), (404, "over"));
    test.closes().await;
    assert!(kept().contains(&room_of(&id)), "it was written, so this says nothing");
    // Nobody asks for anything any more.
    allow(0o700);
    test.until("the file", || kept() == r#"{"links":{}}"#).await;
    test.restart();
    assert_eq!(error(&test.join(&id).await), (404, "over"));
}

/// The new file is a pipe that nobody reads from, so that writing it takes as long as it likes.
#[cfg(unix)]
#[tokio::test]
async fn a_slow_disk_holds_up_nobody_else() {
    let test = Test::new(|_| {}).await;
    let id = test.make("anna", 60).await;
    let short = test.make("anna", 2).await;
    assert_eq!(test.join(&short).await.0, 200);
    let pipe = test.settings.state.with_extension("new");
    assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    let make = test.ask("make", json!({ "token": "anna", "lasts": 60 }));
    let mut make = std::pin::pin!(make);
    let wait = Duration::from_millis(500);
    assert!(tokio::time::timeout(wait, &mut make).await.is_err(), "answered before it was written");
    let look = test.ask("look", json!({ "id": id }));
    assert_eq!(tokio::time::timeout(wait, look).await.expect("an answer").0, 200);
    // A call whose link runs out meanwhile is closed.
    assert_eq!(test.rooms(), 1, "it was closed too early, so this says nothing");
    let closed = tokio::time::timeout(Duration::from_secs(9), test.closes()).await;
    assert!(tokio::time::timeout(wait, &mut make).await.is_err(), "it was written meanwhile");
    // A pipe cannot be kept, so the first one fails, and then it is a file again.
    let read = tokio::task::spawn_blocking(move || {
        let mut read = std::fs::File::open(&pipe).unwrap();
        std::fs::remove_file(&pipe).unwrap();
        std::io::Read::read_to_end(&mut read, &mut Vec::new()).unwrap();
    });
    assert_eq!(error(&make.await), (502, "try-again"));
    read.await.unwrap();
    // Not before: the service does not stop while it writes.
    closed.expect("the call to be closed while the disk was slow");
    test.make("anna", 60).await;
}

#[tokio::test]
async fn a_damaged_file_is_not_taken_for_an_empty_one() {
    let mut test = Test::new(|_| {}).await;
    test.guests.take();
    std::fs::write(&test.settings.state, "{\"links\":").unwrap();
    assert!(Guests::start(test.settings.clone()).is_err());
}
