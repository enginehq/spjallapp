//! What a phone is woken for while its app is closed, by a real chat server on this machine.

mod together;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};
use spjallapp_chat::{Key, Phone};
use spjallapp_meet::*;
use spjallapp_model::{Ask, Mute};
use spjallapp_push::{RING, Ring};
use together::*;

/// Stands where our server would ask Apple. It writes down who was to hear of what.
struct Apple {
    at: String,
    told: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Apple {
    async fn new() -> Self {
        let told = Arc::new(Mutex::new(Vec::new()));
        let seen = told.clone();
        let take = async move |Json(news): Json<Value>| {
            let news = &news["notification"];
            let phone = &news["devices"][0];
            assert!(Key::read(phone["data"]["key"].as_str().unwrap()).is_some());
            // The number of what is unread goes there as well, by itself.
            if news["room_id"].is_string() {
                let app = phone["app_id"].as_str().unwrap().to_owned();
                seen.lock().unwrap().push((app, news.clone()));
            }
            Json(json!({ "rejected": [] }))
        };
        let app = Router::new().route(spjallapp_push::PATH, post(take));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}{}", listener.local_addr().unwrap(), spjallapp_push::PATH);
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { at, told }
    }

    /// All since the last time, for the phone's address for notices.
    async fn told(&self) -> Vec<Value> {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let told = std::mem::take(&mut *self.told.lock().unwrap());
        let (notices, calls): (Vec<_>, Vec<_>) =
            told.into_iter().partition(|(app, _)| app == "app.spjall");
        // Our own server sorts them.
        assert_eq!(notices.len(), calls.len());
        notices.into_iter().map(|(_, news)| news).collect()
    }

    async fn wakes(&self, person: &Person) {
        assert!(!person.chat.is_woken());
        person.chat.wake_by(Phone {
            app: "app.spjall".into(),
            notices: Some("aa".repeat(32)),
            calls: Some("bb".repeat(32)),
            key: Key::new().unwrap(),
            trying: false,
            through: Some(self.at.clone()),
        });
        let known = async {
            while !person.chat.is_woken() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), known).await.expect("the server knows it");
    }
}

/// It rings for as long as in the app: the server is told by that what is of a call.
async fn person(name: &'static str, servers: &spjallapp_servers::Servers) -> Person {
    Person::with(name, servers, |options| options.ring_for = Duration::from_secs(60)).await
}

fn kinds(told: &[Value]) -> Vec<&str> {
    told.iter().map(|news| news["type"].as_str().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_and_a_message_wake_the_phone_and_nothing_else_does() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) = tokio::join!(person("anna", &servers), person("bjorn", &servers));
    let chat = private(&anna, &bjorn).await;
    let apple = Apple::new().await;
    apple.wakes(&bjorn).await;

    let write = |text: &str| {
        anna.chat.ask(Ask::Open(chat.clone()));
        let say = Ask::Say { text: text.into(), reply: None };
        anna.chat.ask(Ask::In(chat.clone(), Box::new(say)));
    };
    // From a thread of the phone's, as when it wakes the app.
    std::thread::scope(|thread| thread.spawn(|| bjorn.chat.hurry()).join()).unwrap();
    write("Hello");
    let told = apple.told().await;
    assert_eq!(kinds(&told), ["m.room.encrypted"]);
    assert_eq!(told[0]["sender_display_name"], "anna");
    assert!(!told[0].to_string().contains("Hello"));

    // Ringing, answering, talking and hanging up: all of that is told to the phone's app, which is
    // to be woken once.
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_rung().await;
    bjorn.answers(&chat);
    tokio::join!(anna.is_on(), bjorn.is_on());
    anna.meet.ask(CallAsk::Leave);
    bjorn.ended().await;
    let told = apple.told().await;
    assert_eq!(kinds(&told), [RING]);
    let ring: Ring = serde_json::from_value(told[0]["content"].clone()).unwrap();
    assert!(ring.rings && ring.video);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let left = ring.until as i64 - now.as_millis() as i64;
    assert!((0..60_000).contains(&left), "{left}");

    // Given up, and declined.
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_rung().await;
    anna.meet.ask(CallAsk::Leave);
    anna.ended().await;
    bjorn.stops_ringing().await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_rung().await;
    bjorn.declines(&chat);
    anna.ended().await;
    assert_eq!(kinds(&apple.told().await), [RING, RING]);

    // Not from a chat that is muted.
    bjorn.chat.ask(Ask::Mute(chat.clone(), Mute::Always));
    bjorn
        .until("a muted chat", |view| view.chats.iter().any(|chat| chat.muted).then_some(()))
        .await;
    write("Are you there?");
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_rung().await;
    anna.meet.ask(CallAsk::Leave);
    anna.ended().await;
    assert_eq!(kinds(&apple.told().await), [""; 0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_in_a_group_is_said_and_does_not_ring() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, celia) = tokio::join!(
        person("anna", &servers),
        person("bjorn", &servers),
        person("celia", &servers)
    );
    let apple = Apple::new().await;
    apple.wakes(&bjorn).await;
    let chat = group(&anna, &[&bjorn, &celia]).await;
    assert_eq!(kinds(&apple.told().await), ["m.room.member"], "asked to come along");
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    anna.is_on().await;
    let told = apple.told().await;
    assert_eq!(kinds(&told), [RING]);
    assert_eq!(
        (&told[0]["content"]["rings"], &told[0]["room_name"]),
        (&json!(false), &json!("Summer house"))
    );
}
