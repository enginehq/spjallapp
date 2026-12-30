//! A view with made-up people and messages, for working on the windows and for
//! pictures of them.

use crate::*;

/// 2026-12-28 09:00 UTC.
const MORNING: Millis = 1_798_448_400_000;
const MINUTE: Millis = 60_000;

fn person(name: &str) -> Person {
    Person {
        id: format!("@{}:example.org", name.to_lowercase()).as_str().into(),
        name: name.into(),
        picture: None,
    }
}

fn message(from: &str, minute: u64, body: Body) -> Message {
    Message {
        from: person(from),
        mine: from == "Anna",
        at: MORNING + minute * MINUTE,
        body,
        reply: None,
        reactions: vec![],
        edited: false,
        sent: Sent::Yes,
        seen: vec![],
        read: Arc::default(),
        received: Arc::default(),
        doubt: None,
        can_edit: from == "Anna",
        can_delete: from == "Anna",
        event: None,
    }
}

fn chat(name: &str, kind: Kind, minute: u64, from: &str, text: &str, unread: u32) -> Chat {
    Chat {
        id: format!("!{}:example.org", name.to_lowercase()).as_str().into(),
        name: name.into(),
        picture: None,
        kind,
        standing: Standing::In,
        unread,
        named: false,
        muted: false,
        last: Some(Last {
            at: MORNING + minute * MINUTE,
            from: Some(from.into()),
            mine: from == "Anna",
            text: text.into(),
        }),
        call: false,
    }
}

/// Anna's window: a group is open, with one of everything in it.
pub fn view() -> View {
    let mut chats = vec![
        chat("Summer house", Kind::Group, 74, "Bjorn", "I can bring the ladder", 2),
        chat("Bjorn", Kind::Private, 61, "Anna", "See you at six", 0),
        chat("Work", Kind::Group, 40, "Dora", "The build is green again", 12),
        chat("Dora", Kind::Private, 12, "Dora", "Sent a picture", 0),
        chat("Choir", Kind::Group, 3, "Einar", "No practice this week", 0),
    ];
    chats[0].named = true;
    chats[2].muted = true;
    chats[1].call = true;
    chats.insert(
        0,
        Chat {
            standing: Standing::Invited { by: Some(person("Freyja")) },
            last: None,
            ..chat("Book club", Kind::Group, 0, "", "", 0)
        },
    );

    let text = |t: &str| Body::Text(t.into());
    let file = |id: &str, name: &str, bytes, size, millis| File {
        media: id.into(),
        name: name.into(),
        caption: None,
        bytes: Some(bytes),
        size,
        millis,
    };
    let mut messages = vec![
        message(
            "Bjorn",
            0,
            text("Good morning! Who is coming to paint the **summer house** this weekend?"),
        ),
        message("Dora", 2, text("Me!")),
        message(
            "Dora",
            2,
            text(
                "I have rollers and two brushes. The weather looks fine on Saturday, less so on Sunday, so I would start early.",
            ),
        ),
        message(
            "Anna",
            5,
            text(
                "I am in. What about the colour?\n\n- white, as now\n- red, like the neighbours\n- `#2E5D50`",
            ),
        ),
        message(
            "Bjorn",
            9,
            Body::Picture(file("house", "house.jpg", 2_400_000, Some((1600, 1067)), None)),
        ),
        message("Einar", 12, text("Red.")),
        message("Einar", 13, Body::File(file("list", "shopping list.pdf", 48_200, None, None))),
        message("Dora", 15, Body::Deleted),
        message("Freyja", 20, Body::Locked("Waiting for the key to this message".into())),
        message("Bjorn", 31, Body::Sound(file("voice", "voice.ogg", 91_000, None, Some(14_000)))),
        message("Anna", 40, text("Then red it is 🎨")),
        message(
            "Bjorn",
            73,
            text("@Anna can you bring the big ladder? See https://example.org/ladders?type=long"),
        ),
        message("Bjorn", 74, text("I can bring the ladder")),
        message("Anna", 75, text("Great, thanks")),
        message("Anna", 76, text("I will bring lunch")),
    ];
    messages[3].seen = [("Bjorn", 6), ("Dora", 11)]
        .map(|(who, minute)| Reader { who: person(who), at: Some(MORNING + minute * MINUTE) })
        .into();
    messages[3].read = Arc::new(["Bjorn", "Dora", "Einar", "Freyja"].map(person).into());
    messages[10].read = Arc::new(["Bjorn", "Dora"].map(person).into());
    messages[5].reply = Some(Quote {
        line: Some("m3".into()),
        from: "Anna".into(),
        text: "I am in. What about the colour?".into(),
    });
    messages[5].reactions = vec![
        Reaction { key: "👍".into(), who: vec!["Bjorn".into(), "Anna".into()], mine: true },
        Reaction { key: "❤️".into(), who: vec!["Dora".into()], mine: false },
    ];
    messages[10].edited = true;
    messages[12].doubt = Some("Sent from a device Bjorn has not confirmed".into());
    messages[13].sent = Sent::Failed("The server could not be reached".into());
    messages[14].sent = Sent::Sending(None);

    let mut lines = vec![
        Row { id: "day".into(), what: What::Day(MORNING) },
        Row {
            id: "made".into(),
            what: What::Event { at: MORNING, text: "Bjorn started the group".into() },
        },
    ];
    for (i, message) in messages.into_iter().enumerate() {
        lines.push(Row {
            id: format!("m{i}").as_str().into(),
            what: What::Message(Arc::new(message)),
        });
    }
    let member =
        |name: &str, trust, admin| Member { person: person(name), invited: false, admin, trust };
    let mut members = vec![
        member("Anna", Trust::Checked, false),
        member("Bjorn", Trust::Checked, true),
        member("Dora", Trust::Unchecked, false),
        member("Einar", Trust::Unchecked, false),
        member("Freyja", Trust::Changed, false),
        member("Gunnar", Trust::Unchecked, false),
    ];
    members[5].invited = true;

    View {
        stage: Stage::Ready { me: person("Anna"), server: "example.org".into() },
        line: super::Line::Online,
        open: Some(Arc::new(OpenChat {
            draft: "".into(),
            id: chats[1].id.clone(),
            name: chats[1].name.clone(),
            picture: None,
            kind: Kind::Group,
            encrypted: true,
            members,
            lines: Arc::new(lines),
            older: Older::Beginning,
            unread: Some("m11".into()),
            reached: None,
            typing: vec!["Dora".into()],
            call: None,
            may: May { invite: true, remove: false, rename: true },
        })),
        chats: Arc::new(chats.clone()),
        safety: Safety {
            device: Device::Trusted,
            backup: Backup::Off,
            devices: Arc::new(vec![
                MyDevice {
                    id: "A".into(),
                    name: "Spjallapp, Mac".into(),
                    this: true,
                    confirmed: true,
                    seen: None,
                },
                MyDevice {
                    id: "B".into(),
                    name: "Spjallapp, iPhone".into(),
                    this: false,
                    confirmed: false,
                    seen: Some(chats[1].last.as_ref().unwrap().at),
                },
            ]),
            ..Safety::default()
        },
        ..View::default()
    }
}
