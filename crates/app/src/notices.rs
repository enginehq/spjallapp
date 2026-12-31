//! What is worth telling somebody who is not looking.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use spjallapp_model::*;

use crate::calls::Invited;
use crate::words;

/// Older than this is no news, only something not read yet.
const NEWS: Millis = 12 * 60 * 60 * 1000;

/// Milliseconds after the first contact with the server in which chats may still come that were
/// there all along.
const SETTLING: Millis = 10_000;

/// What has been told already.
#[derive(Default)]
pub struct Notices {
    /// The newest message in each chat that somebody was told of, or has read.
    known: HashMap<ChatId, Millis>,
    /// Chats with a notice on the screen.
    shown: HashSet<ChatId>,
    /// Chats with a call that somebody was told of, or has seen in the window.
    calls: HashMap<ChatId, Arc<str>>,
    waiting: Option<u32>,
    /// A notice does not say what a message says.
    pub hides: bool,
    /// Since when we hear from the server. What the disk had is not news.
    online: Option<Millis>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Told {
    pub new: Vec<Notice>,
    /// Read since, or a call that is over: these can go.
    pub read: Vec<About>,
    /// How many chats have something unread, when that has changed.
    pub waiting: Option<u32>,
}

/// What a notice is about. A newer one about the same takes its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum About {
    Messages(ChatId),
    Call(ChatId),
}

const CALL: &str = "call ";

impl About {
    /// As the system knows it.
    pub fn name(&self) -> String {
        match self {
            Self::Messages(chat) => chat.to_string(),
            Self::Call(chat) => format!("{CALL}{chat}"),
        }
    }

    /// The chat of the one with this name.
    pub fn chat(name: &str) -> ChatId {
        name.strip_prefix(CALL).unwrap_or(name).into()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub about: About,
    pub title: String,
    pub text: String,
}

impl Told {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Notices {
    /// `focused`: the window has the keyboard. `read`: the chat whose lines are on the screen, so
    /// what comes there needs no notice.
    pub fn look(
        &mut self,
        view: &View,
        invited: &[Invited],
        focused: bool,
        read: Option<&ChatId>,
        now: Millis,
    ) -> Told {
        if !matches!(view.stage, Stage::Ready { .. }) {
            let new = Self { hides: self.hides, ..Self::default() };
            let before = std::mem::replace(self, new);
            let messages = before.shown.into_iter().map(About::Messages);
            let calls = before.calls.into_keys().map(About::Call);
            return Told {
                read: messages.chain(calls).collect(),
                waiting: before.waiting.filter(|waiting| *waiting > 0).map(|_| 0),
                ..Told::default()
            };
        }
        let mut told = Told::default();
        let mut waiting = 0;
        for chat in view.chats.iter() {
            let invited = matches!(chat.standing, Standing::Invited { .. });
            let unread = chat.unread > 0 || invited;
            // As many as the server counts, which writes the number on an iPhone's app while it is closed.
            waiting += if chat.muted { 0 } else { chat.unread.max(invited.into()) };
            // It is there a moment before it says what it is called and who it is from.
            if matches!(chat.standing, Standing::Invited { by: None }) {
                continue;
            }
            let last = chat.last.as_ref();
            // An invitation has no message, but is told of once.
            let at = last.map_or(u64::from(invited), |last| last.at);
            let settled = self.online.is_some_and(|since| now >= since + SETTLING);
            let tells = self.online.is_some() && (settled || self.known.contains_key(&chat.id));
            let known = self.known.entry(chat.id.clone()).or_default();
            if !unread || read == Some(&chat.id) {
                *known = at;
                if self.shown.remove(&chat.id) {
                    told.read.push(About::Messages(chat.id.clone()));
                }
                continue;
            }
            let news = at > *known && (invited || at + NEWS > now);
            *known = at.max(*known);
            if !news || !tells || chat.muted || last.is_some_and(|last| last.mine) {
                continue;
            }
            let text = match (&chat.standing, last) {
                (Standing::Invited { by }, _) => {
                    spjallapp_chat::invited(by.as_ref().map(|person| &*person.name))
                }
                (Standing::In, Some(last)) if self.hides => {
                    let from = last.from.as_ref().filter(|_| chat.kind == Kind::Group);
                    from.map_or_else(spjallapp_chat::new_message, |from| {
                        spjallapp_chat::new_from(from)
                    })
                }
                (Standing::In, Some(last)) => match &last.from {
                    Some(from) if chat.kind == Kind::Group => format!("{from}: {}", last.text),
                    _ => last.text.to_string(),
                },
                (Standing::In, None) => continue,
            };
            self.shown.insert(chat.id.clone());
            told.new.push(Notice {
                about: About::Messages(chat.id.clone()),
                title: chat.name.to_string(),
                text,
            });
        }
        // Left on another device, say.
        let there: HashSet<_> = view.chats.iter().map(|chat| &chat.id).collect();
        self.known.retain(|id, _| there.contains(id));
        self.shown.retain(|id| {
            let stays = there.contains(id);
            if !stays {
                told.read.push(About::Messages(id.clone()));
            }
            stays
        });
        self.calls(&mut told, invited, focused);
        if view.line == Line::Online {
            self.online.get_or_insert(now);
        }
        if self.waiting != Some(waiting) {
            told.waiting = Some(waiting).filter(|now| *now > 0 || self.waiting.is_some());
            self.waiting = Some(waiting);
        }
        told
    }

    /// How many chats have something unread.
    #[cfg(target_os = "ios")]
    pub fn waiting(&self) -> u32 {
        self.waiting.unwrap_or(0)
    }

    fn calls(&mut self, told: &mut Told, invited: &[Invited], focused: bool) {
        self.calls.retain(|id, _| {
            let stays = invited.iter().any(|invited| invited.chat == *id);
            if !stays {
                told.read.push(About::Call(id.clone()));
            }
            stays
        });
        for call in invited {
            let before = self.calls.insert(call.chat.clone(), call.event.clone());
            // The window shows it, wherever in it somebody is.
            if before.as_ref() == Some(&call.event) || focused || call.muted {
                continue;
            }
            let (title, text) = if call.rings {
                (call.from.name.to_string(), words::calling(call.video).into())
            } else {
                (call.title.to_string(), spjallapp_chat::started(Some(&call.from.name)))
            };
            told.new.push(Notice { about: About::Call(call.chat.clone()), title, text });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Millis = 1_800_000_000_000;

    fn chat(id: &str, kind: Kind, unread: u32, at: Millis) -> Chat {
        Chat {
            id: id.into(),
            name: id.into(),
            picture: None,
            kind,
            standing: Standing::In,
            unread,
            named: false,
            muted: false,
            muted_until: None,
            pinned: false,
            archived: false,
            with: None,
            encrypted: true,
            last: Some(Last { at, from: Some("Anna".into()), mine: false, text: "Hello".into() }),
            call: false,
        }
    }

    fn view(chats: Vec<Chat>) -> View {
        View {
            stage: Stage::Ready {
                me: Person { id: "@me:x".into(), name: "Me".into(), picture: None },
                server: "x".into(),
            },
            line: Line::Online,
            chats: Arc::new(chats),
            ..View::default()
        }
    }

    struct Seen(Notices);

    impl Seen {
        fn look(&mut self, view: &View, focused: bool) -> Told {
            let read = view.open.as_ref().filter(|_| focused);
            let read = read.map(|open| &open.id);
            self.0.look(view, &[], focused, read, NOW)
        }

        fn settle(&mut self) {
            self.0.online = Some(NOW - SETTLING);
        }
    }

    /// Signed in, with one chat where all is read.
    fn quiet() -> Seen {
        let mut seen = Seen(Notices::default());
        let told = seen.look(&view(vec![chat("a", Kind::Private, 0, NOW - 9)]), false);
        assert!(told.new.is_empty());
        seen.settle();
        seen
    }

    #[test]
    fn a_message_is_told_once_until_it_is_read() {
        let mut seen = quiet();
        let unread = view(vec![chat("a", Kind::Private, 1, NOW)]);
        let told = seen.look(&unread, false);
        assert_eq!(told.new.len(), 1);
        assert_eq!(told.new[0].text, "Hello");
        assert_eq!(told.waiting, Some(1));
        assert!(seen.look(&unread, false).is_empty());
        let told = seen.look(&view(vec![chat("a", Kind::Private, 0, NOW)]), true);
        assert_eq!(told.read, [About::Messages("a".into())]);
        assert_eq!(told.waiting, Some(0));
    }

    #[test]
    fn a_group_says_who() {
        let told = quiet().look(&view(vec![chat("g", Kind::Group, 1, NOW)]), false);
        assert_eq!(told.new[0].text, "Anna: Hello");
    }

    #[test]
    fn a_notice_that_hides_the_words_says_only_who() {
        for (kind, says) in [(Kind::Private, "New message"), (Kind::Group, "New message from Anna")]
        {
            let mut seen = quiet();
            seen.0.hides = true;
            let told = seen.look(&view(vec![chat("g", kind, 1, NOW)]), false);
            assert_eq!(told.new[0].text, says);
        }
    }

    #[test]
    fn nothing_for_what_was_unread_already_or_is_old_or_mine_or_muted() {
        let mut seen = Seen(Notices::default());
        let mut before = view(vec![chat("a", Kind::Private, 2, NOW)]);
        before.line = Line::Connecting;
        assert!(seen.look(&before, false).new.is_empty());
        assert!(seen.look(&view(vec![chat("a", Kind::Private, 2, NOW)]), false).new.is_empty());

        // The rest of what was there may come after the first contact.
        let late = view(vec![chat("a", Kind::Private, 2, NOW), chat("b", Kind::Private, 1, NOW)]);
        assert!(seen.look(&late, false).new.is_empty());
        let mut next = late.clone();
        Arc::make_mut(&mut next.chats)[1].last.as_mut().unwrap().at += 1;
        assert_eq!(seen.look(&next, false).new.len(), 1);

        let old = chat("old", Kind::Private, 1, NOW - NEWS - 1);
        let mut muted = chat("muted", Kind::Private, 1, NOW);
        muted.muted = true;
        let mut mine = chat("mine", Kind::Private, 1, NOW);
        mine.last.as_mut().unwrap().mine = true;
        let told = quiet().look(&view(vec![old, muted, mine]), false);
        assert!(told.new.is_empty());
        assert_eq!(told.waiting, Some(2));
    }

    #[test]
    fn the_open_chat_is_quiet_only_while_somebody_looks() {
        let mut now = view(vec![chat("a", Kind::Private, 1, NOW)]);
        let made_up = spjallapp_model::made_up::view().open.unwrap();
        now.open = Some(Arc::new(OpenChat { id: "a".into(), ..(*made_up).clone() }));
        assert!(quiet().look(&now, true).new.is_empty());
        assert_eq!(quiet().look(&now, false).new.len(), 1);
    }

    #[test]
    fn a_window_in_front_does_not_mean_that_the_chat_is_read() {
        let now = view(vec![chat("a", Kind::Private, 1, NOW)]);
        let look = |focused, read: Option<&ChatId>| {
            let told = quiet().0.look(&now, &[], focused, read, NOW);
            told.new.len()
        };
        // Another chat, or a sheet over this one.
        assert_eq!(look(true, None), 1);
        assert_eq!(look(true, Some(&"b".into())), 1);
        // `Window::on_look` has the last word, also while the keyboard is elsewhere.
        assert_eq!(look(false, Some(&"a".into())), 0);
    }

    #[test]
    fn an_invitation_is_told_once_and_goes_with_the_chat() {
        let mut seen = quiet();
        let mut asked = chat("b", Kind::Private, 0, 0);
        asked.last = None;
        asked.standing = Standing::Invited {
            by: Some(Person { id: "@anna:x".into(), name: "Anna".into(), picture: None }),
        };
        let mut early = asked.clone();
        early.standing = Standing::Invited { by: None };
        assert!(seen.look(&view(vec![early]), false).new.is_empty());
        let asked = view(vec![asked]);
        let told = seen.look(&asked, false);
        assert_eq!(told.new[0].text, "Anna wants to chat with you");
        assert!(seen.look(&asked, false).new.is_empty());
        assert_eq!(seen.look(&view(vec![]), false).read, [About::Messages("b".into())]);
    }

    #[test]
    fn a_call_is_told_once_until_it_is_over() {
        let anna = Person { id: "@anna:x".into(), name: "Anna".into(), picture: None };
        let call = |chat: &str, rings, muted| Invited {
            chat: chat.into(),
            event: "$1".into(),
            title: "The walkers".into(),
            from: anna.clone(),
            video: true,
            rings,
            muted,
        };
        let all = [call("a", true, false), call("g", false, false), call("m", true, true)];
        let now = view(vec![chat("a", Kind::Private, 0, NOW - 9)]);
        let look = |seen: &mut Seen, calls: &[Invited], focused| {
            seen.0.look(&now, calls, focused, None, NOW)
        };
        let mut seen = quiet();
        let told = look(&mut seen, &all, false);
        let texts: Vec<_> = told.new.iter().map(|n| (&*n.title, &*n.text)).collect();
        assert_eq!(
            texts,
            [("Anna", "Incoming video call"), ("The walkers", "Anna started a call")]
        );
        assert!(look(&mut seen, &all, false).is_empty());
        // Hung up and called again, before anybody looked.
        let mut again = all.clone();
        again[0].event = "$2".into();
        assert_eq!(look(&mut seen, &again, false).new.len(), 1);
        let told = look(&mut seen, &all[1..2], false);
        assert_eq!(told.read.len(), 2);
        assert!(told.read.contains(&About::Call("a".into())));
        assert!(look(&mut quiet(), &all, true).new.is_empty());
        assert_eq!(About::chat(&About::Call("!a:x".into()).name()), "!a:x".into());
        assert_eq!(About::chat(&About::Messages("!a:x".into()).name()), "!a:x".into());
    }

    #[test]
    fn signing_out_takes_everything_away() {
        let mut seen = quiet();
        seen.look(&view(vec![chat("a", Kind::Private, 1, NOW)]), false);
        let told = seen.look(&View::default(), false);
        assert_eq!((told.read.len(), told.waiting), (1, Some(0)));
        assert!(seen.look(&View::default(), false).is_empty());
    }
}
