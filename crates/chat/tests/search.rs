//! Finding what was said a while ago.

mod together;

use spjallapp_model::*;
use together::{Device, said, servers};

async fn finds(device: &Device, words: &str, count: usize) -> Vec<Hit> {
    // What was just said is put into the index a moment later, so ask again until it is there.
    for _ in 0..160 {
        device.chat.ask(Ask::FindMessages(words.into()));
        let hits = device
            .until("an answer", |view| {
                (*view.said.words == *words).then(|| view.said.messages.clone())
            })
            .await;
        if hits.len() == count {
            return hits;
        }
        device.chat.ask(Ask::FindMessages(String::new()));
        device.until("nothing", |view| view.said.words.is_empty().then_some(())).await;
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("{words}: {:?}", device.chat.view().said);
}

#[tokio::test(flavor = "multi_thread")]
async fn old_messages_are_found_and_shown_in_their_place() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    let chat = anna.open().await.id.clone();
    anna.say("Öll stórfjölskyldan kemur á laugardag");
    bjorn.accept().await;
    bjorn.hears("Öll stórfjölskyldan kemur á laugardag").await;
    anna.say("See you at noon");
    let (noon, _) = anna.hears("See you at noon").await;
    anna.say("The secret word is walrus");
    let (secret, _) = bjorn.hears("The secret word is walrus").await;
    let _ = secret;
    anna.chat.ask(Ask::Edit { line: noon, text: "See you at midnight".into() });
    bjorn.hears("See you at midnight").await;
    let (secret, _) = anna.hears("The secret word is walrus").await;
    anna.chat.ask(Ask::Delete(secret));
    for part in 0..6 {
        for i in 0..25 {
            anna.say(&format!("filler {part} {i}"));
        }
        bjorn.hears(&format!("filler {part} 24")).await;
    }

    // The beginning of a word is enough, and capitals do not matter.
    let hits = finds(&bjorn, "STÓRFJ laugar", 1).await;
    assert_eq!(hits[0].chat, chat);
    assert_eq!(&*hits[0].from, "anna");
    assert!(!hits[0].mine);
    assert_eq!(&*hits[0].text, "Öll stórfjölskyldan kemur á laugardag");
    finds(&bjorn, "stórfj walrus", 0).await;
    // As it is now, not as it was.
    finds(&bjorn, "noon", 0).await;
    let midnight = finds(&bjorn, "midnight", 1).await.remove(0);
    finds(&bjorn, "walrus", 0).await;

    // After a restart only the end of the chat is there at first.
    let bjorn = bjorn.restart().await;
    let hit = finds(&bjorn, "stórfj", 1).await.remove(0);
    for hit in [hit, midnight] {
        bjorn.chat.ask(Ask::Reach { chat: hit.chat.clone(), message: hit.message.clone() });
        bjorn
            .until("the message in its place", |view| {
                let open = view.open.as_ref()?;
                let (message, line) = open.reached.as_ref()?;
                if *message != hit.message {
                    return None;
                }
                let row = open.lines.iter().find(|row| row.id == *line)?;
                let What::Message(message) = &row.what else { return None };
                (said(message) == Some(&*hit.text)).then_some(())
            })
            .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_finds_what_was_said_before_it() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    let chat = anna.open().await.id.clone();
    bjorn.accept().await;
    anna.say("The ferry leaves from Þorlákshöfn");
    // Far more than a new device gets by itself.
    for part in 0..4 {
        for i in 0..25 {
            anna.say(&format!("filler {part} {i}"));
        }
        bjorn.hears(&format!("filler {part} 24")).await;
    }
    bjorn.chat.ask(Ask::MakeRecoveryKey);
    let key = bjorn.until("a recovery key", |view| view.safety.new_key.clone()).await;
    bjorn.chat.ask(Ask::KeyWrittenDown);
    bjorn
        .until("a backup", |view| {
            (view.safety.new_key.is_none() && view.safety.backup == Backup::On).then_some(())
        })
        .await;
    // The backup is made in the background.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let new = Device::sign_in("bjorn", &servers).await;
    new.until("a new device", |view| {
        (view.safety.device == spjallapp_model::Device::Unconfirmed).then_some(())
    })
    .await;
    // Whoever types the key takes their time, and until then every message is locked.
    new.until("the chat", |view| view.chats.first().map(|_| ())).await;
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    new.chat.ask(Ask::UseRecoveryKey(key.to_string()));
    let hit = finds(&new, "þorláks", 1).await.remove(0);
    assert_eq!(hit.chat, chat);
    assert!(new.chat.view().open.is_none());
}
