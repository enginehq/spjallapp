//! Calls on the iPhone's own screen for them, which also shows when the phone is locked and the app
//! closed. This says what that screen is to show and what the app is to do when somebody presses
//! something there. `phone.rs` does it.
//!
//! The phone can hear of a call twice, in any order: from Apple, who wakes the app and wants to see
//! the call at once, and from the chat itself, which alone says whether the call is real, for us, and
//! still waiting.

use std::collections::HashMap;
use std::sync::Arc;

use spjallapp_model::{ChatId, Millis};

use crate::calls::Invited;

/// The phone's name for a call.
pub type Id = [u8; 16];

/// How long a call that Apple told of may take to show up in the chat. The app may have to start
/// first.
const COMES: Millis = 15_000;
/// Two that Apple and the chat know end this close to each other are the same call.
const SAME: Millis = 5000;
/// How long the app may take to mute.
const MUTES: Millis = 3_000;
/// How long joining may take to begin once it was asked for.
const BEGINS: Millis = 10_000;

/// What is to be done, in this order.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// The phone rings.
    Show(Id, Shown),
    /// Answered in the app itself: the phone is to do as if it had been there.
    AnswerThere(Id),
    /// It is muted, or not any more, in the app itself.
    MuteThere(Id, bool),
    /// The phone's screen goes away.
    Over(Id),
    Answer(ChatId, Arc<str>),
    Decline(ChatId, Arc<str>),
    Leave,
    Mute(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub from: String,
    pub video: bool,
}

#[derive(Debug, PartialEq)]
enum Stage {
    Rings,
    /// It was answered there, and the chat does not know the call yet.
    Answered,
    /// The app was told to answer.
    Joins,
    On {
        muted: bool,
        /// The app was told so, and may need until then to do it.
        waits: Option<Millis>,
    },
    /// It was declined there, and the chat does not know the call yet.
    Declined,
}

struct Known {
    id: Id,
    chat: ChatId,
    /// The invitation, once the chat has it.
    event: Option<Arc<str>>,
    stage: Stage,
    /// What was asked for there before the app was in the call.
    muted: Option<bool>,
    /// Since when.
    since: Millis,
    /// Nobody waits any longer then.
    until: Millis,
}

#[derive(Default)]
pub struct Ringing {
    known: Vec<Known>,
    /// Invitations that need nothing any more, and when they can be forgotten: the chat may have
    /// them for a moment longer.
    settled: HashMap<Arc<str>, Millis>,
    /// The chats of those that were settled last, and until when they would have waited: Apple may
    /// tell of one that is over already.
    over: Vec<(ChatId, Millis)>,
}

/// The call the app is in.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub chat: ChatId,
    pub muted: bool,
}

impl Ringing {
    /// Apple has woken the app for a call in this chat. The phone has to be told of it whatever comes
    /// of that. `new` is what to call it if it is not known yet. Says whether it still rings.
    pub fn pushed(&mut self, chat: ChatId, until: Millis, new: Id, now: Millis) -> (Id, bool) {
        if let Some(known) = self.known.iter().find(|known| known.chat == chat) {
            return (known.id, true);
        }
        let over = |(other, end): &(ChatId, Millis)| *other == chat && end.abs_diff(until) < SAME;
        if now >= until || self.over.iter().any(over) {
            return (new, false);
        }
        self.add(chat, None, until, new, now);
        (new, true)
    }

    /// The phone does not show it: somebody does not want to be disturbed, say. The app shows it as
    /// it would without this.
    pub fn refused(&mut self, id: Id) {
        if let Some(at) = self.known.iter().position(|known| known.id == id) {
            let known = self.known.remove(at);
            self.settle(&known, 0);
        }
    }

    fn settle(&mut self, known: &Known, now: Millis) {
        if let Some(event) = &known.event {
            self.settled.insert(event.clone(), known.until.max(now + COMES));
        }
        self.over.push((known.chat.clone(), known.until));
    }

    /// Whether the phone shows the call in this chat, so that the app need not.
    pub fn shows(&self, chat: &ChatId) -> bool {
        self.known.iter().any(|known| known.chat == *chat)
    }

    /// Whether something is to happen soon even when nothing new comes.
    pub fn waits(&self) -> bool {
        !self.known.is_empty()
    }

    /// Somebody answered there. `false` when there is no such call.
    pub fn answered(&mut self, id: Id, now: Millis) -> (bool, Option<Do>) {
        let Some(known) = self.known.iter_mut().find(|known| known.id == id) else {
            return (false, None);
        };
        if known.stage != Stage::Rings {
            return (true, None);
        }
        known.since = now;
        let ask = known.answer();
        (true, ask)
    }

    /// Somebody declined there, or hung up.
    pub fn ended(&mut self, id: Id, now: Millis) -> Option<Do> {
        let at = self.known.iter().position(|known| known.id == id)?;
        let known = &mut self.known[at];
        match (&known.stage, known.event.clone()) {
            (Stage::Rings | Stage::Answered, None) => {
                (known.stage, known.since) = (Stage::Declined, now);
                None
            }
            (Stage::Rings | Stage::Answered, Some(event)) => {
                let known = self.known.remove(at);
                self.settle(&known, now);
                Some(Do::Decline(known.chat, event))
            }
            (Stage::Joins | Stage::On { .. }, _) => {
                let known = self.known.remove(at);
                self.settle(&known, now);
                Some(Do::Leave)
            }
            (Stage::Declined, _) => None,
        }
    }

    /// Somebody muted it there, or the other way round.
    pub fn muted(&mut self, id: Id, on: bool, now: Millis) -> Option<Do> {
        let known = self.known.iter_mut().find(|known| known.id == id)?;
        let Stage::On { muted, waits } = &mut known.stage else {
            known.muted = Some(on);
            return None;
        };
        if std::mem::replace(muted, on) == on {
            return None;
        }
        *waits = Some(now + MUTES);
        Some(Do::Mute(on))
    }

    /// The phone has forgotten all of them.
    pub fn reset(&mut self) -> Option<Do> {
        let inside = |known: &Known| matches!(known.stage, Stage::Joins | Stage::On { .. });
        let leaves = self.known.iter().any(inside);
        self.known.clear();
        leaves.then_some(Do::Leave)
    }

    /// Compares it with what the chats say. `new` makes a name for a call.
    pub fn look(
        &mut self,
        invited: &[Invited],
        current: Option<&Now>,
        now: Millis,
        mut new: impl FnMut() -> Id,
    ) -> Vec<Do> {
        let mut all = Vec::new();
        self.settled.retain(|_, until| now < *until);
        self.over.retain(|(_, until)| now < *until);
        for mut known in std::mem::take(&mut self.known) {
            let invite = invited.iter().find(|invited| invited.rings && invited.chat == known.chat);
            if let Some(invite) = invite {
                known.event.get_or_insert_with(|| invite.event.clone());
            }
            let mine = current.filter(|current| current.chat == known.chat);
            if known.look(invite.is_some(), mine, now, &mut all) {
                self.known.push(known);
            } else {
                self.settle(&known, now);
            }
        }
        for call in invited {
            let old = self.shows(&call.chat) || self.settled.contains_key(&call.event);
            let here = current.is_some_and(|current| current.chat == call.chat);
            if !call.rings || call.muted || old || here {
                continue;
            }
            let id = new();
            self.add(call.chat.clone(), Some(call.event.clone()), now + 60_000, id, now);
            all.push(Do::Show(id, Shown { from: call.from.name.to_string(), video: call.video }));
        }
        all
    }

    fn add(&mut self, chat: ChatId, event: Option<Arc<str>>, until: Millis, id: Id, now: Millis) {
        self.known.push(Known {
            id,
            chat,
            event,
            stage: Stage::Rings,
            muted: None,
            since: now,
            until,
        });
    }
}

impl Known {
    fn answer(&mut self) -> Option<Do> {
        let Some(event) = &self.event else {
            self.stage = Stage::Answered;
            return None;
        };
        self.stage = Stage::Joins;
        Some(Do::Answer(self.chat.clone(), event.clone()))
    }

    /// Whether there is anything left of it.
    fn look(&mut self, waits: bool, current: Option<&Now>, now: Millis, all: &mut Vec<Do>) -> bool {
        let late = |longest| now >= self.since + longest;
        match (&mut self.stage, current) {
            // Pressed in the app.
            (Stage::Rings, Some(current)) => {
                self.stage = Stage::On { muted: current.muted, waits: None };
                all.push(Do::AnswerThere(self.id));
                true
            }
            // Until it is known it may still come, and after that it is over when it is gone.
            (Stage::Rings, None) => {
                let there = if self.event.is_some() { waits } else { !late(COMES) };
                if !there {
                    all.push(Do::Over(self.id));
                }
                there
            }
            (Stage::Answered | Stage::Joins, Some(current)) => {
                let there = self.muted.take();
                let muted = there.unwrap_or(current.muted);
                let waits = (muted != current.muted).then_some(now + MUTES);
                self.stage = Stage::On { muted, waits };
                if muted != current.muted {
                    all.push(Do::Mute(muted));
                } else if muted != there.unwrap_or(false) {
                    all.push(Do::MuteThere(self.id, muted));
                }
                true
            }
            (Stage::Answered, None) if self.event.is_some() => {
                self.since = now;
                all.extend(self.answer());
                true
            }
            (Stage::Answered, None) => {
                let there = !late(COMES);
                if !there {
                    all.push(Do::Over(self.id));
                }
                there
            }
            (Stage::Joins, None) => {
                let there = !late(BEGINS);
                if !there {
                    all.push(Do::Over(self.id));
                }
                there
            }
            (Stage::On { muted, waits }, Some(current)) => {
                if *muted == current.muted {
                    *waits = None;
                } else if waits.is_none_or(|until| now >= until) {
                    (*muted, *waits) = (current.muted, None);
                    all.push(Do::MuteThere(self.id, current.muted));
                }
                true
            }
            (Stage::On { .. }, None) => {
                all.push(Do::Over(self.id));
                false
            }
            (Stage::Declined, _) => match &self.event {
                Some(event) => {
                    all.push(Do::Decline(self.chat.clone(), event.clone()));
                    false
                }
                None => !late(COMES),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spjallapp_model::Person;

    const A: Id = [1; 16];
    const B: Id = [2; 16];

    fn call(chat: &str, event: &str) -> Invited {
        let anna = Person { id: "@anna:x".into(), name: "Anna".into(), picture: None };
        Invited {
            chat: chat.into(),
            event: event.into(),
            title: "".into(),
            from: anna,
            video: true,
            rings: true,
            muted: false,
        }
    }

    fn here(chat: &str, muted: bool) -> Now {
        Now { chat: chat.into(), muted }
    }

    fn shown() -> Shown {
        Shown { from: "Anna".into(), video: true }
    }

    #[test]
    fn muted_there_before_the_app_is_in_the_call() {
        for before in [true, false] {
            let mut calls = Ringing::default();
            calls.pushed("a".into(), 60_000, A, 0);
            calls.answered(A, 100);
            if before {
                assert_eq!(calls.muted(A, true, 150), None);
            }
            calls.look(&[call("a", "$1")], None, 200, || B);
            if !before {
                assert_eq!(calls.muted(A, true, 150), None);
            }
            let now = calls.look(&[], Some(&here("a", false)), 300, || B);
            assert_eq!(now, [Do::Mute(true)]);
            let slow = calls.look(&[], Some(&here("a", false)), 310, || B);
            assert_eq!(slow, [], "the app has not come to it yet");
            assert_eq!(calls.look(&[], Some(&here("a", true)), 400, || B), []);
        }
    }

    #[test]
    fn apple_is_first() {
        let mut calls = Ringing::default();
        assert_eq!(calls.pushed("a".into(), 60_000, A, 0), (A, true));
        assert_eq!(calls.pushed("a".into(), 60_000, B, 1), (A, true), "twice is once");
        assert_eq!(calls.look(&[], None, 100, || B), [], "the app is still starting");
        assert!(calls.shows(&"a".into()));
        assert_eq!(calls.look(&[call("a", "$1")], None, 900, || B), []);
        assert_eq!(calls.answered(A, 1000), (true, Some(Do::Answer("a".into(), "$1".into()))));
        assert_eq!(calls.look(&[], None, 1100, || B), [], "it is being joined");
        assert_eq!(calls.look(&[], Some(&here("a", false)), 1200, || B), []);
        assert_eq!(calls.look(&[], Some(&here("a", true)), 1300, || B), [Do::MuteThere(A, true)]);
        assert_eq!(calls.muted(A, true, 1310), None, "that is what we said");
        assert_eq!(calls.muted(A, false, 1320), Some(Do::Mute(false)));
        assert_eq!(calls.look(&[], Some(&here("a", false)), 1400, || B), []);
        assert_eq!(calls.look(&[], None, 1500, || B), [Do::Over(A)], "the other hung up");
        assert!(!calls.waits());
    }

    #[test]
    fn the_chat_is_first() {
        let mut calls = Ringing::default();
        let all = [call("a", "$1")];
        assert_eq!(calls.look(&all, None, 0, || A), [Do::Show(A, shown())]);
        assert_eq!(calls.look(&all, None, 1, || B), []);
        assert_eq!(calls.pushed("a".into(), 60_000, B, 2), (A, true));
        // Given up, or answered on another device.
        assert_eq!(calls.look(&[], None, 3, || B), [Do::Over(A)]);
        assert_eq!(calls.pushed("a".into(), 60_500, B, 4), (B, false), "Apple was slow");
        assert!(calls.pushed("a".into(), 70_000, B, 4).1, "called again");
        assert_eq!(calls.look(&[call("a", "$2")], None, 5, || A), []);
        assert_eq!(calls.look(&[], None, 6, || A), [Do::Over(B)]);
        assert_eq!(calls.look(&[call("a", "$3")], None, 7, || B), [Do::Show(B, shown())]);
    }

    #[test]
    fn pressed_before_the_chat_knows() {
        let mut calls = Ringing::default();
        calls.pushed("a".into(), 60_000, A, 0);
        assert_eq!(calls.answered(A, 500), (true, None));
        assert_eq!(calls.look(&[], None, 600, || B), []);
        let answer = Do::Answer("a".into(), "$1".into());
        assert_eq!(calls.look(&[call("a", "$1")], None, 3000, || B), [answer]);
        assert_eq!(calls.look(&[], Some(&here("a", false)), 3100, || B), []);
        assert_eq!(calls.ended(A, 9000), Some(Do::Leave));

        let mut calls = Ringing::default();
        calls.pushed("a".into(), 60_000, A, 0);
        assert_eq!(calls.ended(A, 500), None);
        let decline = Do::Decline("a".into(), "$1".into());
        assert_eq!(calls.look(&[call("a", "$1")], None, 3000, || B), [decline]);
        assert_eq!(calls.look(&[call("a", "$1")], None, 3001, || B), [], "it is not shown again");
        assert!(!calls.waits());
    }

    #[test]
    fn a_call_that_never_comes() {
        let mut calls = Ringing::default();
        calls.pushed("a".into(), 60_000, A, 0);
        assert_eq!(calls.look(&[], None, COMES - 1, || B), []);
        assert_eq!(calls.look(&[], None, COMES, || B), [Do::Over(A)]);
        let mut calls = Ringing::default();
        calls.pushed("a".into(), 60_000, A, 0);
        calls.answered(A, 5000);
        assert_eq!(calls.look(&[], None, 5000 + COMES, || B), [Do::Over(A)]);
        let mut calls = Ringing::default();
        calls.pushed("a".into(), 60_000, A, 0);
        calls.ended(A, 5000);
        assert_eq!(calls.look(&[], None, 5000 + COMES, || B), []);
        assert!(!calls.waits());
        assert_eq!(calls.answered(A, 1), (false, None));
        // It could not be joined.
        let mut calls = Ringing::default();
        calls.pushed("a".into(), 60_000, A, 0);
        calls.look(&[call("a", "$1")], None, 1, || B);
        calls.answered(A, 2);
        assert_eq!(calls.look(&[], None, 2 + BEGINS, || B), [Do::Over(A)]);
    }

    #[test]
    fn declined_and_pressed_in_the_app() {
        let mut calls = Ringing::default();
        let all = [call("a", "$1")];
        calls.look(&all, None, 0, || A);
        assert_eq!(calls.ended(A, 1), Some(Do::Decline("a".into(), "$1".into())));
        assert_eq!(calls.look(&all, None, 2, || B), []);

        let mut calls = Ringing::default();
        calls.look(&all, None, 0, || A);
        let now = here("a", false);
        assert_eq!(calls.look(&all, Some(&now), 1, || B), [Do::AnswerThere(A)]);
        assert_eq!(calls.answered(A, 2), (true, None), "the phone does as it was told");
        assert_eq!(calls.look(&[], Some(&now), 3, || B), []);
        assert_eq!(calls.ended(A, 4), Some(Do::Leave));
    }

    #[test]
    fn what_the_phone_does_not_show_and_what_does_not_ring() {
        let mut calls = Ringing::default();
        let all = [call("a", "$1")];
        calls.look(&all, None, 0, || A);
        calls.refused(A);
        assert!(!calls.shows(&"a".into()));
        assert_eq!(calls.look(&all, None, 1, || B), [], "the app shows it");

        let (mut muted, mut group) = (call("b", "$2"), call("c", "$3"));
        (muted.muted, group.rings) = (true, false);
        assert_eq!(calls.look(&[muted, group], None, 2, || B), []);
        // Another one while we are in a call, and the phone forgets everything.
        let now = here("a", false);
        assert_eq!(calls.look(&[call("d", "$4")], Some(&now), 3, || B), [Do::Show(B, shown())]);
        assert_eq!(calls.reset(), None);
        let mut calls = Ringing::default();
        calls.pushed("a".into(), 60_000, A, 0);
        calls.look(&[], Some(&now), 4, || B);
        assert_eq!(calls.reset(), Some(Do::Leave));
    }
}
