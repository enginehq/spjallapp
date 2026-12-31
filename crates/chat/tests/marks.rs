//! Keeping order: chats that are pinned, put away or quiet, messages that are marked or sent on, what a
//! group says about itself, and people one does not want to hear from.

mod together;

use spjallapp_model::*;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use together::{Device, PASSWORD, find, said, servers};

fn chat(view: &View, id: &ChatId) -> Option<Chat> {
    view.chats.iter().find(|chat| chat.id == *id).cloned()
}

/// Two in a private chat, which is open for both.
async fn two(anna: &Device, bjorn: &Device) -> ChatId {
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    let id = anna.open().await.id.clone();
    bjorn.accept().await;
    anna.joined(2).await;
    bjorn.joined(2).await;
    id
}

#[tokio::test(flavor = "multi_thread")]
async fn chats_are_kept_in_order_on_all_devices() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    let id = two(&anna, &bjorn).await;
    let phone = Device::sign_in("anna", &servers).await;
    let is = async |device: &Device, what: &str, is: &dyn Fn(&Chat) -> bool| {
        device.until(what, |view| chat(view, &id).filter(|chat| is(chat))).await
    };

    anna.chat.ask(Ask::Pin(id.clone(), true));
    is(&phone, "a pinned chat", &|chat| chat.pinned && !chat.archived).await;
    // It is in one place or the other.
    phone.chat.ask(Ask::Archive(id.clone(), true));
    is(&anna, "an archived chat", &|chat| chat.archived && !chat.pinned).await;
    anna.chat.ask(Ask::Archive(id.clone(), false));
    is(&phone, "neither", &|chat| !chat.archived && !chat.pinned).await;

    // For a while, for good, and for a while that ends by itself.
    let now = || SystemTime::UNIX_EPOCH.elapsed().unwrap().as_millis() as Millis;
    let later = now() + 3_600_000;
    anna.chat.ask(Ask::Mute(id.clone(), Mute::Until(later)));
    is(&phone, "a quiet chat", &|chat| chat.muted && chat.muted_until == Some(later)).await;
    phone.chat.ask(Ask::Mute(id.clone(), Mute::Always));
    is(&anna, "a muted chat", &|chat| chat.muted && chat.muted_until.is_none()).await;
    let soon = now() + 4_000;
    anna.chat.ask(Ask::Mute(id.clone(), Mute::Until(soon)));
    is(&phone, "a quiet chat", &|chat| chat.muted_until == Some(soon)).await;
    is(&phone, "one that is heard again", &|chat| !chat.muted).await;
    assert!(now() >= soon);
    is(&anna, "one that is heard again", &|chat| !chat.muted).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_are_marked_and_sent_on() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Device::sign_up("anna", &servers),
        Device::sign_up("bjorn", &servers),
        Device::sign_up("dora", &servers)
    );
    let first = two(&anna, &bjorn).await;
    bjorn.say("The key is under the stone, see https://example.org/map.");
    let (_, stone) = anna.hears("The key is under the stone, see https://example.org/map.").await;
    let name = stone.event.clone().unwrap();

    // For herself.
    let star = |on| Ask::Star { chat: first.clone(), message: name.clone(), on };
    anna.chat.ask(star(true));
    anna.message(said(&stone).unwrap(), |message| message.starred).await;
    anna.chat.ask(Ask::Starred);
    let starred = anna.until("a starred message", |view| view.starred.first().cloned()).await;
    assert_eq!((&*starred.from, &starred.message, &starred.chat), ("bjorn", &name, &first));
    assert!(starred.text.starts_with("The key"));
    anna.chat.ask(star(false));
    anna.until("no star", |view| view.starred.is_empty().then_some(())).await;

    // For both.
    anna.chat.ask(Ask::PinMessage { message: name.clone(), on: true });
    let pins = bjorn
        .until("a pinned message", |view| {
            let pins = view.open.as_ref()?.pins.clone();
            (!pins.is_empty()).then_some(pins)
        })
        .await;
    assert_eq!(pins[0].message, name);
    bjorn.message(said(&stone).unwrap(), |message| message.pinned && !message.starred).await;
    bjorn.until("a line about it", |view| {
        let told = |row: &Row| matches!(&row.what, What::Event { text, .. } if &**text == "anna pinned a message");
        view.open.as_ref()?.lines.iter().any(told).then_some(())
    })
    .await;
    bjorn.chat.ask(Ask::PinMessage { message: name.clone(), on: false });
    anna.until("nothing pinned", |view| view.open.as_ref()?.pins.is_empty().then_some(())).await;

    // A file and words go to somebody who was not there.
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("plan.txt");
    std::fs::write(&path, b"first the roof").unwrap();
    anna.chat.ask(Ask::SendFiles {
        pictures: vec![],
        paths: vec![path],
        caption: Some("The plan".into()),
        reply: None,
    });
    let is_file =
        |message: &Message| matches!(message.body, Body::File(_)) && message.sent == Sent::Yes;
    let (file, _) = anna.until("the file", |view| find(view, is_file)).await;
    anna.chat.ask(Ask::StartPrivate(dora.id()));
    let second = anna.until("the other chat", |view| {
        view.open.as_ref().map(|open| open.id.clone()).filter(|id| *id != first)
    });
    let second = second.await;
    dora.accept().await;
    anna.joined(2).await;
    let to = vec![second.clone()];
    let forward = |line| Ask::In(first.clone(), Box::new(Ask::Forward { line, to: to.clone() }));
    anna.chat.ask(forward(LineId(name.clone())));
    anna.chat.ask(forward(file));
    let (_, got) = dora.hears(said(&stone).unwrap()).await;
    assert!(got.forwarded && !got.mine && &*got.from.name == "anna");
    let (_, got) = dora.until("the file", |view| find(view, is_file)).await;
    let Body::File(got) = &got.body else { unreachable!() };
    assert_eq!((&*got.name, got.caption.as_deref()), ("plan.txt", Some("The plan")));
    let media = got.media.clone();
    dora.chat.ask(Ask::Fetch(media.clone()));
    let bytes = dora
        .until("what is in it", |view| match view.media.get(&media) {
            Some(Media::Ready(bytes)) => Some(bytes.clone()),
            _ => None,
        })
        .await;
    assert_eq!(&*bytes, b"first the roof");

    // All that was sent in a chat is on a page.
    dora.chat.ask(Ask::Shared { more: false });
    let shared = dora
        .until("what was sent", |view| {
            view.shared.clone().filter(|all| all.files.len() == 1 && all.links.len() == 1)
        })
        .await;
    assert_eq!(&*shared.links[0].link, "https://example.org/map");
    assert!(shared.pictures.is_empty() && shared.chat == second);

    // What was changed says what it says now, wherever it is shown.
    anna.chat.ask(Ask::Open(first.clone()));
    anna.hears(said(&stone).unwrap()).await;
    anna.chat.ask(star(true));
    anna.chat.ask(Ask::PinMessage { message: name.clone(), on: true });
    anna.until("it is pinned", |view| view.open.as_ref()?.pins.first().map(drop)).await;
    let (line, _) = bjorn.hears(said(&stone).unwrap()).await;
    let text = "The key is with me, see https://example.org/house.".to_owned();
    bjorn.chat.ask(Ask::Edit { line, text });
    anna.until("the new words where it is pinned", |view| {
        view.open.as_ref()?.pins[0].text.contains("with me").then_some(())
    })
    .await;
    anna.chat.ask(Ask::Starred);
    anna.until("the new words where it is starred", |view| {
        view.starred.first()?.text.contains("with me").then_some(())
    })
    .await;
    anna.chat.ask(Ask::Shared { more: false });
    let shared = anna.until("the links", |view| {
        view.shared.clone().filter(|all| all.chat == first && !all.links.is_empty())
    });
    let links = shared.await.links.clone();
    assert_eq!((links.len(), &*links[0].link), (1, "https://example.org/house"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_says_what_it_is_and_who_decides() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Device::sign_up("anna", &servers),
        Device::sign_up("bjorn", &servers),
        Device::sign_up("dora", &servers)
    );
    let who = vec![bjorn.id(), dora.id()];
    anna.chat.ask(Ask::StartGroup { name: "Choir".into(), who });
    anna.open().await;
    tokio::join!(bjorn.accept(), dora.accept());
    anna.joined(3).await;
    anna.chat.ask(Ask::Describe("We sing on Tuesdays".into()));
    let picture = concat!(env!("CARGO_MANIFEST_DIR"), "/../app/icon/icon.png");
    anna.chat.ask(Ask::Picture(picture.into()));
    let open = bjorn
        .until("the description and the picture", |view| {
            let open = view.open.clone()?;
            (&*open.about == "We sing on Tuesdays" && open.picture.is_some()).then_some(open)
        })
        .await;
    assert!(!open.may.describe && !open.may.picture && !open.may.remove);
    assert!(open.members.iter().all(|member| !member.may_admin));

    let member = |view: &View, who: &PersonId| {
        let open = view.open.as_ref()?;
        open.members.iter().find(|member| member.person.id == *who).cloned()
    };
    // Alone she cannot give it up.
    let me = member(&anna.chat.view(), &anna.id()).unwrap();
    assert!(me.admin && !me.may_admin);
    assert!(member(&anna.chat.view(), &bjorn.id()).unwrap().may_admin);
    anna.chat.ask(Ask::Admin(bjorn.id(), true));
    bjorn
        .until("being an admin", |view| {
            let open = view.open.as_ref()?;
            (member(view, &bjorn.id())?.admin && open.may.describe && open.may.pin).then_some(())
        })
        .await;
    bjorn.chat.ask(Ask::Admin(dora.id(), true));
    dora.until("another admin", |view| member(view, &dora.id())?.admin.then_some(())).await;
    dora.until("that she may give it up", |view| member(view, &dora.id())?.may_admin.then_some(()))
        .await;
    dora.chat.ask(Ask::Admin(dora.id(), false));
    anna.until("one less", |view| (!member(view, &dora.id())?.admin).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_heard_from_somebody_who_is_blocked() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Device::sign_up("anna", &servers),
        Device::sign_up("bjorn", &servers),
        Device::sign_up("dora", &servers)
    );
    let who = vec![bjorn.id(), dora.id()];
    anna.chat.ask(Ask::StartGroup { name: "Choir".into(), who });
    anna.open().await;
    tokio::join!(bjorn.accept(), dora.accept());
    anna.joined(3).await;
    bjorn.joined(3).await;
    dora.joined(3).await;
    bjorn.say("Something nasty");
    let (_, nasty) = anna.hears("Something nasty").await;

    let report = |message, why: &str| Ask::Report { who: bjorn.id(), message, why: why.into() };
    anna.chat.ask(report(nasty.event.clone(), "He is rude"));
    anna.until("a report", |view| (view.reported == 1).then_some(())).await;
    anna.chat.ask(report(None, "He is always rude"));
    anna.until("another report", |view| (view.reported == 2).then_some(())).await;

    anna.chat.ask(Ask::Block(bjorn.id(), true));
    anna.until("who is blocked", |view| (view.blocked.first()?.id == bjorn.id()).then_some(()))
        .await;
    anna.until("nothing nasty", |view| {
        let there = find(view, |message| said(message) == Some("Something nasty"));
        (view.open.is_some() && there.is_none()).then_some(())
    })
    .await;
    bjorn.say("More of it");
    dora.hears("More of it").await;
    // He cannot get at her in another chat either, and is not told why.
    bjorn.chat.ask(Ask::StartPrivate(anna.id()));
    bjorn
        .until("a chat of two", |view| {
            view.open.as_ref().filter(|open| open.kind == Kind::Private).map(drop)
        })
        .await;
    dora.say("Never mind him");
    anna.hears("Never mind him").await;
    let view = anna.chat.view();
    assert!(find(&view, |message| said(message) == Some("More of it")).is_none());
    assert_eq!(view.chats.len(), 1, "an invitation from somebody who is blocked");
    assert_eq!(view.trouble, None);

    anna.chat.ask(Ask::Block(bjorn.id(), false));
    anna.until("nobody blocked", |view| view.blocked.is_empty().then_some(())).await;
    anna.hears("More of it").await;

    // One right after the other.
    anna.chat.ask(Ask::Block(bjorn.id(), true));
    anna.chat.ask(Ask::Block(dora.id(), true));
    anna.until("both blocked", |view| (view.blocked.len() == 2).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_is_gone_for_good() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    two(&anna, &bjorn).await;
    anna.say("Goodbye");
    bjorn.hears("Goodbye").await;

    anna.chat.ask(Ask::DeleteAccount { password: "a guess".into() });
    let why = anna.until("a refusal", |view| view.trouble.clone()).await;
    assert_eq!(&*why, "The password is wrong");
    anna.say("Still here");
    bjorn.hears("Still here").await;

    let left = |device: &Device| std::fs::read_dir(device.store()).unwrap().count();
    assert_eq!(left(&anna), 1);
    anna.chat.ask(Ask::DeleteAccount { password: PASSWORD.into() });
    let out = |view: &View| match &view.stage {
        Stage::SignedOut { busy: false, why } => Some(why.clone()),
        _ => None,
    };
    assert_eq!(anna.until("being out", out).await, None);
    assert_eq!(left(&anna), 0);
    bjorn.joined(1).await;
    bjorn.hears("Goodbye").await;

    anna.chat.ask(Ask::SignIn {
        server: servers.chat.clone(),
        name: "anna".into(),
        password: PASSWORD.into(),
    });
    let why = anna.until("no way back", |view| out(view)?).await;
    let _: Arc<str> = why;
    tokio::time::sleep(Duration::ZERO).await;
}
