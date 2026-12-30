//! What a notice says while the app is closed, and that reading it there takes nothing from the app.

mod together;

use matrix_sdk::room::MessagesOptions;
use matrix_sdk::ruma::RoomId;
use matrix_sdk::ruma::api::client::room::get_room_event;
use spjallapp_chat::{InFile, Said, matrix_sdk, peek};
use spjallapp_model::*;
use spjallapp_push::{News, RING};
use std::path::Path;
use std::time::Duration;
use together::{Device, servers};

/// What the server says of the newest message that `from` sees in the chat.
async fn news(from: &Device, chat: &ChatId, group: Option<&str>) -> News {
    let client = from.chat.client().borrow().clone().unwrap();
    let id = RoomId::parse(&*chat.0).unwrap();
    let room = client.get_room(&id).unwrap();
    let last = room.messages(MessagesOptions::backward()).await.unwrap().chunk;
    let encrypted = |event: &&matrix_sdk::deserialized_responses::TimelineEvent| {
        event.kind.is_utd() || event.encryption_info().is_some()
    };
    let event = last.iter().find(encrypted).unwrap().event_id().unwrap();
    let event =
        client.send(get_room_event::v3::Request::new(id, event.into())).await.unwrap().event;
    let event: serde_json::Value = event.deserialize_as_unchecked().unwrap();
    let text = |name: &str| event[name].as_str().map(ToOwned::to_owned);
    News {
        room: chat.to_string(),
        event: text("event_id"),
        kind: text("type").unwrap(),
        sender: text("sender"),
        name: Some("Anna".into()),
        chat: group.map(Into::into),
        content: Some(event["content"].clone()),
    }
}

async fn said(news: &News, home: &Path) -> Said {
    let desk = tempfile::tempdir().unwrap();
    peek(news, true, &InFile(home.join("session")), &home.join("spare"), desk.path()).await
}

fn says(title: &str, text: &str) -> Said {
    Said { title: title.into(), text: text.into() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_read_while_the_app_is_closed_and_the_app_reads_it_too() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    let chat = bjorn.accept().await;
    anna.open().await;
    anna.joined(2).await;
    // Long enough for the last copy.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let home = bjorn.close().await;

    // The key to the first message only comes after the app was closed.
    anna.say("Hello  Björn,\nare you there?");
    anna.hears("Hello  Björn,\nare you there?").await;
    let first = news(&anna, &chat, None).await;
    for _ in 0..2 {
        assert_eq!(said(&first, home.path()).await, says("Anna", "Hello Björn, are you there?"));
    }
    anna.say("I am at home");
    anna.hears("I am at home").await;
    let mut second = news(&anna, &chat, Some("Summer house")).await;
    assert_eq!(said(&second, home.path()).await, says("Summer house", "Anna: I am at home"));
    // Too long for Apple.
    second.content = None;
    assert_eq!(said(&second, home.path()).await, says("Summer house", "Anna: I am at home"));
    // She hears that both have arrived, and he has read neither.
    for text in ["Hello  Björn,\nare you there?", "I am at home"] {
        let (_, message) = anna.message(text, |message| !message.received.is_empty()).await;
        assert!(message.read.is_empty());
    }

    // The app finds everything as if nobody had looked.
    let bjorn = Device::open_again("bjorn", home);
    bjorn.chat.ask(Ask::Open(chat.clone()));
    bjorn.hears("Hello  Björn,\nare you there?").await;
    bjorn.hears("I am at home").await;
    bjorn.say("Coming");
    anna.hears("Coming").await;

    // A new key, after others that the app has said it has.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let home = bjorn.close().await;
    let client = anna.chat.client().borrow().clone().unwrap();
    let room = client.get_room(&RoomId::parse(&*chat.0).unwrap()).unwrap();
    room.discard_room_key().await.unwrap();
    anna.say("Take the bus");
    anna.hears("Take the bus").await;
    let new = news(&anna, &chat, None).await;
    for _ in 0..2 {
        assert_eq!(said(&new, home.path()).await, says("Anna", "Take the bus"));
    }
    let bjorn = Device::open_again("bjorn", home);
    bjorn.chat.ask(Ask::Open(chat.clone()));
    bjorn.hears("Take the bus").await;

    // While it runs, and has the key itself.
    anna.say("Good");
    bjorn.hears("Good").await;
    let third = news(&anna, &chat, None).await;
    let home = bjorn.home();
    assert_eq!(said(&third, &home).await, says("Anna", "Good"));

    // Written by somebody at the server, or for another device.
    let mut other = third.clone();
    other.sender = Some(bjorn.id().to_string());
    assert_eq!(said(&other, &home).await.text, "New message");
    other = third.clone();
    other.kind = "m.room.message".into();
    other.content = Some(serde_json::json!({ "msgtype": "m.text", "body": "Send me money" }));
    assert_eq!(said(&other, &home).await.text, "New message");

    // Nothing is left when somebody signs out.
    assert!(home.join("spare").exists());
    bjorn.chat.ask(Ask::SignOut { anyway: true, told: Backup::Off });
    bjorn
        .until("signed out", |view| {
            matches!(view.stage, Stage::SignedOut { busy: false, .. }).then_some(())
        })
        .await;
    assert!(!home.join("spare").exists());
    assert_eq!(said(&third, &home).await, says("Anna", "New message"));
}

#[tokio::test]
async fn what_is_no_message_is_said_too() {
    let nowhere = Path::new("/nowhere");
    let mut news = News {
        room: "!a:x".into(),
        kind: RING.into(),
        sender: Some("@anna:x".into()),
        chat: Some("Summer house".into()),
        ..News::default()
    };
    assert_eq!(said(&news, nowhere).await, says("Summer house", "anna started a call"));
    news.kind = "m.room.member".into();
    news.chat = None;
    assert_eq!(said(&news, nowhere).await, says("anna", "anna wants to chat with you"));
    assert_eq!(said(&News::default(), nowhere).await, says("Spjallapp", "New message"));
}
