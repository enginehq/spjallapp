//! Two or three people on one server, as they would use it.

mod together;

use spjallapp_model::*;
use together::{Device, find, servers};

#[tokio::test(flavor = "multi_thread")]
async fn a_private_chat_from_the_first_word_to_the_last() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));

    // Anna finds Bjorn and writes to him.
    anna.chat.ask(Ask::FindPeople("bjo".into()));
    let found = anna.until("Bjorn", |view| view.found.people.first().cloned()).await;
    assert_eq!(found.id, bjorn.id());
    anna.chat.ask(Ask::StartPrivate(found.id));
    let open = anna.open().await;
    assert!(open.encrypted);
    assert_eq!(open.kind, Kind::Private);
    anna.say("Hello Bjorn! **Coffee**?");

    // He is asked first, and then can read what was said before he came.
    bjorn.accept().await;
    let (line, hello) = bjorn.hears("Hello Bjorn! **Coffee**?").await;
    assert!(!hello.mine);
    assert_eq!(hello.doubt, None);
    assert_eq!(&*hello.from.name, "anna");

    // He answers that message, and reacts to it.
    bjorn.chat.ask(Ask::Say { text: "Yes, at three".into(), reply: Some(line.clone()) });
    bjorn.chat.ask(Ask::React { line, key: "☕".into() });
    let (_, answer) = anna.hears("Yes, at three").await;
    let quote = answer.reply.clone().expect("an answer");
    assert_eq!(&*quote.text, "Hello Bjorn! **Coffee**?");
    let (hello, _) =
        anna.message("Hello Bjorn! **Coffee**?", |message| message.reactions.len() == 1).await;
    assert_eq!(quote.line.as_ref(), Some(&hello));

    // Anna changes her mind about the words.
    anna.chat.ask(Ask::Edit { line: hello, text: "Hello Bjorn! Tea?".into() });
    let (_, edited) = bjorn.hears("Hello Bjorn! Tea?").await;
    assert!(edited.edited);

    // Bjorn takes his answer back.
    let (line, _) = bjorn.hears("Yes, at three").await;
    bjorn.chat.ask(Ask::Delete(line));
    anna.until("a deleted message", |view| find(view, |message| message.body == Body::Deleted))
        .await;

    // He sees her write, and she sees that he has read.
    anna.chat.ask(Ask::Typing(true));
    bjorn
        .until("Anna writing", |view| (!view.open.as_ref()?.typing.is_empty()).then_some(()))
        .await;
    anna.say("See you");
    let (line, _) = bjorn.hears("See you").await;
    // One more comes before he has said so, and he has not seen that.
    anna.say("Bring a cup");
    let (next, _) = bjorn.hears("Bring a cup").await;
    bjorn.chat.ask(Ask::Seen(line));
    anna.message("See you", |message| message.seen.len() == 1).await;
    bjorn.chat.ask(Ask::Seen(next));
    anna.message("Bring a cup", |message| message.seen.len() == 1).await;

    // Nobody who runs the server can read any of it.
    let kept = std::fs::read_dir(servers.kept()).unwrap();
    for file in kept {
        let bytes = std::fs::read(file.unwrap().path()).unwrap_or_default();
        for secret in ["Coffee", "at three", "See you"] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_reads_quietly_is_not_told_of_and_not_told() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    anna.open().await;
    let id = bjorn.accept().await;
    anna.joined(2).await;
    let quiet = |on| move |view: &View| (view.reads_quietly == on).then_some(());

    // Not quietly at first: she sees that he has read, and when.
    anna.say("One");
    let (line, _) = bjorn.hears("One").await;
    bjorn.chat.ask(Ask::Seen(line));
    let (_, one) = anna.message("One", |message| !message.read.is_empty()).await;
    assert_eq!(one.read[0].id, bjorn.id());
    assert!(one.seen[0].at.is_some());

    // Then he does not want that any more, on whichever device he reads.
    let phone = Device::sign_in("bjorn", &servers).await;
    bjorn.chat.ask(Ask::ReadQuietly(true));
    bjorn.until("quiet", quiet(true)).await;
    phone.until("quiet there too", quiet(true)).await;
    anna.say("Two");
    let (line, _) = bjorn.hears("Two").await;
    let unread = |n| {
        let id = id.clone();
        move |view: &View| {
            let chat = view.chats.iter().find(|chat| chat.id == id)?;
            (chat.unread == n).then_some(())
        }
    };
    phone.until("one unread", unread(1)).await;
    bjorn.chat.ask(Ask::Seen(line));
    phone.until("none unread", unread(0)).await;
    // By the time she sees him write, she would have heard of that.
    bjorn.chat.ask(Ask::Typing(true));
    anna.until("Bjorn writing", |view| (!view.open.as_ref()?.typing.is_empty()).then_some(()))
        .await;
    let (_, two) = anna.hears("Two").await;
    assert!(two.read.is_empty() && two.seen.is_empty(), "{two:?}");

    // Nor does he see it of her, until he tells again.
    bjorn.say("Three");
    let (line, _) = anna.hears("Three").await;
    // Whoever answers has read.
    anna.message("Two", |message| !message.read.is_empty()).await;
    anna.chat.ask(Ask::Seen(line));
    anna.chat.ask(Ask::Typing(true));
    bjorn
        .until("Anna writing", |view| (!view.open.as_ref()?.typing.is_empty()).then_some(()))
        .await;
    assert!(bjorn.hears("Three").await.1.read.is_empty());
    bjorn.chat.ask(Ask::ReadQuietly(false));
    bjorn.message("Three", |message| !message.read.is_empty()).await;
    phone.until("not quiet there either", quiet(false)).await;
    anna.say("Four");
    let (line, _) = bjorn.hears("Four").await;
    bjorn.chat.ask(Ask::Seen(line));
    anna.message("Four", |message| !message.read.is_empty()).await;

    // It is remembered.
    bjorn.chat.ask(Ask::ReadQuietly(true));
    bjorn.until("quiet", quiet(true)).await;
    phone.until("quiet there too", quiet(true)).await;
    let phone = phone.restart().await;
    phone.until("still quiet", quiet(true)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_is_received_before_it_is_read() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    let chat = anna.open().await.id.clone();
    bjorn.accept().await;
    anna.joined(2).await;
    bjorn.chat.ask(Ask::Close);
    // Also from somebody who does not say what is read.
    bjorn.chat.ask(Ask::ReadQuietly(true));
    bjorn.until("quiet", |view| view.reads_quietly.then_some(())).await;

    anna.say("One");
    let (_, one) = anna.message("One", |message| !message.received.is_empty()).await;
    assert_eq!(one.received[0].id, bjorn.id());
    assert!(one.read.is_empty() && one.seen.is_empty());

    // Nothing arrives where the app is closed.
    let home = bjorn.close().await;
    for text in ["Two", "Three"] {
        anna.say(text);
        anna.hears(text).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    for text in ["Two", "Three"] {
        let (_, message) = anna.hears(text).await;
        assert!(message.received.is_empty() && message.read.is_empty());
    }
    // The newest says it for those before it.
    let bjorn = Device::open_again("bjorn", home);
    for text in ["Two", "Three"] {
        let (_, message) = anna.message(text, |message| !message.received.is_empty()).await;
        assert!(message.read.is_empty());
    }

    // It is still known after a while.
    let anna = anna.restart().await;
    anna.chat.ask(Ask::Open(chat));
    anna.message("Three", |message| !message.received.is_empty()).await;
    drop(bjorn);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_says_what_was_not_read_when_it_was_opened() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    anna.open().await;
    let id = bjorn.accept().await;
    anna.joined(2).await;
    anna.say("One");
    let (line, _) = bjorn.hears("One").await;
    bjorn.chat.ask(Ask::Seen(line));
    anna.message("One", |message| !message.read.is_empty()).await;
    bjorn.chat.ask(Ask::Close);
    bjorn.until("no chat", |view| view.open.is_none().then_some(())).await;
    // He knows of his own reading by now, which came back with this.
    anna.say("Two");
    anna.say("Three");
    let last = |text: &'static str| {
        move |view: &View| {
            let last = view.chats.first()?.last.as_ref()?;
            (&*last.text == text).then_some(())
        }
    };
    bjorn.until("the last one", last("Three")).await;
    bjorn.chat.ask(Ask::Open(id.clone()));
    let (two, _) = bjorn.hears("Two").await;
    let unread = |line: &LineId| {
        let line = line.clone();
        move |view: &View| (view.open.as_ref()?.unread.as_ref() == Some(&line)).then_some(())
    };
    bjorn.until("where the new ones begin", unread(&two)).await;
    // That stays where it is while the chat is open: when it goes is for the window to say.
    let (three, _) = bjorn.hears("Three").await;
    bjorn.chat.ask(Ask::Seen(three));
    anna.message("Three", |message| !message.read.is_empty()).await;
    bjorn.until("the same", unread(&two)).await;

    // The next time there is nothing new.
    bjorn.chat.ask(Ask::Close);
    bjorn.until("no chat", |view| view.open.is_none().then_some(())).await;
    bjorn.chat.ask(Ask::Open(id));
    bjorn.hears("Three").await;
    assert_eq!(bjorn.open().await.unread, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_with_comings_and_goings() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Device::sign_up("anna", &servers),
        Device::sign_up("bjorn", &servers),
        Device::sign_up("dora", &servers)
    );
    anna.chat.ask(Ask::StartGroup { name: "Summer house".into(), who: vec![bjorn.id()] });
    let open = anna.open().await;
    assert_eq!(&*open.name, "Summer house");
    assert_eq!(open.kind, Kind::Group);
    assert!(open.encrypted && open.may.invite && open.may.remove && open.may.rename);
    bjorn.accept().await;
    anna.joined(2).await;
    anna.say("Just the two of us");
    bjorn.hears("Just the two of us").await;

    // Dora is added later: she reads what comes, not what was.
    anna.chat.ask(Ask::Invite(dora.id()));
    let id = dora.accept().await;
    anna.joined(3).await;
    // Until his device knows about her it does not send her the key.
    bjorn.joined(3).await;
    bjorn.say("Welcome @dora");
    dora.hears("Welcome @dora").await;
    let view = dora.chat.view();
    assert!(find(&view, |message| together::said(message) == Some("Just the two of us")).is_none());

    // Somebody else's chat shows what is new in it.
    dora.chat.ask(Ask::Close);
    bjorn.say("Are you there, @dora?");
    dora.until("news in the list", |view| {
        let chat = view.chats.iter().find(|chat| chat.id == id)?;
        let last = chat.last.as_ref()?;
        (chat.unread >= 1 && chat.named && &*last.text == "Are you there, @dora?").then_some(())
    })
    .await;

    // Renamed, muted, and one is removed.
    anna.chat.ask(Ask::Rename("Boat house".into()));
    dora.until("the new name", |view| {
        view.chats.iter().find(|chat| &*chat.name == "Boat house")?;
        Some(())
    })
    .await;
    dora.chat.ask(Ask::Mute(id.clone(), Mute::Always));
    dora.until("a muted chat", |view| {
        view.chats.iter().find(|chat| chat.muted)?;
        Some(())
    })
    .await;
    anna.chat.ask(Ask::Remove(bjorn.id()));
    bjorn
        .until("nothing left of the chat", |view| {
            (view.chats.is_empty() && view.open.is_none()).then_some(())
        })
        .await;
    anna.joined(2).await;
    dora.chat.ask(Ask::Open(id.clone()));
    dora.hears("Are you there, @dora?").await;
    dora.chat.ask(Ask::Leave(id.clone()));
    dora.until("an empty list", |view| view.chats.is_empty().then_some(())).await;
    anna.joined(1).await;

    // She regrets it at once.
    anna.chat.ask(Ask::Invite(dora.id()));
    assert_eq!(dora.accept().await, id);
    anna.joined(2).await;
    anna.say("Back again, @dora");
    dora.hears("Back again, @dora").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_asked_for_in_one_chat_happens_there() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartGroup { name: "Elsewhere".into(), who: vec![bjorn.id()] });
    let elsewhere = anna.open().await.id.clone();
    let there = bjorn.accept().await;
    assert_eq!(there, elsewhere);
    anna.joined(2).await;
    anna.say("First of the others");
    anna.hears("First of the others").await;

    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    let here = anna
        .until("the private chat", |view| {
            let open = view.open.as_ref()?;
            (open.id != elsewhere).then(|| open.id.clone())
        })
        .await;
    anna.say("First here");
    let (line, _) = anna.hears("First here").await;

    // She sends some files, changes a word and is gone before any of it is done.
    let folder = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..5)
        .map(|n| {
            let path = folder.path().join(format!("{n}.bin"));
            std::fs::write(&path, vec![n; 300_000]).unwrap();
            path
        })
        .collect();
    anna.chat.ask(Ask::SendFiles {
        pictures: vec![],
        paths,
        caption: None,
        reply: Some(line.clone()),
    });
    anna.chat.ask(Ask::Edit { line: line.clone(), text: "Changed here".into() });
    anna.chat.ask(Ask::Open(elsewhere.clone()));
    let open = |id: &ChatId| {
        let id = id.clone();
        move |view: &View| (view.open.as_ref()?.id == id).then_some(())
    };
    anna.until("the group", open(&elsewhere)).await;
    anna.hears("First of the others").await;
    // A line of the other chat means nothing here.
    anna.chat.ask(Ask::Delete(line));
    anna.until("a complaint", |view| view.trouble.clone()).await;
    anna.say("Second of the others");
    anna.hears("Second of the others").await;

    let files = |view: &View| {
        let lines = &view.open.as_ref()?.lines;
        let files = lines.iter().filter(|row| {
            matches!(&row.what, What::Message(message) if matches!(message.body, Body::File(_)))
        });
        Some(files.count())
    };
    anna.chat.ask(Ask::Open(here.clone()));
    anna.until("the private chat", open(&here)).await;
    anna.hears("Changed here").await;
    anna.until("all the files", |view| (files(view)? == 5).then_some(())).await;
    anna.chat.ask(Ask::Open(elsewhere.clone()));
    anna.until("the group", open(&elsewhere)).await;
    anna.hears("First of the others").await;
    anna.hears("Second of the others").await;
    assert_eq!(anna.until("no files", files).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_chat_that_got_a_third_is_not_the_private_one() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, carl) = tokio::join!(
        Device::sign_up("anna", &servers),
        Device::sign_up("bjorn", &servers),
        Device::sign_up("carl", &servers)
    );
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    let first = anna.open().await.id.clone();
    // Asking the same from the other side is as good as saying yes.
    bjorn.invited().await;
    bjorn.chat.ask(Ask::StartPrivate(anna.id()));
    assert_eq!(bjorn.open().await.id, first);
    anna.joined(2).await;

    anna.chat.ask(Ask::Invite(carl.id()));
    carl.accept().await;
    anna.joined(3).await;
    anna.until("a group", |view| (view.open.as_ref()?.kind == Kind::Group).then_some(())).await;
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    anna.until("another chat", |view| {
        let open = view.open.as_ref()?;
        (open.id != first && open.kind == Kind::Private).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn somebody_who_was_gone_can_come_back() {
    let Some(servers) = servers() else { return };
    let servers = std::sync::Arc::new(servers);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let addresses = servers.clone();
    let dora = runtime.spawn(async move { Device::sign_up("dora", &addresses).await });
    let (anna, dora) = tokio::join!(Device::sign_up("anna", &servers), dora);
    let dora = dora.unwrap();
    anna.chat.ask(Ask::StartGroup { name: "In and out".into(), who: vec![dora.id()] });
    anna.open().await;

    // She declines, and thinks better of it.
    let id = dora.invited().await;
    dora.chat.ask(Ask::Decline(id.clone()));
    let empty = |view: &View| view.chats.is_empty().then_some(());
    dora.until("an empty list", empty).await;
    anna.joined(1).await;
    anna.chat.ask(Ask::Invite(dora.id()));
    assert_eq!(dora.accept().await, id);
    anna.joined(2).await;
    anna.say("There you are");
    dora.hears("There you are").await;

    // She leaves, and the app ends before the chat is gone from the disk.
    dora.chat.ask(Ask::Leave(id.clone()));
    dora.until("an empty list", empty).await;
    let dora = dora.crash(runtime);
    dora.until("online", |view| (view.line == Line::Online).then_some(())).await;
    let client = dora.chat.client().borrow().clone().unwrap();
    for _ in 0..100 {
        if client.rooms().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(client.rooms().is_empty());
    anna.joined(1).await;
    anna.chat.ask(Ask::Invite(dora.id()));
    assert_eq!(dora.accept().await, id);
    anna.joined(2).await;
    anna.say("And again");
    dora.hears("And again").await;
}
