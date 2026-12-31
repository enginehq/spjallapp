//! Made-up moments, for pictures of the windows and for tests. No server, no people.

use std::sync::{Arc, LazyLock};

use rune::NativeSurface;
use spjallapp_model::*;

use crate::call::{AllDevices, Calls, Current, Device, Devices, MyLink, Ringing, Shows, Tile};
use crate::full::{Full, Out};
use crate::site;
use crate::welcome::{May, Need};
use crate::window::{EmojiFor, LineMenu, Part, Sheet, Window};

/// For `AppSpec::scenes`.
pub const ALL: &[(&str, fn(&mut Window))] = &[
    ("chat", |s| s.set_view(view())),
    ("list", |s| {
        s.set_view(View {
            open: None,
            line: Line::Offline,
            trouble: Some("The picture could not be sent: it is larger than 100 MB.".into()),
            ..view()
        });
    }),
    ("starting", |s| s.set_view(View::default())),
    ("sign-in", |s| s.set_view(signed_out(false, None))),
    ("sign-up", |s| {
        s.set_view(signed_out(false, Some("This invite code has already been used.")));
        s.sign.create = true;
        s.sign.name = rune::TextEdit::new("anna");
        s.sign.password = rune::TextEdit::new("correct horse");
    }),
    ("sign-in-busy", |s| {
        s.set_view(signed_out(true, None));
        s.sign.name = rune::TextEdit::new("anna");
        s.sign.password = rune::TextEdit::new("correct horse");
    }),
    ("details", |s| {
        s.set_view(view());
        s.show_details(true);
    }),
    ("menu", |s| {
        s.set_view(view());
        s.menu = Some(LineMenu { line: "m10".into(), at: None });
    }),
    ("emoji-line", |s| {
        s.set_view(view());
        s.emoji = Some(EmojiFor::Line("m12".into(), None));
    }),
    ("new", |s| s.set_view(read())),
    ("private", |s| s.set_view(private())),
    ("ticks", |s| s.set_view(mine())),
    ("private-menu", |s| {
        s.set_view(private());
        s.menu = Some(LineMenu { line: "p1".into(), at: None });
    }),
    ("emoji", |s| {
        s.set_view(view());
        s.emoji = Some(EmojiFor::Draft);
    }),
    ("reply", |s| {
        s.set_view(view());
        s.start_reply(&"m4".into());
        s.attach(&["/tmp/drawing of the porch.pdf".into(), "/tmp/colours.png".into()]);
        s.draft_mut().text = rune::TextEdit::new(
            "Looks good to me.\nHere is what I had in mind, with the porch and both of the windows on the south side.",
        );
    }),
    ("edit", |s| {
        s.set_view(view());
        s.start_edit(&"m10".into());
    }),
    ("new-group", |s| {
        s.set_view(View { found: found("d"), ..view() });
        s.show(Sheet::NewChat { group: true });
        s.form.find = rune::TextEdit::new("d");
        s.form.name = rune::TextEdit::new("Hiking");
        s.form.who = found("d").people[..1].to_vec();
    }),
    ("search", |s| {
        let mut view = view();
        let newest =
            view.chats.iter().filter_map(|chat| Some(chat.last.as_ref()?.at)).max().unwrap();
        let hit = |chat: usize, from: &str, mine, days: u64, text: &str| Hit {
            chat: view.chats[chat].id.clone(),
            message: format!("${chat}{days}").into(),
            from: from.into(),
            mine,
            at: newest - days * 86_400_000,
            text: text.into(),
        };
        let messages = vec![
            hit(
                0,
                "Dora",
                false,
                2,
                "The path over the ridge is open again, so let us hike there on Saturday",
            ),
            hit(1, "", true, 9, "Shall we go hiking?"),
            hit(0, "Bjorn", false, 40, "Hike or swim?"),
        ];
        view.said = Arc::new(Said { words: "hik".into(), messages });
        s.set_view(view);
        s.filter = rune::TextEdit::new("hik");
    }),
    ("new-chat", |s| {
        s.set_view(view());
        s.show(Sheet::NewChat { group: false });
    }),
    ("settings", |s| {
        s.set_view(view());
        s.show(Sheet::Settings);
    }),
    ("settings-chats", |s| {
        s.set_view(everything());
        s.show_part(Part::Chats);
    }),
    ("settings-notices", |s| {
        s.set_view(view());
        s.show_part(Part::Notices);
    }),
    ("settings-about", |s| {
        *s = std::mem::replace(s, Window::new(|_| ())).on_update(|| ());
        s.set_view(view());
        s.show_part(Part::About);
    }),
    ("settings-privacy", |s| {
        let after = Some(std::time::Duration::from_secs(60));
        *s = std::mem::replace(s, Window::new(|_| ())).on_lock(after, |_| true, || ());
        s.unlock();
        s.knows_me(true);
        s.set_view(everything());
        s.show_part(Part::Privacy);
    }),
    ("settings-devices", |s| {
        s.set_view(view());
        s.show_part(Part::Devices);
    }),
    ("settings-calls", |s| {
        s.set_view(view());
        s.set_needs(needs([May::Yes; 3]), false);
        s.show_part(Part::Calls);
    }),
    ("welcome", |s| {
        s.set_view(view());
        s.set_needs(needs([May::Yes, May::Unasked, May::No]), true);
    }),
    ("welcome-all", |s| {
        s.set_view(view());
        s.set_needs(needs([May::Yes; 3]), true);
    }),
    ("confirm", |s| s.set_view(unconfirmed(false))),
    ("confirm-alone", |s| s.set_view(unconfirmed(true))),
    ("unconfirmed", |s| {
        s.set_view(unconfirmed(true));
        s.hide();
    }),
    ("unconfirmed-list", |s| {
        s.set_view(View { open: None, ..unconfirmed(true) });
        s.hide();
    }),
    ("call-first-accept", |s| {
        s.set_view(view());
        let who = people()[1].clone();
        s.show(Sheet::Changed(who));
    }),
    ("sign-out", |s| {
        s.set_view(view());
        s.show(Sheet::SignOut);
    }),
    ("sign-out-behind", |s| {
        let mut behind = view();
        behind.safety.behind = 1;
        s.set_view(view());
        s.set_view(behind);
    }),
    ("remove-device", |s| {
        s.set_view(view());
        let device = s.view.safety.devices[1].clone();
        s.show(Sheet::RemoveDevice(device));
    }),
    ("start-over", |s| {
        s.set_view(view());
        s.show(Sheet::StartOver);
    }),
    ("change-password", |s| {
        s.set_view(view());
        s.show(Sheet::ChangePassword);
    }),
    ("delete", |s| {
        s.set_view(view());
        s.show(Sheet::Delete("m10".into()));
    }),
    ("new-key", |s| {
        let mut view = view();
        view.safety.new_key =
            Some("EsTc 5rr7 8Lkq m9Bh wXyF 2dPv 6NnA tGzJ cU4s KeRw qH3f 7YbM".into());
        s.set_view(view);
    }),
    ("other-backup", |s| {
        let mut view = view();
        view.safety.other_backup = Some("7".into());
        s.set_view(view);
    }),
    ("check", |s| {
        let seven = [
            ("🐶", "Dog"),
            ("🔑", "Key"),
            ("☂️", "Umbrella"),
            ("🎸", "Guitar"),
            ("🌵", "Cactus"),
            ("⏰", "Clock"),
            ("🚀", "Rocket"),
        ];
        s.set_view(checking(CheckStep::Compare(seven.map(|(a, b)| (a.into(), b.into())).to_vec())));
    }),
    ("check-asked", |s| s.set_view(checking(CheckStep::Asked))),
    ("check-done", |s| s.set_view(checking(CheckStep::Done))),
    ("plain", |s| {
        // Not encrypted, others in a call, and few lines.
        let mut view = view();
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        open.encrypted = false;
        open.typing.clear();
        open.members.truncate(4);
        open.lines = Arc::new(open.lines[..5].to_vec());
        open.call = Some(Call {
            who: vec![open.members[1].person.clone(), open.members[2].person.clone()],
            since: 0,
            ringing: false,
        });
        s.set_view(view);
    }),
    ("picture", |s| {
        let mut view = view();
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        open.lines = Arc::new(open.lines[2..9].to_vec());
        for member in &mut open.members {
            member.trust = Trust::Checked;
        }
        s.set_view(view);
    }),
    ("faces", |s| {
        s.set_view(view());
        s.choose_theme(crate::Theme::read("system bilberry plain 304 faces"));
    }),
    ("find", |s| {
        let mut view = view();
        let newest =
            view.chats.iter().filter_map(|chat| Some(chat.last.as_ref()?.at)).max().unwrap();
        let hit = |chat: usize, from: &str, days: u64, text: &str| Hit {
            chat: view.chats[chat].id.clone(),
            message: format!("${chat}{days}").into(),
            from: from.into(),
            mine: false,
            at: newest - days * 86_400_000,
            text: text.into(),
        };
        let messages =
            vec![hit(0, "Bjorn", 3, "Anna knows the way"), hit(1, "Dora", 40, "Ask Anna")];
        view.said = Arc::new(Said { words: "ann".into(), messages });
        s.set_view(view);
        s.choose_theme(crate::Theme::read("system bilberry plain 304 faces"));
        s.show(Sheet::Find);
        s.filter = rune::TextEdit::new("ann");
    }),
    ("find-any", |s| {
        s.set_view(view());
        s.choose_theme(crate::Theme::read("system bilberry plain 304 hidden"));
        s.show(Sheet::Find);
    }),
    ("invited", |s| {
        let view = view();
        let chat = view.chats.iter().find(|c| matches!(c.standing, Standing::Invited { .. }));
        let id = chat.unwrap().id.clone();
        s.set_view(view);
        s.choose_theme(crate::Theme::read("system bilberry plain 304 faces"));
        s.show(Sheet::Invited(id));
    }),
    ("no-list", |s| {
        s.set_view(view());
        s.choose_theme(crate::Theme::read("system bilberry plain 304 hidden"));
    }),
    ("themed", |s| {
        s.set_view(view());
        s.choose_theme(crate::Theme::read("system moss sky"));
    }),
    ("themed-settings", |s| {
        s.set_view(view());
        s.choose_theme(crate::Theme::read("dark blue sand"));
        s.show_part(Part::Chats);
    }),
    ("album", |s| {
        s.set_view(albums());
    }),
    ("album-page", |s| {
        s.set_view(albums());
        s.show(Sheet::Album("a3".into()));
    }),
    ("album-viewer", |s| {
        s.set_view(albums());
        s.show(Sheet::Picture { media: "p1".into(), name: "1.jpg".into() });
    }),
    ("viewer", |s| {
        s.set_view(view());
        s.show(Sheet::Picture { media: "house".into(), name: "house.jpg".into() });
    }),
    ("call", |s| {
        s.set_view(view());
        s.set_calls(call(false));
    }),
    ("call-changed", |s| {
        s.set_view(view());
        let mut calls = call(false);
        calls.current.as_mut().unwrap().tiles[1].changed = true;
        s.set_calls(calls);
    }),
    ("call-big", |s| {
        s.set_view(view());
        s.set_calls(call(true));
        s.call_big = true;
    }),
    ("call-full", |s| {
        s.set_view(view());
        s.set_calls(call(true));
        s.set_full(Some(Full::default()));
    }),
    ("call-bare", |s| {
        s.set_view(view());
        s.set_calls(call(true));
        s.set_full(Some(Full { front: None, bare: true }));
    }),
    ("call-own-window", |s| {
        s.set_view(view());
        s.set_calls(call(true));
        s.call_big = true;
        s.out.push(Out { tile: "screen".into(), window: rune::WindowHandle::new("video screen") });
    }),
    ("unsent", |s| {
        let mut view = view();
        let what = |chat: &str, text: Option<&str>, files: &[&str]| Unsent {
            chat: chat.into(),
            text: text.map(Into::into),
            reply: None,
            edit: None,
            files: files.iter().map(Into::into).collect(),
            pictures: vec![],
        };
        let all = vec![
            (1, what("!summer house:example.org", Some("The drawings"), &["/tmp/gone.pdf"])),
            (2, what("!summer house:example.org", None, &["/tmp/a.jpg", "/tmp/b.jpg"])),
            (3, what("!dora:example.org", Some("Hello"), &[])),
            (4, what("!gone:example.org", Some("I will be there at eight"), &[])),
        ];
        view.unsent = all.into();
        s.set_view(view);
    }),
    ("call-devices", |s| {
        s.set_view(view());
        s.set_calls(call(false));
        s.show(Sheet::CallDevices);
    }),
    ("ringing", |s| {
        s.set_view(view());
        s.set_calls(ringing());
    }),
    ("call-link", |s| {
        s.set_view(view());
        s.set_calls(Calls {
            link: MyLink::Ready { address: LINK.into(), until: 1_798_560_000_000 },
            ..Calls::default()
        });
        s.show(Sheet::CallLink);
    }),
    ("join-link", |s| {
        s.set_view(view());
        s.show(Sheet::JoinLink { address: LINK.into(), server: "spjallapp.example.org".into() });
    }),
    ("by-link", |s| {
        s.set_view(View { open: None, ..view() });
        s.set_calls(by_link());
    }),
    ("all", |s| s.set_view(everything())),
    ("all-list", |s| s.set_view(View { open: None, ..everything() })),
    ("all-details", |s| {
        s.set_view(everything());
        s.show_details(true);
    }),
    ("all-menu", |s| {
        s.set_view(everything());
        s.menu = Some(LineMenu { line: "m11".into(), at: Some((90.0, 200.0)) });
    }),
    ("chat-menu", |s| {
        s.set_view(View { open: None, ..everything() });
        s.chat_menu = Some((s.view.chats[1].id.clone(), (120.0, 300.0)));
    }),
    ("member-menu", |s| {
        s.set_view(everything());
        s.show_details(true);
        s.member_menu = Some(people()[1].id.clone());
    }),
    ("archived", |s| {
        s.set_view(View { open: None, ..everything() });
        s.show_archived(true);
    }),
    ("mute", |s| {
        let mut view = everything();
        let chats = Arc::make_mut(&mut view.chats);
        (chats[1].muted, chats[1].muted_until) = (true, Some(1_798_560_000_000));
        let id = chats[1].id.clone();
        s.set_view(view);
        s.show(Sheet::Mute(id));
    }),
    ("calls", |s| {
        s.set_view(everything());
        s.show(Sheet::Calls);
    }),
    ("no-calls", |s| {
        s.set_view(view());
        s.show(Sheet::Calls);
    }),
    #[cfg(feature = "tooling")]
    ("document", |s| document(s, 0)),
    #[cfg(feature = "tooling")]
    ("document-next", |s| document(s, 1)),
    ("starred", |s| {
        s.set_view(everything());
        s.show(Sheet::Starred(None));
    }),
    ("no-starred", |s| {
        s.set_view(view());
        s.show(Sheet::Starred(None));
    }),
    ("forward", |s| {
        s.set_view(everything());
        s.show(Sheet::Forward("m12".into()));
        s.form.chats.push(s.view.chats[2].id.clone());
    }),
    ("shared", |s| {
        s.set_view(everything());
        s.show(Sheet::Shared);
    }),
    ("shared-files", |s| {
        s.set_view(everything());
        s.show(Sheet::Shared);
        s.form.tab = 1;
    }),
    ("shared-links", |s| {
        s.set_view(everything());
        s.show(Sheet::Shared);
        s.form.tab = 2;
    }),
    ("edit-group", |s| {
        s.set_view(everything());
        s.show(Sheet::Rename);
    }),
    ("block", |s| {
        s.set_view(everything());
        s.show(Sheet::Block(people()[1].clone()));
    }),
    ("blocked", |s| {
        s.set_view(everything());
        s.show(Sheet::Blocked);
    }),
    ("report", |s| {
        s.set_view(everything());
        s.show(Sheet::Report { who: people()[1].clone(), message: Some("$m11".into()) });
    }),
    ("reported", |s| {
        s.set_view(everything());
        s.show(Sheet::Reported(people()[1].clone()));
    }),
    ("blocked-chat", |s| {
        let mut view = private();
        view.blocked = Arc::new(vec![people()[1].clone()]);
        Arc::make_mut(&mut view.chats)[2].with = Some(people()[1].id.clone());
        s.set_view(view);
    }),
    ("private-details", |s| {
        s.set_view(private());
        s.show_details(true);
    }),
    ("delete-account", |s| {
        s.set_view(view());
        s.show(Sheet::DeleteAccount);
    }),
    ("mention", |s| {
        s.set_view(everything());
        s.draft_mut().text = rune::TextEdit::new("Can you do it, @");
        let end = s.draft().text.text.len();
        (s.draft_mut().text.anchor, s.draft_mut().text.focus) = (end, end);
    }),
    ("attach", |s| {
        *s = std::mem::replace(s, Window::new(|_| ())).with_photos(Some(Box::new(|| ())));
        s.set_view(everything());
        s.attaching = true;
    }),
    ("video", |s| {
        s.set_view(everything());
        let shared = s.view.shared.clone().unwrap();
        if let Body::Video(file) = &shared.pictures[1].body {
            s.play(file, true);
        }
    }),
    ("locked", |s| {
        let after = Some(std::time::Duration::ZERO);
        *s = std::mem::replace(s, Window::new(|_| ())).on_lock(after, |_| true, || ());
        s.set_view(everything());
    }),
    ("locked-password", |s| {
        let after = Some(std::time::Duration::ZERO);
        *s = std::mem::replace(s, Window::new(|_| ())).on_lock_by_password(after, |_| true, |_| ());
        s.set_view(everything());
        s.lock.typed = rune::TextEdit::new("secret");
        s.lock.wrong = true;
    }),
    ("lock-by-password", |s| {
        *s = std::mem::replace(s, Window::new(|_| ())).on_lock_by_password(None, |_| true, |_| ());
        s.set_view(everything());
        s.show(Sheet::LockByPassword(std::time::Duration::from_secs(60)));
    }),
    ("newer", |s| {
        s.set_view(everything());
        s.newer_is(crate::Newer::There {
            name: "1.1.0 (15)".into(),
            notes: "Documents open in the app. The camera is in the chat.".into(),
        });
    }),
    ("long", |s| s.set_view(long(10_000))),
    ("site-chat", site::chat),
    ("site-call", site::call),
];

const LINK: &str = "https://spjallapp.example.org/call/AAAAAAAAAAAAAAAAAAAAAA#BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";

/// Two, three and six pictures in a message.
pub(crate) fn albums() -> View {
    let mut view = view();
    let mut media = (*view.media).clone();
    let picture = |n: usize| {
        Body::Picture(File {
            media: format!("p{n}").as_str().into(),
            name: format!("{n}.jpg").into(),
            caption: None,
            bytes: Some(1_200_000),
            size: Some((800, 534)),
            millis: None,
        })
    };
    for n in 0..12 {
        media.insert(format!("p{n}").as_str().into(), Media::Ready(HOUSE.clone()));
    }
    view.media = Arc::new(media);
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    let mut said = open.lines.iter().filter_map(|row| match &row.what {
        What::Message(message) => Some(message.clone()),
        _ => None,
    });
    let first = said.next().expect("somebody says something");
    drop(said);
    let me = open.members[0].person.clone();
    let film = Body::Video(File {
        media: "film".into(),
        name: "sea.mp4".into(),
        caption: None,
        bytes: Some(9_400_000),
        size: None,
        millis: Some(42_000),
    });
    let of = |from: usize, to: usize| (from..to).map(picture).collect::<Vec<_>>();
    let words = Some("The **house** from all sides");
    let all = [
        (false, of(0, 2), None),
        (true, [of(2, 4), vec![film]].concat(), words),
        (false, of(4, 7), None),
        (true, of(6, 12), None),
    ];
    let lines = all.into_iter().enumerate().map(|(i, (mine, all, caption))| Row {
        id: format!("a{i}").as_str().into(),
        what: What::Message(Arc::new(Message {
            mine,
            from: if mine { me.clone() } else { first.from.clone() },
            at: first.at + i as Millis * 60_000,
            event: Some(format!("$a{i}").into()),
            body: Body::Album(Arc::new(Album { all, caption: caption.map(Into::into) })),
            ..(*first).clone()
        })),
    });
    open.lines = Arc::new(lines.collect());
    open.unread = None;
    view
}

static HOUSE: LazyLock<Arc<[u8]>> = LazyLock::new(|| house(800, 534).into());

/// The made-up view, with its picture there.
pub(crate) fn needs([microphone, camera, notices]: [May; 3]) -> Vec<(Need, May)> {
    vec![
        (Need::Microphone, microphone),
        (Need::Camera, camera),
        (Need::Notices, notices),
        (Need::Screen, May::Yes),
    ]
}

pub fn view() -> View {
    let mut view = made_up::view();
    view.media = Arc::new([(MediaId::from("house"), Media::Ready(HOUSE.clone()))].into());
    view
}

/// With what one sees less often, see [`made_up::all_of_it`].
pub fn everything() -> View {
    View { media: view().media, ..made_up::all_of_it() }
}

fn signed_out(busy: bool, why: Option<&str>) -> View {
    View { stage: Stage::SignedOut { busy, why: why.map(Into::into) }, ..View::default() }
}

pub fn people() -> Vec<Person> {
    let open = made_up::view().open.unwrap();
    open.members.iter().map(|m| m.person.clone()).collect()
}

fn found(words: &str) -> Arc<Found> {
    Arc::new(Found { words: words.into(), people: people()[2..5].to_vec() })
}

fn checking(step: CheckStep) -> View {
    let mut view = view();
    view.safety.checking =
        Some(Checking { id: "1".into(), with: people()[2].clone(), own: false, step });
    view
}

/// Just signed in on a new device, `alone` when the account has no other and no recovery key.
pub fn unconfirmed(alone: bool) -> View {
    let mut view = view();
    view.safety.device = spjallapp_model::Device::Unconfirmed;
    view.safety.backup = if alone { Backup::Off } else { Backup::Locked };
    let devices = Arc::make_mut(&mut view.safety.devices);
    devices.iter_mut().for_each(|device| device.confirmed = !device.this);
    if alone {
        devices.retain(|device| device.this);
    }
    // One chat in which nothing has been said.
    let chats = Arc::make_mut(&mut view.chats);
    (chats[1].last, chats[1].unread, chats[1].call) = (None, 0, false);
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    let last = open.lines.iter().rposition(|row| matches!(&row.what, What::Message(m) if m.mine));
    for (i, row) in Arc::make_mut(&mut open.lines).iter_mut().enumerate() {
        if let What::Message(message) = &mut row.what {
            let message = Arc::make_mut(message);
            if Some(i) == last {
                message.sent = Sent::Failed("Confirm this device first".into());
            } else {
                message.body = Body::Locked("Confirm this device to read older messages".into());
                message.reactions.clear();
                message.reply = None;
            }
        }
    }
    view
}

/// Two that I have not read.
pub fn read() -> View {
    let mut view = view();
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    Arc::make_mut(&mut open.lines).retain(|row| !["m13", "m14"].contains(&&*row.id.0));
    view
}

/// Two people, and all that can be between a message and its being read.
pub fn mine() -> View {
    let mut view = private();
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    let (me, bjorn) = (open.members[0].person.clone(), open.members[1].person.clone());
    let mut i = 0;
    let mut emoji = open.lines[open.lines.len() - 1].clone();
    emoji.id = "big".into();
    if let What::Message(message) = &mut emoji.what {
        Arc::make_mut(message).body = Body::Text("🎉🎉".into());
    }
    let mut lines = open.lines.to_vec();
    lines.push(emoji);
    for row in &mut lines {
        let What::Message(message) = &mut row.what else { continue };
        let message = Arc::make_mut(message);
        (message.mine, message.from, message.sent) = (true, me.clone(), Sent::Yes);
        i += 1;
        message.read = Arc::new(if i % 3 == 0 { vec![bjorn.clone()] } else { vec![] });
        message.received = Arc::new(if i % 3 == 1 { vec![] } else { vec![bjorn.clone()] });
    }
    open.lines = Arc::new(lines);
    view
}

/// The chat with one person, who has read all but the last line.
pub fn private() -> View {
    let mut view = view();
    let (chats, open) = (&view.chats, Arc::make_mut(view.open.as_mut().unwrap()));
    let bjorn = open.members[1].person.clone();
    (open.id, open.name) = (chats[2].id.clone(), bjorn.name.clone());
    open.kind = Kind::Private;
    open.members.truncate(2);
    open.typing.clear();
    open.unread = None;
    let from = |row: &Row| match &row.what {
        What::Message(m) => ["Anna", "Bjorn"].contains(&&*m.from.name),
        _ => true,
    };
    let mut lines: Vec<_> = open.lines.iter().filter(|row| from(row)).cloned().collect();
    let words = ["See you at six", "Bring the ladder", "And lunch"];
    let last = lines.last().unwrap().clone();
    lines.truncate(8);
    for (i, words) in words.into_iter().enumerate() {
        let mut row = last.clone();
        row.id = format!("p{i}").as_str().into();
        if let What::Message(message) = &mut row.what {
            let message = Arc::make_mut(message);
            (message.body, message.sent) = (Body::Text(words.into()), Sent::Yes);
            message.at += 60_000 * i as u64;
        }
        lines.push(row);
    }
    let end = lines.len() - 1;
    for (i, row) in lines.iter_mut().enumerate() {
        if let What::Message(message) = &mut row.what
            && message.mine
            && i < end
        {
            Arc::make_mut(message).read = Arc::new(vec![bjorn.clone()]);
        }
    }
    open.lines = Arc::new(lines);
    view
}

/// A chat with as many lines as nobody reads.
pub fn long(n: usize) -> View {
    let mut view = view();
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    let some: Vec<_> =
        open.lines.iter().filter(|row| matches!(&row.what, What::Message(_))).cloned().collect();
    let lines = (0..n).map(|i| {
        let mut row = some[i % some.len()].clone();
        row.id = format!("l{i}").as_str().into();
        if let What::Message(message) = &mut row.what {
            Arc::make_mut(message).at += 1000 * i as u64;
            Arc::make_mut(message).reply = None;
        }
        row
    });
    open.lines = Arc::new(lines.collect());
    open.older = Older::More;
    open.unread = None;
    view
}

pub fn ringing() -> Calls {
    let from = people()[1].clone();
    Calls {
        ringing: Some(Ringing {
            chat: "!bjorn:example.org".into(),
            event: "$call".into(),
            title: from.name.clone(),
            from,
            video: true,
        }),
        ..Calls::default()
    }
}

pub(crate) fn call(screen: bool) -> Calls {
    let surface = |shade| {
        let surface = NativeSurface::new();
        let mut bytes = rune::native_surface::synthetic(640, 360, shade);
        bytes.color = rune::native_surface::ColorInfo::default();
        let _ = surface.push_bytes(bytes, 1);
        Some(surface)
    };
    let mut shows =
        vec![Shows::Camera(surface(120)), Shows::Camera(None), Shows::Voice, Shows::WaitingForKey];
    let mut tiles: Vec<_> = people()
        .into_iter()
        .zip(shows.drain(..))
        .enumerate()
        .map(|(i, (person, shows))| Tile {
            id: person.id.0.clone(),
            mine: i == 0,
            muted: i == 2,
            speaking: i == 1,
            changed: false,
            person,
            shows,
        })
        .collect();
    if screen {
        let shared = Tile {
            id: "screen".into(),
            speaking: false,
            shows: Shows::Screen(surface(40)),
            ..tiles[1].clone()
        };
        tiles.push(shared);
    }
    let current = Current {
        chat: made_up::view().open.unwrap().id.clone(),
        title: "Summer house".into(),
        tiles,
        muted: false,
        camera: true,
        sharing: false,
        note: None,
        link: None,
    };
    Calls {
        current: Some(current),
        ringing: None,
        by_phone: false,
        link: Default::default(),
        devices: devices().into(),
    }
}

fn devices() -> AllDevices {
    let of = |names: &[&str], chosen: Option<&str>| {
        let device = |name: &str| Device { id: name.into(), name: name.into() };
        Devices { all: names.iter().copied().map(device).collect(), chosen: chosen.map(device) }
    };
    AllDevices {
        microphones: of(&["MacBook Pro Microphone", "Desk microphone"], None),
        speakers: of(&["MacBook Pro Speakers", "Living room"], Some("Headphones")),
        cameras: of(&["FaceTime HD Camera", "Phone"], Some("Phone")),
    }
}

/// The same people in a call that belongs to no chat.
pub(crate) fn by_link() -> Calls {
    let mut calls = call(false);
    if let Some(current) = &mut calls.current {
        current.chat = "link 1".into();
        current.title = "Call by link".into();
        current.link = Some(LINK.into());
    }
    calls
}

pub(crate) const RED: [u8; 3] = [168, 52, 44];

/// What is at a place in a picture of a house on a green hill, both from 0 to 1.
pub(crate) fn house_at(u: f32, v: f32, paint: [u8; 3]) -> [u8; 3] {
    let hill = 0.78 - 0.12 * (u * 3.0).sin();
    let roof = v > 0.28 && v < 0.46 && (u - 0.5).abs() < (v - 0.24) * 1.3;
    let wall = (0.46..0.80).contains(&v) && (u - 0.5).abs() < 0.23;
    let window = (0.54..0.65).contains(&v) && ((u - 0.4).abs() < 0.045 || (u - 0.6).abs() < 0.045);
    match () {
        _ if roof => [62, 60, 66],
        _ if window => [240, 236, 214],
        _ if wall => paint,
        _ if v > hill => [98, 132, 84],
        _ => [(150.0 + v * 90.0) as u8, (184.0 + v * 50.0) as u8, 226],
    }
}

/// A red house on a green hill, as a PNG without compression.
fn house(w: usize, h: usize) -> Vec<u8> {
    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            raw.extend(house_at(u, v, RED));
        }
    }
    let mut packed = vec![0x78, 0x01];
    let last = raw.len().div_ceil(65535) - 1;
    for (i, block) in raw.chunks(65535).enumerate() {
        let n = block.len() as u16;
        packed.push((i == last) as u8);
        packed.extend(n.to_le_bytes());
        packed.extend((!n).to_le_bytes());
        packed.extend(block);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), byte| {
        let a = (a + *byte as u32) % 65521;
        (a, (a + b) % 65521)
    });
    packed.extend((b << 16 | a).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut part = |kind: &[u8; 4], bytes: &[u8]| {
        let body = [kind, bytes].concat();
        let sum =
            !body.iter().fold(!0u32, |sum, byte| {
                (0..8).fold(sum ^ *byte as u32, |c, _| {
                    if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }
                })
            });
        png.extend((bytes.len() as u32).to_be_bytes());
        png.extend(body);
        png.extend(sum.to_be_bytes());
    };
    let size =
        [&(w as u32).to_be_bytes()[..], &(h as u32).to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
    part(b"IHDR", &size);
    part(b"IDAT", &packed);
    part(b"IEND", &[]);
    png
}

/// The file that `SPJALLAPP_DOCUMENT` names, as it is where the system has no view for it.
#[cfg(feature = "tooling")]
fn document(s: &mut Window, sheet: usize) {
    struct Later;
    impl crate::Reader for Later {
        fn reads(&self, _: &str) -> bool {
            true
        }
        fn open(&mut self, _: &str, _: &Arc<[u8]>, _: &rune::NativeView) -> crate::Opens {
            crate::Opens::Later
        }
        fn close(&mut self) {}
    }
    let Ok(name) = std::env::var("SPJALLAPP_DOCUMENT") else { return };
    let bytes: Arc<[u8]> = std::fs::read(&name).expect("no such file").into();
    let mut view = view();
    Arc::make_mut(&mut view.media).insert("paper".into(), Media::Ready(bytes.clone()));
    *s = std::mem::replace(s, Window::new(|_| ())).with_reader(Later, true, |_| ());
    s.set_view(view);
    let short = name.rsplit('/').next().unwrap_or_default();
    s.read(&File {
        media: "paper".into(),
        name: short.into(),
        caption: None,
        bytes: Some(bytes.len() as u64),
        size: None,
        millis: None,
    });
    s.document_came(spjallapp_read::read(&name, &bytes));
    if let Some(open) = s.documents.open_mut() {
        open.sheet = sheet;
    }
}
