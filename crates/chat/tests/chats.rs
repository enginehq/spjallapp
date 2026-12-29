//! Two or three people on one server, as they would use it.

mod together;

use spjalla_model::*;
use together::{Device, find, servers};

#[tokio::test(flavor = "multi_thread")]
async fn a_private_chat_from_the_first_word_to_the_last() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) = tokio::join!(
        Device::sign_up("anna", &servers),
        Device::sign_up("bjorn", &servers)
    );

    // Anna finds Bjorn and writes to him.
    anna.chat.ask(Ask::FindPeople("bjo".into()));
    let found = anna
        .until("Bjorn", |view| view.found.people.first().cloned())
        .await;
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
    bjorn.chat.ask(Ask::Say {
        text: "Yes, at three".into(),
        reply: Some(line.clone()),
    });
    bjorn.chat.ask(Ask::React {
        line,
        key: "☕".into(),
    });
    let (_, answer) = anna.hears("Yes, at three").await;
    let quote = answer.reply.clone().expect("an answer");
    assert_eq!(&*quote.text, "Hello Bjorn! **Coffee**?");
    let (hello, _) = anna
        .message("Hello Bjorn! **Coffee**?", |message| {
            message.reactions.len() == 1
        })
        .await;
    assert_eq!(quote.line.as_ref(), Some(&hello));

    // Anna changes her mind about the words.
    anna.chat.ask(Ask::Edit {
        line: hello,
        text: "Hello Bjorn! Tea?".into(),
    });
    let (_, edited) = bjorn.hears("Hello Bjorn! Tea?").await;
    assert!(edited.edited);

    // Bjorn takes his answer back.
    let (line, _) = bjorn.hears("Yes, at three").await;
    bjorn.chat.ask(Ask::Delete(line));
    anna.until("a deleted message", |view| {
        find(view, |message| message.body == Body::Deleted)
    })
    .await;

    // He sees her write, and she sees that he has read.
    anna.chat.ask(Ask::Typing(true));
    bjorn
        .until("Anna writing", |view| {
            (!view.open.as_ref()?.typing.is_empty()).then_some(())
        })
        .await;
    anna.say("See you");
    bjorn.hears("See you").await;
    bjorn.chat.ask(Ask::Seen);
    anna.message("See you", |message| message.seen.len() == 1)
        .await;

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
async fn a_group_with_comings_and_goings() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Device::sign_up("anna", &servers),
        Device::sign_up("bjorn", &servers),
        Device::sign_up("dora", &servers)
    );
    anna.chat.ask(Ask::StartGroup {
        name: "Summer house".into(),
        who: vec![bjorn.id()],
    });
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
    assert!(
        find(&view, |message| together::said(message)
            == Some("Just the two of us"))
        .is_none()
    );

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
    dora.chat.ask(Ask::Mute(id.clone(), true));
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
    dora.chat.ask(Ask::Leave(id));
    dora.until("an empty list", |view| view.chats.is_empty().then_some(()))
        .await;
    anna.joined(1).await;
}
