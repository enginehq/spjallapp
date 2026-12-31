//! The windows with made-up people in them, to look at and to click through:
//!
//! ```sh
//! cargo run -p spjallapp-ui --bin look
//! cargo run -p spjallapp-ui --bin look --features tooling -- --snap out.png --scene chat --theme dark
//! ```
//!
//! `SPJALLAPP_PHONE=1` looks as on a phone: with `--size 402x874`, and `--text-scale 1.65` for
//! large letters.

use std::sync::{Arc, mpsc};

use rune::AppSpec;
use spjallapp_model::*;
use spjallapp_ui::Window;
use spjallapp_ui::call::{CallAsk, Calls, Current, Shows, Tile};

fn main() {
    let (asks, asked) = mpsc::channel();
    let (calls, called) = mpsc::channel();
    let mut window = Window::new(move |ask| drop(asks.send(ask)))
        .on_call(move |ask| drop(calls.send(ask)))
        .at_server("example.org");
    if std::env::var_os("SPJALLAPP_PHONE").is_some() {
        window = window.as_phone();
    }
    window.set_view(made_up::all_of_it());

    #[cfg(feature = "tooling")]
    let spec = AppSpec { scenes: spjallapp_ui::scenes::ALL, ..spjallapp_ui::spec() };
    #[cfg(not(feature = "tooling"))]
    let spec: AppSpec<Window> = spjallapp_ui::spec();
    let app = spjallapp_ui::dress(spec.with_state(window));

    // Where the real app has its chat side: on another thread, one view after the other.
    let handle = app.handle();
    // A scene is a moment that stands still.
    let still = std::env::args().any(|arg| arg == "--scene");
    std::thread::spawn(move || {
        if still {
            return;
        }
        let mut view = made_up::all_of_it();
        for (n, ask) in asked.iter().enumerate() {
            answer(&mut view, ask, n);
            let view = view.clone();
            handle.update(move |window, _| window.set_view(view));
        }
    });
    let handle = app.handle();
    std::thread::spawn(move || {
        let mut current = None;
        for ask in called {
            if still {
                continue;
            }
            answer_call(&mut current, ask);
            let current = current.clone();
            handle.update(move |window, _| window.set_calls(Calls { current, ..Calls::default() }));
        }
    });
    app.run();
}

fn answer(view: &mut View, ask: Ask, n: usize) {
    let ask = match ask {
        Ask::In(_, ask) => *ask,
        ask => ask,
    };
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis()
            as Millis;
    let Stage::Ready { me, .. } = view.stage.clone() else {
        if let Ask::SignIn { .. } | Ask::SignUp(_) = ask {
            *view = made_up::all_of_it();
        }
        return;
    };
    let say = |body, reply: Option<LineId>, open: &mut OpenChat| {
        let quote = reply.and_then(|id| {
            let row = open.lines.iter().find(|row| row.id == id)?;
            let What::Message(m) = &row.what else {
                return None;
            };
            let text = if let Body::Text(text) = &m.body { text.clone() } else { "…".into() };
            Some(Quote { line: Some(id), from: m.from.name.clone(), text })
        });
        let message = Message {
            from: me.clone(),
            mine: true,
            at: now,
            body,
            reply: quote,
            reactions: vec![],
            edited: false,
            sent: Sent::Yes,
            seen: vec![],
            read: Arc::default(),
            received: Arc::default(),
            doubt: None,
            can_edit: true,
            can_delete: true,
            starred: false,
            pinned: false,
            forwarded: false,
            event: None,
        };
        let row =
            Row { id: format!("said {n}").as_str().into(), what: What::Message(Arc::new(message)) };
        Arc::make_mut(&mut open.lines).push(row);
    };
    match ask {
        Ask::Open(id) => {
            let made = made_up::all_of_it().open.unwrap();
            let Some(chat) = view.chats.iter().find(|chat| chat.id == id) else {
                return;
            };
            view.open = Some(Arc::new(if chat.id == made.id {
                (*made).clone()
            } else {
                OpenChat {
                    id,
                    name: chat.name.clone(),
                    kind: chat.kind,
                    lines: Arc::new(made.lines[..4].to_vec()),
                    members: made.members[..2].to_vec(),
                    typing: vec![],
                    ..(*made).clone()
                }
            }));
        }
        Ask::Close => view.open = None,
        Ask::SignOut { .. } => view.stage = Stage::SignedOut { busy: false, why: None },
        Ask::Seen(_) => {
            let open = view.open.as_ref().map(|open| open.id.clone());
            for chat in Arc::make_mut(&mut view.chats)
                .iter_mut()
                .filter(|chat| Some(&chat.id) == open.as_ref())
            {
                (chat.unread, chat.named) = (0, false);
            }
        }
        Ask::ReadQuietly(quiet) => view.reads_quietly = quiet,
        Ask::Accept(id) => {
            for chat in Arc::make_mut(&mut view.chats).iter_mut().filter(|chat| chat.id == id) {
                chat.standing = Standing::In;
            }
        }
        Ask::Decline(id) | Ask::Leave(id) => {
            Arc::make_mut(&mut view.chats).retain(|chat| chat.id != id);
            view.open = view.open.take().filter(|open| open.id != id);
        }
        Ask::Mute(id, how) => {
            for chat in Arc::make_mut(&mut view.chats).iter_mut().filter(|chat| chat.id == id) {
                chat.muted = how != Mute::No;
                chat.muted_until = if let Mute::Until(at) = how { Some(at) } else { None };
            }
        }
        Ask::Pin(id, on) => {
            for chat in Arc::make_mut(&mut view.chats).iter_mut().filter(|chat| chat.id == id) {
                chat.pinned = on;
            }
        }
        Ask::Archive(id, on) => {
            for chat in Arc::make_mut(&mut view.chats).iter_mut().filter(|chat| chat.id == id) {
                chat.archived = on;
            }
        }
        Ask::Block(id, on) => {
            let blocked = Arc::make_mut(&mut view.blocked);
            blocked.retain(|person| person.id != id);
            let open = view.open.as_ref();
            let who = open.and_then(|open| open.members.iter().find(|m| m.person.id == id));
            blocked.extend(who.filter(|_| on).map(|member| member.person.clone()));
        }
        Ask::Report { .. } => view.reported += 1,
        Ask::CallsSeen => Arc::make_mut(&mut view.calls).missed = 0,
        Ask::DeleteAccount { .. } => view.stage = Stage::SignedOut { busy: false, why: None },
        Ask::FindPeople(words) => {
            let all = made_up::all_of_it().open.unwrap();
            let people = all.members.iter().map(|m| m.person.clone());
            let people =
                people.filter(|p| p.name.to_lowercase().contains(&words.to_lowercase())).collect();
            view.found = Arc::new(Found { words: words.into(), people });
        }
        Ask::CallMe(name) => {
            if let Stage::Ready { me, .. } = &mut view.stage {
                me.name = name.into();
            }
        }
        Ask::MakeRecoveryKey => {
            view.safety.new_key = Some("EsTc 5rr7 8Lkq m9Bh wXyF 2dPv 6NnA tGzJ".into())
        }
        Ask::KeepBackup => view.safety.other_backup = None,
        Ask::ReplaceBackup(_) => {
            (view.safety.other_backup, view.safety.new_key) = (None, Some("EsTc 5rr7".into()))
        }
        Ask::KeyWrittenDown => (view.safety.new_key, view.safety.backup) = (None, Backup::On),
        Ask::CheckPerson(id) => {
            let with =
                view.open.as_ref().and_then(|open| open.members.iter().find(|m| m.person.id == id));
            view.safety.checking = with.map(|m| Checking {
                id: "1".into(),
                with: m.person.clone(),
                own: false,
                step: CheckStep::Asked,
            });
        }
        Ask::CheckAccept(_) | Ask::CheckSame(_) => {
            let seven = [
                ("🐶", "Dog"),
                ("🔑", "Key"),
                ("☂️", "Umbrella"),
                ("🎸", "Guitar"),
                ("🌵", "Cactus"),
                ("⏰", "Clock"),
                ("🚀", "Rocket"),
            ];
            if let Some(checking) = &mut view.safety.checking {
                checking.step = match ask {
                    Ask::CheckSame(_) => CheckStep::Done,
                    _ => CheckStep::Compare(seven.map(|(a, b)| (a.into(), b.into())).to_vec()),
                };
            }
        }
        Ask::CheckCancel(_) => view.safety.checking = None,
        Ask::Dismiss => view.trouble = None,
        Ask::Fetch(id) | Ask::FetchAgain(id) => {
            Arc::make_mut(&mut view.media)
                .insert(id, Media::Failed("There are no pictures in this made-up chat".into()));
        }
        ask => {
            let Some(open) = &mut view.open else { return };
            let open = Arc::make_mut(open);
            let change = |open: &mut OpenChat, id: &LineId, f: &dyn Fn(&mut Message)| {
                for row in Arc::make_mut(&mut open.lines).iter_mut().filter(|row| row.id == *id) {
                    if let What::Message(message) = &mut row.what {
                        f(Arc::make_mut(message));
                    }
                }
            };
            match ask {
                Ask::Say { text, reply } => say(Body::Text(text.into()), reply, open),
                Ask::SendFiles { paths, caption, reply, .. } => {
                    for path in paths {
                        let name =
                            path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        let file = File {
                            media: name.as_str().into(),
                            name: name.into(),
                            caption: caption.clone().map(Into::into),
                            bytes: None,
                            size: None,
                            millis: None,
                        };
                        say(Body::File(file), reply.clone(), open);
                    }
                }
                Ask::Edit { line, text } => change(open, &line, &|m| {
                    m.body = Body::Text(text.as_str().into());
                    m.edited = true;
                }),
                Ask::Delete(line) => change(open, &line, &|m| m.body = Body::Deleted),
                Ask::Again(line) => change(open, &line, &|m| m.sent = Sent::Yes),
                Ask::React { line, key } => change(open, &line, &|m| match m
                    .reactions
                    .iter()
                    .position(|r| *r.key == *key)
                {
                    Some(at) if m.reactions[at].mine => drop(m.reactions.remove(at)),
                    Some(at) => {
                        m.reactions[at].mine = true;
                        m.reactions[at].who.push(me.name.clone());
                    }
                    None => m.reactions.push(Reaction {
                        key: key.as_str().into(),
                        who: vec![me.name.clone()],
                        mine: true,
                    }),
                }),
                Ask::Rename(name) => open.name = name.into(),
                Ask::Describe(about) => open.about = about.into(),
                Ask::Admin(id, on) => {
                    for member in open.members.iter_mut().filter(|m| m.person.id == id) {
                        member.admin = on;
                    }
                }
                _ => (),
            }
        }
    }
}

fn answer_call(current: &mut Option<Current>, ask: CallAsk) {
    match (ask, current) {
        (
            CallAsk::Start { chat, .. } | CallAsk::Join(chat) | CallAsk::Answer { chat, .. },
            current,
        ) => {
            let people = made_up::all_of_it().open.unwrap().members.clone();
            let tiles = people.into_iter().take(3).enumerate().map(|(i, m)| Tile {
                id: m.person.id.0.clone(),
                person: m.person,
                mine: i == 0,
                muted: i == 2,
                speaking: i == 1,
                changed: false,
                shows: Shows::Voice,
            });
            *current = Some(Current {
                chat,
                title: "Call".into(),
                tiles: tiles.collect(),
                muted: false,
                camera: false,
                sharing: false,
                note: None,
                link: None,
            });
        }
        (CallAsk::Leave, current) => *current = None,
        (CallAsk::Mute(on), Some(call)) => (call.muted, call.tiles[0].muted) = (on, on),
        (CallAsk::Camera(on), Some(call)) => call.camera = on,
        (CallAsk::Share(on), Some(call)) => call.sharing = on,
        _ => (),
    }
}
