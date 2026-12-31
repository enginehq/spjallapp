//! What must not get lost: files, long chats, and messages written while the
//! app was closed or the server away.

mod together;

use spjallapp_model::*;
use together::{Device, find, said, servers};

async fn a_chat(servers: &spjallapp_servers::Servers) -> (Device, Device, ChatId) {
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", servers), Device::sign_up("bjorn", servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    anna.open().await;
    let id = bjorn.accept().await;
    anna.joined(2).await;
    (anna, bjorn, id)
}

fn is_file(name: &str) -> impl Fn(&Message) -> bool {
    move |message| matches!(&message.body, Body::File(file) if &*file.name == name)
}

/// The smallest PNG there is, one pixel.
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 13, b'I', b'D', b'A', b'T',
    0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0, 5, 0, 1, 0xFF, 0x56, 0xC7, 0x2F, 0x0D, 0, 0,
    0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
];

/// None of the files in these folders has one of the secrets in it as it is.
fn nowhere(places: impl IntoIterator<Item = std::path::PathBuf>, secrets: &[&[u8]]) {
    let mut folders: Vec<_> = places.into_iter().collect();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let bytes = std::fs::read(&path).unwrap_or_default();
            for secret in secrets {
                let readable = bytes.windows(secret.len()).any(|part| part == *secret);
                assert!(!readable, "{} is readable", path.display());
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn files_and_pictures() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, _) = a_chat(&servers).await;
    let folder = tempfile::tempdir().unwrap();
    let list = folder.path().join("shopping list.txt");
    std::fs::write(&list, "milk, eggs, a ladder").unwrap();
    anna.chat.ask(Ask::SendFiles {
        pictures: vec![],
        paths: vec![list],
        caption: Some("For **Saturday**".into()),
        reply: None,
    });
    let (_, message) = bjorn
        .until("the file", |view| find(view, |message| matches!(message.body, Body::File(_))))
        .await;
    let Body::File(file) = &message.body else { unreachable!() };
    assert_eq!(&*file.name, "shopping list.txt");
    assert_eq!(file.caption.as_deref(), Some("For **Saturday**"));
    assert_eq!(file.bytes, Some(20));
    let to = folder.path().join("saved.txt");
    bjorn.chat.ask(Ask::Save { media: file.media.clone(), to: to.clone() });
    let mut saved = false;
    for _ in 0..100 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        saved = std::fs::read_to_string(&to).is_ok_and(|text| text == "milk, eggs, a ladder");
        if saved {
            break;
        }
    }
    assert!(saved);

    bjorn.chat.ask(Ask::SendFiles {
        pictures: vec![PNG.into()],
        paths: vec![],
        caption: None,
        reply: None,
    });
    let (_, message) = anna
        .until("the picture", |view| find(view, |message| matches!(message.body, Body::Picture(_))))
        .await;
    let Body::Picture(picture) = &message.body else { unreachable!() };
    assert_eq!(picture.size, Some((1, 1)));
    anna.chat.ask(Ask::Fetch(picture.media.clone()));
    let bytes = anna
        .until("its bytes", |view| match view.media.get(&picture.media) {
            Some(Media::Ready(bytes)) => Some(bytes.clone()),
            _ => None,
        })
        .await;
    assert_eq!(&*bytes, PNG);

    // Neither the server nor the disks have it in the clear.
    let secrets = [&b"a ladder"[..], b"Saturday", b"shopping", &PNG[37..60]];
    nowhere([servers.kept(), anna.store(), bjorn.store()], &secrets);
}

/// Asked once, as the window does while the first line stays the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_short_chat_is_known_to_be_whole_when_it_is_opened_again() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    let home = bjorn.close().await;
    anna.say("While you were away");
    anna.hears("While you were away").await;
    let bjorn = Device::open_again("bjorn", home);
    bjorn.chat.ask(Ask::Open(id));
    bjorn.hears("While you were away").await;
    bjorn.chat.ask(Ask::Older);
    bjorn
        .until("the beginning", |view| {
            (view.open.as_ref()?.older == Older::Beginning).then_some(())
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_chat_is_loaded_bit_by_bit() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    bjorn.chat.ask(Ask::Close);
    for n in 0..150 {
        let words = format!("Message {n}");
        anna.say(&words);
        // Not all at once: a busy machine needs more than a minute for that.
        if n % 25 == 24 {
            anna.hears(&words).await;
        }
    }
    bjorn
        .until("the newest", |view| {
            let last = view.chats.first()?.last.as_ref()?;
            (&*last.text == "Message 149").then_some(())
        })
        .await;
    for text in ["Som", "Something half writ"] {
        bjorn.chat.ask(Ask::Draft { chat: id.clone(), text: text.into() });
    }
    // Closed and opened again: the past is on the disk or at the server.
    let bjorn = bjorn.restart().await;
    bjorn.until("the list", |view| view.chats.first().map(|_| ())).await;
    bjorn.chat.ask(Ask::Open(id));
    bjorn.hears("Message 149").await;
    assert_eq!(&*bjorn.open().await.draft, "Something half writ");
    let mut before = 0;
    for _ in 0..20 {
        let open = bjorn
            .until("no loading", |view| {
                let open = view.open.clone()?;
                (open.older != Older::Loading).then_some(open)
            })
            .await;
        if open.older == Older::Beginning {
            break;
        }
        assert!(open.lines.len() >= before);
        before = open.lines.len();
        bjorn.chat.ask(Ask::Older);
        bjorn
            .until("more", |view| {
                let open = view.open.as_ref()?;
                (open.lines.len() > before || open.older == Older::Beginning).then_some(())
            })
            .await;
    }
    let all: Vec<_> = (0..150).map(|n| format!("Message {n}")).collect();
    // That it is the beginning is known a moment before the last lines are there.
    bjorn
        .until("every message once and in order", |view| {
            let open = view.open.as_ref()?;
            let said: Vec<_> = open
                .lines
                .iter()
                .filter_map(|row| match &row.what {
                    What::Message(message) => said(message),
                    _ => None,
                })
                .collect();
            (open.older == Older::Beginning && said == all).then_some(())
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_goes_away_and_comes_back() {
    let Some(mut servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    anna.say("Before");
    bjorn.hears("Before").await;
    servers.stop_chat();
    anna.until("offline", |view| (view.line == Line::Offline).then_some(())).await;
    anna.say("During");
    anna.message("During", |message| matches!(message.sent, Sent::Sending(_))).await;
    // Even closing the app does not lose it.
    let anna = anna.restart().await;
    anna.until("the list without a server", |view| {
        view.chats.iter().find(|chat| chat.id == id).map(|_| ())
    })
    .await;
    anna.chat.ask(Ask::Open(id));
    anna.message("During", |_| true).await;
    servers.start_chat().unwrap();
    bjorn.hears("During").await;
    anna.hears("During").await;
    bjorn.say("After");
    anna.hears("After").await;
    // Each once, and in this order.
    for device in [&anna, &bjorn] {
        device.hears("After").await;
        let open = device.open().await;
        let all: Vec<_> = open
            .lines
            .iter()
            .filter_map(|row| match &row.what {
                What::Message(message) => said(message).map(ToOwned::to_owned),
                _ => None,
            })
            .collect();
        assert_eq!(all, ["Before", "During", "After"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_written_is_not_lost_when_it_cannot_be_sent() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    let folder = tempfile::tempdir().unwrap();
    let there = folder.path().join("there.txt");
    std::fs::write(&there, "here it is").unwrap();
    let gone = folder.path().join("gone.txt");
    anna.chat.ask(Ask::SendFiles {
        pictures: vec![],
        paths: vec![there.clone(), gone.clone()],
        caption: Some("Both of these".into()),
        reply: None,
    });
    let back = anna.until("what was not sent", |view| view.unsent.first().cloned()).await;
    let (number, back) = back;
    assert_eq!(back.chat, id);
    assert_eq!(back.files, [there, gone]);
    assert_eq!(back.text.as_deref(), Some("Both of these"));

    // Neither closing the app nor leaving the chat makes it go away. What was half written and then
    // removed does not come back.
    for text in ["Never mind", ""] {
        anna.chat.ask(Ask::Draft { chat: id.clone(), text: text.into() });
    }
    let picture =
        Ask::SendFiles { pictures: vec![PNG.into()], paths: vec![], caption: None, reply: None };
    let elsewhere: ChatId = "!gone:spjallapp.test".into();
    anna.chat.ask(Ask::In(elsewhere.clone(), Box::new(picture)));
    anna.until("both", |view| (view.unsent.len() == 2).then_some(())).await;
    let half = Ask::Draft { chat: elsewhere.clone(), text: "Half a word".into() };
    anna.chat.ask(half);
    anna.chat.ask(Ask::Draft { chat: id.clone(), text: "Half a sentence".into() });
    anna.chat.ask(Ask::Draft { chat: id.clone(), text: "".into() });
    let anna = anna.restart().await;
    let secrets = [&b"Both of these"[..], b"gone.txt", id.0.as_bytes(), b"Half a", &PNG[37..60]];
    nowhere([anna.store()], &secrets);
    let all = anna
        .until("both again", |view| (view.unsent.len() == 2).then(|| view.unsent.clone()))
        .await;
    assert_eq!(all[0], (number, back.clone()));
    assert_eq!((&all[1].1.chat, &*all[1].1.pictures[0].bytes), (&elsewhere, PNG));
    anna.chat.ask(Ask::Drop(all[1].0));
    anna.until("one left", |view| (view.unsent.len() == 1).then_some(())).await;
    anna.until("the list", |view| view.chats.first().map(|_| ())).await;
    anna.chat.ask(Ask::Leave(id.clone()));
    anna.until("why not", |view| view.trouble.as_ref()?.contains("not been sent").then_some(()))
        .await;
    assert!(anna.chat.view().chats.iter().any(|chat| chat.id == id));
    anna.chat.ask(Ask::Open(id.clone()));
    assert_eq!(&*anna.open().await.draft, "");

    // Trying again does not help until the file is there.
    anna.chat.ask(Ask::Resend(number));
    let (number, _) = anna
        .until("the same once more", |view| {
            view.unsent.first().filter(|(other, _)| *other != number).cloned()
        })
        .await;
    std::fs::write(&back.files[1], "and this").unwrap();
    anna.chat.ask(Ask::Resend(number));
    anna.until("nothing left of it", |view| view.unsent.is_empty().then_some(())).await;
    bjorn.until("both files", |view| find(view, is_file("gone.txt"))).await;
    let anna = anna.restart().await;
    anna.until("the list", |view| view.chats.first().map(|_| ())).await;
    assert!(anna.chat.view().unsent.is_empty());
    anna.chat.ask(Ask::Open(id.clone()));
    anna.open().await;

    // A message is known by its name in a chat that was closed since, and what was asked for in a
    // chat happens there although another one is open by then.
    anna.say("Dinner at six");
    let (_, dinner) = bjorn.hears("Dinner at six").await;
    let name = dinner.event.clone().unwrap();
    anna.hears("Dinner at six").await;
    anna.chat.ask(Ask::Close);
    anna.until("no chat", |view| view.open.is_none().then_some(())).await;
    anna.chat.ask(Ask::Open(id.clone()));
    anna.hears("Dinner at six").await;
    anna.chat.ask(Ask::StartGroup { name: "Others".into(), who: vec![] });
    anna.until("the group", |view| (view.open.as_ref()?.id != id).then_some(())).await;
    let line = LineId(name);
    for ask in [
        Ask::Edit { line: line.clone(), text: "Dinner at seven".into() },
        Ask::Say { text: "Bring bread".into(), reply: Some(line) },
    ] {
        anna.chat.ask(Ask::In(id.clone(), Box::new(ask)));
    }
    bjorn.hears("Dinner at seven").await;
    let (_, bread) = bjorn.hears("Bring bread").await;
    assert_eq!(&*bread.reply.as_ref().unwrap().text, "Dinner at seven");
    // Of what could not be sent as a whole, no part had come before.
    let files = |message: &Message| matches!(message.body, Body::File(_));
    let view = bjorn.chat.view();
    let lines = view.open.as_ref().unwrap().lines.iter();
    let sent = lines.filter(|row| matches!(&row.what, What::Message(m) if files(m)));
    assert_eq!(sent.count(), 2);

    // Whoever leaves waits for what is on its way, and it may come back only then.
    let gone = folder.path().join("never there.txt");
    let files = Ask::SendFiles {
        pictures: vec![],
        paths: vec![gone],
        caption: Some("Last one".into()),
        reply: None,
    };
    anna.chat.ask(Ask::In(id.clone(), Box::new(files)));
    anna.chat.ask(Ask::Leave(id.clone()));
    anna.until("why not", |view| view.trouble.as_ref()?.contains("not been sent").then_some(()))
        .await;
    let view = anna.chat.view();
    assert_eq!(view.unsent.len(), 1);
    assert!(view.chats.iter().any(|chat| chat.id == id));
    anna.chat.ask(Ask::Drop(view.unsent[0].0));
    anna.chat.ask(Ask::Leave(id.clone()));
    anna.until("one chat less", |view| {
        (!view.chats.iter().any(|chat| chat.id == id)).then_some(())
    })
    .await;

    anna.chat.ask(Ask::Open("!nowhere:spjallapp.test".into()));
    anna.until("no such chat", |view| view.not_opened.clone()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn several_pictures_are_one_message() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, _) = a_chat(&servers).await;
    let folder = tempfile::tempdir().unwrap();
    // Told apart by what comes after the picture, which nobody looks at.
    let picture = |n: u8| [PNG, &[n; 9]].concat();
    let mut paths = vec![folder.path().join("plan.txt")];
    std::fs::write(&paths[0], "first the roof").unwrap();
    for n in 2..5 {
        paths.push(folder.path().join(format!("{n}.png")));
        std::fs::write(paths.last().unwrap(), picture(n)).unwrap();
    }
    anna.chat.ask(Ask::SendFiles {
        pictures: vec![picture(0), picture(1)],
        paths,
        caption: Some("The **house**, see https://example.org/house".into()),
        reply: None,
    });
    let is_album = |message: &Message| matches!(message.body, Body::Album(_));
    let (line, message) = bjorn.until("them", |view| find(view, is_album)).await;
    let Body::Album(album) = &message.body else { unreachable!() };
    assert_eq!(album.caption.as_deref(), Some("The **house**, see https://example.org/house"));
    let names: Vec<_> = message.body.files().map(|one| &*one.file().unwrap().name).collect();
    assert_eq!(names, ["picture.png", "picture.png", "2.png", "3.png", "4.png"]);
    for (n, one) in message.body.files().enumerate() {
        let Body::Picture(file) = one else { panic!("not a picture") };
        assert_eq!(file.size, Some((1, 1)));
        bjorn.chat.ask(Ask::Fetch(file.media.clone()));
        let there = bjorn.until("its bytes", |view| match view.media.get(&file.media) {
            Some(Media::Ready(bytes)) => Some(bytes.clone()),
            _ => None,
        });
        assert_eq!(*there.await, *picture(n as u8));
    }
    // What cannot be shown is a message of its own, after them and without the words.
    let (_, plan) = bjorn.until("the file", |view| find(view, is_file("plan.txt"))).await;
    assert_eq!(plan.body.caption(), None);

    // All of them are on the page of what was sent, in their order, and it is one line of the list.
    bjorn.chat.ask(Ask::Shared { more: false });
    let shared = bjorn.until("what was sent", |view| {
        view.shared.clone().filter(|all| all.files.len() == 1 && all.links.len() == 1)
    });
    let shared = shared.await;
    let sent: Vec<_> = shared.pictures.iter().map(|one| one.body.clone()).collect();
    assert_eq!(sent, album.all);

    // They go on together, and the words can be changed.
    let (anna_line, _) =
        anna.until("sent", |view| find(view, |m| is_album(m) && m.sent == Sent::Yes)).await;
    anna.chat.ask(Ask::Edit { line: anna_line, text: "The barn".into() });
    bjorn
        .until("the new words", |view| {
            find(view, |m| {
                is_album(m) && m.body.caption().is_some_and(|words| **words == *"The barn")
            })
        })
        .await;
    let id = bjorn.open().await.id.clone();
    bjorn.chat.ask(Ask::Forward { line, to: vec![id] });
    let forwarded = |m: &Message| is_album(m) && m.forwarded;
    let (_, again) = anna.until("the same once more", |view| find(view, forwarded)).await;
    assert_eq!(again.body.files().count(), 5);

    // Without words it says how many there are.
    let pictures = vec![picture(0), picture(1)];
    anna.chat.ask(Ask::SendFiles { pictures, paths: vec![], caption: None, reply: None });
    bjorn
        .until("it in the list", |view| {
            let last = view.chats.first()?.last.as_ref()?;
            (&*last.text == "2 photos").then_some(())
        })
        .await;
    let secrets = [&b"The barn"[..], b"2.png", &PNG[37..60]];
    nowhere([servers.kept(), anna.store(), bjorn.store()], &secrets);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_lost_or_there_twice_when_the_app_just_ends() {
    let Some(servers) = servers() else { return };
    let servers = std::sync::Arc::new(servers);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let addresses = servers.clone();
    let there = runtime.spawn(async move { a_chat(&addresses).await });
    let (anna, bjorn, id) = there.await.unwrap();
    // Every other one has to wait for a file, and the pictures are all called the same.
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("large.bin");
    std::fs::write(&file, vec![7; 2_000_000]).unwrap();
    let words = |n: usize| format!("Number {n}.");
    for n in 0..20 {
        let ask = match n % 4 {
            0 => Ask::Say { text: words(n), reply: None },
            // One, or two together.
            1 => Ask::SendFiles {
                pictures: vec![PNG.into(); 1 + n / 4 % 2],
                paths: vec![],
                caption: Some(words(n)),
                reply: None,
            },
            2 => Ask::Say { text: format!("/me {}", words(n)), reply: None },
            _ => Ask::SendFiles {
                pictures: vec![],
                paths: vec![file.clone()],
                caption: Some(words(n)),
                reply: None,
            },
        };
        anna.chat.ask(Ask::In(id.clone(), Box::new(ask)));
    }
    // Time to write them down, but not to send them.
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    drop(bjorn);
    let whole = |view: &View| {
        let there = |n: &usize| {
            let words = words(*n);
            let said = |message: &Message| match &message.body {
                Body::Text(text) | Body::Emote(text) => **text == *words,
                body => body.caption().is_some_and(|caption| **caption == *words),
            };
            let lines = view.open.as_ref().map_or(&[][..], |open| &open.lines);
            let lines = lines.iter().filter(|row| matches!(&row.what, What::Message(m) if said(m)));
            let is = |text: &str| text.strip_prefix("/me ").unwrap_or(text) == words;
            let beside =
                view.unsent.iter().filter(|(_, what)| what.text.as_deref().is_some_and(is));
            lines.count() + beside.count()
        };
        let there: Vec<_> = (0..20).map(|n| there(&n)).collect();
        // A busy machine may not have got to the last ones, but there is no hole before those.
        let first = there.iter().position(|times| *times == 0).unwrap_or(there.len());
        // Nor is anything there twice, but for a moment what the server got just before the end.
        let once = there[..first].iter().all(|times| *times == 1);
        (first > 0 && once && there[first..].iter().all(|times| *times == 0)).then_some(first)
    };
    let what = "what was written down, in the chat or beside it";
    let anna = anna.crash(runtime);
    anna.until("online", |view| (view.line == Line::Online).then_some(())).await;
    anna.chat.ask(Ask::Open(id.clone()));
    let before = anna.until(what, whole).await;
    // It was settled what went and what did not.
    let anna = anna.restart().await;
    anna.until("online", |view| (view.line == Line::Online).then_some(())).await;
    anna.chat.ask(Ask::Open(id));
    assert_eq!(anna.until(what, whole).await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_sent_together_arrives_in_order() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("large.bin");
    std::fs::write(&file, vec![7; 3_000_000]).unwrap();
    let picture =
        Ask::SendFiles { pictures: vec![PNG.into()], paths: vec![], caption: None, reply: None };
    let files = Ask::SendFiles { pictures: vec![], paths: vec![file], caption: None, reply: None };
    let say = |text: &str| Ask::Say { text: text.into(), reply: None };
    let pictures = vec![PNG.into(); 3];
    let album = Ask::SendFiles { pictures, paths: vec![], caption: None, reply: None };
    for ask in [picture, files, album, say("What do you think?"), say("Hello?")] {
        anna.chat.ask(Ask::In(id.clone(), Box::new(ask)));
    }
    // And the app is closed before any of it can have been sent.
    let anna = anna.restart().await;
    anna.until("online", |view| (view.line == Line::Online).then_some(())).await;
    bjorn.hears("Hello?").await;
    let open = bjorn.open().await;
    let kinds: Vec<_> = open
        .lines
        .iter()
        .filter_map(|row| match &row.what {
            What::Message(message) => Some(match &message.body {
                Body::Picture(_) => "picture",
                Body::File(_) => "file",
                Body::Album(album) if album.all.len() == 3 => "album",
                Body::Text(text) => text,
                _ => "something else",
            }),
            _ => None,
        })
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(kinds, ["picture", "file", "album", "What do you think?", "Hello?"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn words_for_a_chat_that_was_left_long_ago_come_back() {
    let Some(servers) = servers() else { return };
    let (anna, _bjorn, id) = a_chat(&servers).await;
    for name in ["One", "Two"] {
        anna.chat.ask(Ask::StartGroup { name: name.into(), who: vec![] });
        anna.until("the group", |view| (&*view.open.as_ref()?.name == name).then_some(())).await;
    }
    let ask = Ask::Say { text: "Too late".into(), reply: None };
    anna.chat.ask(Ask::In(id.clone(), Box::new(ask)));
    let (_, back) = anna.until("what was not sent", |view| view.unsent.first().cloned()).await;
    assert_eq!((back.chat, back.text.as_deref()), (id, Some("Too late")));
}

#[tokio::test(flavor = "multi_thread")]
async fn words_that_wait_come_back_when_somebody_is_removed() {
    let Some(mut servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartGroup { name: "Choir".into(), who: vec![bjorn.id()] });
    anna.open().await;
    let id = bjorn.accept().await;
    anna.joined(2).await;
    let elsewhere = anna.chat.client().borrow().clone().expect("signed in");
    servers.stop_chat();
    bjorn.until("offline", |view| (view.line == Line::Offline).then_some(())).await;
    bjorn.say("I was not done");
    bjorn.say("/me leaves");
    // Pasted, so there is no other copy of it.
    let words = || Some("Look".to_string());
    let pictures = vec![PNG.into(); 2];
    bjorn.chat.ask(Ask::SendFiles { pictures, paths: vec![], caption: words(), reply: None });
    bjorn
        .until("the pictures", |view| {
            let is = |message: &Message| {
                matches!(message.body, Body::Album(_)) && matches!(message.sent, Sent::Sending(_))
            };
            together::find(view, is)
        })
        .await;
    let home = bjorn.close().await;
    servers.start_chat().unwrap();
    // On the server only: Bjorn hears of it when his app is there again.
    let room = matrix_sdk::ruma::RoomId::parse(&*id.0).unwrap();
    let who = matrix_sdk::ruma::UserId::parse("@bjorn:spjallapp.test").unwrap();
    let removed = async || elsewhere.get_room(&room).unwrap().kick_user(&who, None).await;
    while removed().await.is_err() {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let bjorn = Device::open_again("bjorn", home);
    bjorn.until("online", |view| (view.line == Line::Online).then_some(())).await;
    // Whoever signs out is told, also when it is not known yet that he was removed, and it is there again after a restart too.
    bjorn.chat.ask(Ask::SignOut { anyway: false, told: Backup::Off });
    bjorn.until("a warning", |view| (view.safety.behind == 1).then_some(())).await;
    let back = |view: &View| (view.unsent.len() == 3).then(|| view.unsent.clone());
    let all = bjorn.until("all of it", back).await;
    let texts: Vec<_> = all.iter().filter_map(|(_, what)| what.text.clone()).collect();
    assert_eq!(texts, ["I was not done", "/me leaves", "Look"]);
    assert_eq!(all[2].1.pictures.len(), 2);
    assert!(all[2].1.pictures.iter().all(|it| it.bytes == PNG && it.name == "picture.png"));
    let bjorn = bjorn.restart().await;
    assert_eq!(bjorn.until("all of it again", back).await, all);
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_goes_on_when_the_app_was_closed_too_soon() {
    let Some(servers) = servers() else { return };
    let servers = std::sync::Arc::new(servers);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let addresses = servers.clone();
    let anna = runtime.spawn(async move { Device::sign_up("anna", &addresses).await });
    let anna = anna.await.unwrap();
    let other = Device::sign_in("anna", &servers).await;
    let kept = || std::fs::read_dir(anna.store()).unwrap().count();
    assert_eq!(kept(), 1);
    // It ends while it leaves its calls, which is after it has been settled that it goes.
    let (begun, begins) = tokio::sync::oneshot::channel();
    let begun = std::sync::Mutex::new(Some(begun));
    anna.chat.before_sign_out(move || {
        let _ = begun.lock().unwrap().take().unwrap().send(());
        Box::pin(std::future::pending())
    });
    anna.chat.ask(Ask::SignOut { anyway: false, told: Backup::Off });
    begins.await.unwrap();
    let anna = anna.crash(runtime);
    anna.until("signed out", |view| {
        matches!(view.stage, Stage::SignedOut { busy: false, .. }).then_some(())
    })
    .await;
    assert_eq!(std::fs::read_dir(anna.store()).unwrap().count(), 0);
    // The server does not know it any more either.
    other.chat.ask(Ask::MyDevices);
    other.until("one device", |view| (view.safety.devices.len() == 1).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn files_from_while_the_server_was_away_are_not_lost_by_closing() {
    let Some(mut servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    servers.stop_chat();
    // Started without a server, it does not know how big a file may be.
    let anna = anna.restart().await;
    anna.until("the list without a server", |view| {
        view.chats.iter().find(|chat| chat.id == id).map(|_| ())
    })
    .await;
    anna.chat.ask(Ask::Open(id));
    anna.open().await;
    // And now whoever asks it something waits for an answer that does not come.
    let address = servers.chat.strip_prefix("http://").unwrap();
    let silence = std::net::TcpListener::bind(address).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..4)
        .map(|n| {
            let path = folder.path().join(format!("{n}.txt"));
            std::fs::write(&path, format!("number {n}")).unwrap();
            path
        })
        .collect();
    anna.chat.ask(Ask::SendFiles { pictures: vec![], paths, caption: None, reply: None });
    anna.say("That was all");
    // Closed at once.
    let anna = anna.restart().await;
    drop(silence);
    servers.start_chat().unwrap();
    anna.until("online", |view| (view.line == Line::Online).then_some(())).await;
    bjorn.hears("That was all").await;
    let open = bjorn.open().await;
    let files = open.lines.iter().filter_map(|row| match &row.what {
        What::Message(message) => match &message.body {
            Body::File(file) => Some(file.name.to_string()),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(files.collect::<Vec<_>>(), ["0.txt", "1.txt", "2.txt", "3.txt"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_that_was_spoilt_on_the_disk_is_fetched_again() {
    use matrix_sdk_base::media::store::IgnoreMediaRetentionPolicy;
    use spjallapp_chat::matrix_sdk::media::{MediaFormat, MediaRequestParameters};
    use spjallapp_chat::matrix_sdk::ruma::OwnedMxcUri;
    use spjallapp_chat::matrix_sdk::ruma::events::room::MediaSource;

    let Some(servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("anna.png");
    std::fs::write(&file, PNG).unwrap();
    anna.chat.ask(Ask::MyPicture(file));
    let id = anna
        .until("her picture", |view| match &view.stage {
            Stage::Ready { me, .. } => me.picture.clone(),
            _ => None,
        })
        .await;
    let request = MediaRequestParameters {
        source: MediaSource::Plain(OwnedMxcUri::from(&*id.0)),
        format: MediaFormat::File,
    };
    let client = anna.chat.client().borrow().clone().unwrap();
    let spoilt = b"not a picture".to_vec();
    let store = client.media_store().lock().await.unwrap();
    store
        .add_media_content(&request, spoilt.clone(), IgnoreMediaRetentionPolicy::No)
        .await
        .unwrap();
    drop(store);
    let is = |wanted: &'static [u8]| {
        let id = id.clone();
        move |view: &View| match view.media.get(&id) {
            Some(Media::Ready(bytes)) if &**bytes == wanted => Some(()),
            _ => None,
        }
    };
    anna.chat.ask(Ask::Fetch(id.clone()));
    anna.until("what is on the disk", is(b"not a picture")).await;
    // The window cannot read that, and asks once more.
    anna.chat.ask(Ask::FetchAgain(id.clone()));
    anna.until("the picture", is(PNG)).await;
    let kept = client.media().get_media_content(&request, true).await.unwrap();
    assert_eq!(kept, PNG);
}
