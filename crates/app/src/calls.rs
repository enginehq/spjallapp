//! Calls, from what `spjallapp-meet` knows to what the window shows.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::Waker;
use spjallapp_chat::Chat;
use spjallapp_meet::call::VideoKind;
use spjallapp_meet::{self as meet, CallsView, Link, Meet, Somebody};
use spjallapp_model::{Call, ChatId, Person, PersonId, Stage, View};
use spjallapp_ui::call::{self as ui, Shows, Tile};

use crate::devices::Chosen;
use crate::links::ByLink;
use crate::videos::Videos;
use crate::words;

/// A name or a picture may change, but not so often that it is worth reading for each word said.
const FRESH: Duration = Duration::from_secs(20);

pub struct Calls {
    meet: Arc<Meet>,
    chat: Arc<Chat>,
    by_link: Arc<ByLink>,
    devices: Arc<Chosen>,
    videos: Videos,
    people: People,
    /// Who is in the call by link. They have no accounts to look up.
    strangers: Option<(ChatId, Arc<BTreeMap<PersonId, Arc<str>>>)>,
    changed: Arc<dyn Fn() + Send + Sync>,
}

type Key = (ChatId, PersonId);

/// Names and pictures. A call is shown at once with what is known of the people in it, and once
/// more when more is known: a disk that is slow must not keep it from ringing.
#[derive(Default)]
struct People {
    known: HashMap<Key, (Instant, Person)>,
    /// What came since the last look.
    learned: Arc<Mutex<Vec<(Key, Person)>>>,
    asked: HashSet<Key>,
}

/// Somebody wants us in a call.
#[derive(Clone, Debug, PartialEq)]
pub struct Invited {
    pub chat: ChatId,
    /// Which invitation it is.
    pub event: Arc<str>,
    /// The chat's name.
    pub title: Arc<str>,
    pub from: Person,
    pub video: bool,
    /// Ring for it; else only say it.
    pub rings: bool,
    pub muted: bool,
}

/// What there is to hear.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Quiet,
    /// Somebody calls us.
    Ringing,
    /// It rings where the other is.
    Calling,
}

/// All that concerns calls in one look.
pub struct Look {
    pub window: ui::Calls,
    pub invited: Vec<Invited>,
    pub tone: Tone,
}

impl Calls {
    pub fn new(
        meet: Arc<Meet>,
        chat: Arc<Chat>,
        by_link: Arc<ByLink>,
        devices: Arc<Chosen>,
        redraw: Waker,
        changed: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            meet,
            chat,
            by_link,
            devices,
            videos: Videos::new(redraw, changed.clone()),
            people: People::default(),
            strangers: None,
            changed,
        }
    }

    /// Also writes into `view` which chats have a call, and how the last one ended.
    pub fn look(&mut self, view: &mut View) -> Look {
        self.learn(view);
        let calls = self.meet.view();
        self.mark(view, &calls);
        let me = match &view.stage {
            Stage::Ready { me, .. } => Some(&me.id),
            _ => None,
        };
        let by_link = self.by_link.look(me);
        // The one is left before the other is joined, and shown until then.
        let (link, linked) = by_link.call.unzip();
        let current = linked.as_ref().and_then(|call| call.current.clone());
        self.strangers =
            current.as_ref().zip(linked).map(|(current, call)| (current.chat.clone(), call.names));
        let link = link.filter(|_| current.is_some());
        let current = current.or_else(|| calls.current.clone());
        if view.trouble.is_none() {
            let device = current.as_ref().and_then(|now| now.trouble.as_ref());
            let device = device.map(|why| words::device(why));
            let link = || Some(words::trouble(by_link.trouble.as_ref()?).into());
            let ended = || Some(words::ended(&calls.ended.as_ref()?.why)?.into());
            view.trouble = device.or_else(link).or_else(ended).map(Into::into);
        }

        let mut invited = Vec::new();
        // The server passes on nothing more of theirs, but it may have been on its way.
        let blocked = |id: &PersonId| view.blocked.iter().any(|person| person.id == *id);
        for invite in calls.invites.iter().filter(|invite| !blocked(&invite.from)) {
            let chat = view.chats.iter().find(|chat| chat.id == invite.chat);
            invited.push(Invited {
                chat: invite.chat.clone(),
                event: invite.event.clone(),
                title: self.title(view, &invite.chat),
                from: self.person(view, &invite.chat, &invite.from),
                video: invite.video,
                rings: invite.rings,
                muted: chat.is_some_and(|chat| chat.muted),
            });
        }
        let calling = current.as_ref().is_some_and(|current| current.stage == meet::Stage::Calling);
        let current = match &current {
            Some(current) => {
                let link = link.map(|link| link.address().into());
                Some(self.current(view, current, link))
            }
            None => {
                self.videos.keep(&HashSet::new());
                None
            }
        };
        // One that is not to disturb must not hide one that may be heard.
        let ringing =
            invited.iter().filter(|invited| invited.rings).min_by_key(|invited| invited.muted);
        let tone = if calling {
            Tone::Calling
        // A second call is seen, and not heard over the first.
        } else if current.is_none() && ringing.is_some_and(|ringing| !ringing.muted) {
            Tone::Ringing
        } else {
            Tone::Quiet
        };
        Look {
            window: ui::Calls {
                by_phone: false,
                current,
                ringing: ringing.map(|invited| ui::Ringing {
                    chat: invited.chat.clone(),
                    event: invited.event.clone(),
                    title: invited.title.clone(),
                    from: invited.from.clone(),
                    video: invited.video,
                }),
                link: by_link.mine,
                devices: self.devices.now(),
            },
            invited,
            tone,
        }
    }

    fn mark(&mut self, view: &mut View, calls: &CallsView) {
        let has = |id: &ChatId| calls.chats.contains_key(id);
        if view.chats.iter().any(|chat| chat.call != has(&chat.id)) {
            for chat in Arc::make_mut(&mut view.chats) {
                chat.call = has(&chat.id);
            }
        }
        let Some(id) = view.open.as_ref().map(|open| open.id.clone()) else {
            return;
        };
        let Some(ongoing) = calls.chats.get(&id) else {
            return;
        };
        let who = ongoing.who.iter();
        let who = who.map(|person| self.person(view, &id, person)).collect();
        let ringing = calls.invites.iter().any(|invite| invite.rings && invite.chat == id);
        if let Some(open) = &mut view.open {
            Arc::make_mut(open).call = Some(Call { who, since: ongoing.since, ringing });
        }
    }

    fn current(
        &mut self,
        view: &View,
        current: &meet::Current,
        link: Option<Arc<str>>,
    ) -> ui::Current {
        let mut tiles = Vec::new();
        let mut there = HashSet::new();
        for somebody in &current.people {
            let person = self.person(view, &current.chat, &somebody.person);
            let tile = |id: Arc<str>, shows| Tile {
                id,
                person: person.clone(),
                mine: somebody.mine,
                muted: somebody.muted,
                speaking: somebody.speaking,
                changed: somebody.changed,
                shows,
            };
            // Our own screen in our own window would show itself, over and over.
            if let Some(screen) = somebody.screen.as_ref().filter(|_| !somebody.mine) {
                there.insert(screen.id.clone());
                let surface = self.videos.surface(screen, VideoKind::Screen, false);
                let id = format!("{} screen", somebody.id).into();
                tiles.push(Tile {
                    speaking: false,
                    changed: false,
                    ..tile(id, Shows::Screen(surface))
                });
            }
            if let Some(camera) = &somebody.camera {
                there.insert(camera.id.clone());
            }
            let shows = self.shows(somebody);
            tiles.push(tile(somebody.id.clone(), shows));
        }
        self.videos.keep(&there);
        ui::Current {
            chat: current.chat.clone(),
            title: match link {
                Some(_) => words::by_link().into(),
                None => self.title(view, &current.chat),
            },
            tiles,
            muted: current.muted,
            camera: current.camera,
            sharing: current.sharing,
            note: words::stage(current.stage).map(Into::into),
            link,
        }
    }

    fn shows(&mut self, somebody: &Somebody) -> Shows {
        match (somebody.link, &somebody.camera) {
            (Link::Untrusted, _) => Shows::Untrusted,
            (Link::WaitingForKey, _) => Shows::WaitingForKey,
            (Link::Ok | Link::Coming, None) => Shows::Voice,
            (Link::Ok | Link::Coming, Some(camera)) => {
                let surface = self.videos.surface(camera, VideoKind::Camera, somebody.mine);
                Shows::Camera(surface)
            }
        }
    }

    fn title(&self, view: &View, id: &ChatId) -> Arc<str> {
        let chat = view.chats.iter().find(|chat| chat.id == *id);
        chat.map_or_else(|| "".into(), |chat| chat.name.clone())
    }

    fn learn(&mut self, view: &View) {
        let learned = std::mem::take(&mut *self.people.learned.lock().unwrap());
        for (key, person) in learned {
            self.people.asked.remove(&key);
            self.people.known.insert(key, (Instant::now(), person));
        }
        // Somebody who is looked at is read again long before that.
        self.people.known.retain(|_, (at, _)| at.elapsed() < FRESH * 30);
        // Nobody's names are kept for the next account.
        if !matches!(view.stage, Stage::Ready { .. }) {
            self.people = People::default();
        }
    }

    /// What is known of somebody now. If that is old, it is looked up for the next time.
    fn person(&mut self, view: &View, chat: &ChatId, who: &PersonId) -> Person {
        if let Some((_, names)) = self.strangers.as_ref().filter(|(call, _)| call == chat) {
            return Person {
                id: who.clone(),
                name: names.get(who).cloned().unwrap_or_default(),
                picture: None,
            };
        }
        let key = (chat.clone(), who.clone());
        let known = self.people.known.get(&key);
        let fresh = known.is_some_and(|(at, _)| at.elapsed() < FRESH);
        let person = known.map_or_else(|| guess(view, chat, who), |(_, person)| person.clone());
        if !fresh && self.people.asked.insert(key.clone()) {
            let (chat, changed) = (self.chat.clone(), self.changed.clone());
            let learned = self.people.learned.clone();
            tokio::spawn(async move {
                let person = chat.person(&key.0, &key.1).await;
                learned.lock().unwrap().push((key, person));
                changed();
            });
        }
        person
    }
}

/// Somebody nobody has looked up yet: as the open chat has them, or by the name in their id.
fn guess(view: &View, chat: &ChatId, who: &PersonId) -> Person {
    let open = view.open.iter().filter(|open| open.id == *chat);
    let known = open.flat_map(|open| &open.members).find(|m| m.person.id == *who);
    known.map_or_else(
        || {
            let name = who.0.trim_start_matches('@').split(':').next();
            Person { id: who.clone(), name: name.unwrap_or_default().into(), picture: None }
        },
        |member| member.person.clone(),
    )
}

/// What the window asks for, as `spjallapp-meet` wants it. Links are none of its business.
pub fn ask(ask: ui::CallAsk) -> meet::CallAsk {
    use meet::CallAsk as To;
    use ui::CallAsk as From;
    match ask {
        From::Start { chat, video } => To::Start { chat, video },
        From::Join(chat) => To::Join(chat),
        From::Answer { chat, event } => To::Answer { chat, event },
        From::Decline { chat, event } => To::Decline { chat, event },
        From::Leave => To::Leave,
        From::Mute(on) => To::Mute(on),
        From::Camera(on) => To::Camera(on),
        From::Share(on) => To::Share(on),
        From::Use(..) => To::OtherCamera,
        From::MakeLink | From::EndLinks | From::JoinLink(_) | From::FindDevices => {
            unreachable!("see `ByLink::ask`")
        }
    }
}
