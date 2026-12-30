//! Turns what the Matrix SDK keeps of a chat into the lines that are shown.

use crate::files::Files;
use crate::send::my_reactions;
use crate::words::{Event, Words};
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk::ruma::events::room::message::MessageType;
use matrix_sdk::ruma::events::{MessageLikeEventType, StateEventContentChange};
use matrix_sdk::ruma::{OwnedEventId, OwnedUserId, UserId};
use matrix_sdk_base::crypto::types::events::UtdCause;
use matrix_sdk_ui::timeline::{
    AnyOtherStateEventContentChange as State, EventSendState, EventTimelineItem, MembershipChange,
    MsgLikeContent, MsgLikeKind, Profile, TimelineDetails, TimelineEventShieldState,
    TimelineEventShieldStateCode as Shield, TimelineItem, TimelineItemContent, TimelineItemKind,
    VirtualTimelineItem,
};
use spjallapp_model::{
    Body, File, LineId, Message, Millis, Person, Quote, Reaction, Row, Sent, What,
};
use std::collections::HashMap;
use std::sync::Arc;

pub struct Maker<'a> {
    pub words: Words,
    pub files: &'a Files,
    pub me: &'a UserId,
    /// Everybody who is or was in the chat, as far as known.
    pub people: &'a HashMap<OwnedUserId, Person>,
}

/// A line, and the message it answers if it does.
#[derive(Clone)]
pub struct Made {
    pub row: Row,
    pub answers: Option<OwnedEventId>,
}

/// The name in a profile, or what there is.
pub fn name(id: &UserId, profile: &TimelineDetails<Profile>) -> Arc<str> {
    match profile {
        TimelineDetails::Ready(Profile { display_name: Some(name), .. }) => name.as_str().into(),
        _ => id.localpart().into(),
    }
}

/// A message in a few words, for the list of chats and for quotes.
pub fn summary(words: Words, content: &TimelineItemContent) -> Option<Arc<str>> {
    let content = content.as_msglike()?;
    Some(match &content.kind {
        MsgLikeKind::Message(message) => return in_short(words, message.msgtype()),
        MsgLikeKind::Sticker(sticker) => sticker.content().body.as_str().into(),
        MsgLikeKind::Poll(_) => words.poll(),
        MsgLikeKind::Redacted => words.deleted(),
        MsgLikeKind::UnableToDecrypt(_) => words.locked(),
        MsgLikeKind::LiveLocation(_) => words.place(),
        MsgLikeKind::Other(_) => return None,
    })
}

/// The same for the message itself.
pub fn in_short(words: Words, message: &MessageType) -> Option<Arc<str>> {
    Some(match message {
        MessageType::Image(it) => it.caption().map_or_else(|| words.picture(), Into::into),
        MessageType::Video(it) => it.caption().map_or_else(|| words.video(), Into::into),
        MessageType::Audio(it) => it.caption().map_or_else(|| words.sound(), Into::into),
        MessageType::File(it) => it.caption().unwrap_or(it.filename()).into(),
        MessageType::Location(_) => words.place(),
        MessageType::VerificationRequest(_) => return None,
        // The list shows one line of it.
        _ => message.body().split_whitespace().collect::<Vec<_>>().join(" ").into(),
    })
}

impl Maker<'_> {
    /// Nothing for things that are not shown.
    pub fn line(&self, item: &TimelineItem) -> Option<Made> {
        let mut answers = None;
        let what = match item.kind() {
            TimelineItemKind::Virtual(VirtualTimelineItem::DateDivider(at)) => {
                What::Day(at.get().into())
            }
            TimelineItemKind::Virtual(VirtualTimelineItem::ReadMarker) => What::New,
            TimelineItemKind::Virtual(VirtualTimelineItem::TimelineStart) => return None,
            TimelineItemKind::Event(event) => match event.content() {
                TimelineItemContent::MsgLike(content) => {
                    answers = content.in_reply_to.as_ref().map(|reply| reply.event_id.clone());
                    What::Message(Arc::new(self.message(event, content)?))
                }
                content => What::Event {
                    at: event.timestamp().get().into(),
                    text: self.event(event, content)?,
                },
            },
        };
        let row = Row { id: LineId::from(item.unique_id().0.as_str()), what };
        Some(Made { row, answers })
    }

    fn person(&self, id: &UserId) -> Person {
        self.people.get(id).cloned().unwrap_or_else(|| Person {
            id: id.as_str().into(),
            name: id.localpart().into(),
            picture: None,
        })
    }

    fn message(&self, event: &EventTimelineItem, content: &MsgLikeContent) -> Option<Message> {
        let from = match event.sender_profile() {
            TimelineDetails::Ready(profile) => Person {
                id: event.sender().as_str().into(),
                name: name(event.sender(), event.sender_profile()),
                picture: profile.avatar_url.clone().map(|uri| self.files.plain(uri)),
            },
            _ => self.person(event.sender()),
        };
        let mut edited = false;
        let body = match &content.kind {
            MsgLikeKind::Message(message) => {
                edited = message.is_edited();
                self.body(message.msgtype())?
            }
            MsgLikeKind::Sticker(sticker) => Body::Unknown(sticker.content().body.as_str().into()),
            MsgLikeKind::Poll(poll) => {
                Body::Unknown(poll.fallback_text().map_or_else(|| self.words.poll(), Into::into))
            }
            MsgLikeKind::LiveLocation(_) => Body::Unknown(self.words.place()),
            MsgLikeKind::Redacted => Body::Deleted,
            MsgLikeKind::UnableToDecrypt(locked) => {
                Body::Locked(self.why_locked(locked.utd_cause().unwrap_or_default()))
            }
            MsgLikeKind::Other(_) => Body::Unknown(self.words.unknown()),
        };
        let reply = content.in_reply_to.as_ref().map(|reply| match &reply.event {
            TimelineDetails::Ready(quoted) => Quote {
                line: None,
                from: name(&quoted.sender, &quoted.sender_profile),
                text: summary(self.words, &quoted.content).unwrap_or_default(),
            },
            _ => Quote { line: None, from: "".into(), text: "…".into() },
        });
        let reactions = event
            .reactions()
            .iter()
            .map(|(key, by)| Reaction {
                key: key.as_str().into(),
                who: by.keys().map(|id| self.person(id).name).collect(),
                mine: by.contains_key(self.me),
            })
            .collect();
        let seen = event
            .read_receipts()
            .keys()
            .filter(|id| *id != self.me && *id != event.sender())
            .map(|id| self.person(id))
            .collect();
        let gone = matches!(body, Body::Deleted);
        Some(Message {
            event: event.event_id().map(|id| id.as_str().into()),
            from,
            mine: event.is_own(),
            at: event.timestamp().get().into(),
            reply,
            reactions,
            edited,
            sent: self.sent(event),
            seen,
            doubt: self.doubt(event, &body),
            can_edit: event.is_editable(),
            can_delete: event.is_own() && !gone,
            body,
        })
    }

    fn body(&self, message: &MessageType) -> Option<Body> {
        Some(match message {
            MessageType::Text(text) => Body::Text(text.body.as_str().into()),
            MessageType::Notice(text) => Body::Text(text.body.as_str().into()),
            MessageType::Emote(text) => Body::Emote(text.body.as_str().into()),
            MessageType::Image(it) => {
                let info = it.info.as_deref();
                Body::Picture(File {
                    bytes: info.and_then(|info| info.size).map(Into::into),
                    size: size(info.and_then(|info| info.width.zip(info.height))),
                    ..self.file(&it.source, it.filename(), it.caption())
                })
            }
            MessageType::Video(it) => {
                let info = it.info.as_deref();
                Body::Video(File {
                    bytes: info.and_then(|info| info.size).map(Into::into),
                    size: size(info.and_then(|info| info.width.zip(info.height))),
                    millis: info.and_then(|info| info.duration).map(millis),
                    ..self.file(&it.source, it.filename(), it.caption())
                })
            }
            MessageType::Audio(it) => {
                let info = it.info.as_deref();
                Body::Sound(File {
                    bytes: info.and_then(|info| info.size).map(Into::into),
                    millis: info.and_then(|info| info.duration).map(millis),
                    ..self.file(&it.source, it.filename(), it.caption())
                })
            }
            MessageType::File(it) => Body::File(File {
                bytes: it.info.as_deref().and_then(|info| info.size).map(Into::into),
                ..self.file(&it.source, it.filename(), it.caption())
            }),
            MessageType::Location(_) => Body::Unknown(self.words.place()),
            // Comparing pictures has its own window.
            MessageType::VerificationRequest(_) => return None,
            other => Body::Unknown(other.body().into()),
        })
    }

    fn file(&self, source: &MediaSource, name: &str, caption: Option<&str>) -> File {
        File {
            media: self.files.note(source),
            name: name.into(),
            caption: caption.map(Into::into),
            bytes: None,
            size: None,
            millis: None,
        }
    }

    fn sent(&self, event: &EventTimelineItem) -> Sent {
        let states = [event.send_state(), event.edit_send_state(), event.redaction_send_state()];
        let mut sent = Sent::Yes;
        for state in states.into_iter().flatten() {
            match state {
                EventSendState::NotSentYet { progress } => {
                    sent = Sent::Sending(progress.as_ref().and_then(|progress| {
                        let progress = &progress.progress;
                        (progress.total > 0)
                            .then(|| progress.current as f32 / progress.total as f32)
                    }));
                }
                // It goes by itself when the server is there again.
                EventSendState::SendingFailed { is_recoverable: true, .. } => {
                    sent = Sent::Sending(None)
                }
                EventSendState::SendingFailed { error, .. } => {
                    return Sent::Failed(self.why_failed(error));
                }
                EventSendState::Sent { .. } => {}
            }
        }
        // Nobody waits for a reaction to go, but one that was refused holds up everything after it.
        for (_, state) in my_reactions(event, self.me) {
            if let EventSendState::SendingFailed { is_recoverable: false, error } = state {
                return Sent::Failed(self.why_failed(error));
            }
        }
        sent
    }

    fn why_failed(&self, error: &Arc<matrix_sdk::Error>) -> Arc<str> {
        use matrix_sdk_base::crypto::{OlmError, SessionRecipientCollectionError as Refused};
        if let matrix_sdk::Error::OlmError(olm) = &**error
            && let OlmError::SessionRecipientCollectionError(refused) = &**olm
        {
            return match refused {
                Refused::VerifiedUserChangedIdentity(who) => {
                    let names: Vec<_> = who.iter().map(|id| self.person(id).name).collect();
                    self.words.changed_people(&names.join(", "))
                }
                _ => self.words.unconfirmed_sender(),
            };
        }
        self.words.error(&anyhow::Error::from(error.clone()))
    }

    fn doubt(&self, event: &EventTimelineItem, body: &Body) -> Option<Arc<str>> {
        // A locked message says why it is locked.
        if matches!(body, Body::Deleted | Body::Locked(_)) {
            return None;
        }
        let (TimelineEventShieldState::Red { code } | TimelineEventShieldState::Grey { code }) =
            event.get_shield(true)
        else {
            return None;
        };
        match code {
            // Most people never compare pictures; the list of members says so.
            Shield::UnverifiedIdentity => None,
            Shield::SentInClear => Some(self.words.not_encrypted()),
            Shield::UnknownDevice | Shield::UnsignedDevice => Some(self.words.stranger_device()),
            Shield::VerificationViolation => Some(self.words.changed_person()),
            Shield::AuthenticityNotGuaranteed | Shield::MismatchedSender => {
                Some(self.words.doubtful())
            }
        }
    }

    fn why_locked(&self, cause: UtdCause) -> Arc<str> {
        match cause {
            UtdCause::SentBeforeWeJoined => self.words.before_me(),
            UtdCause::VerificationViolation => self.words.changed_person(),
            UtdCause::UnsignedDevice | UtdCause::UnknownDevice => self.words.stranger_device(),
            UtdCause::HistoricalMessageAndBackupIsDisabled => self.words.no_backup(),
            UtdCause::HistoricalMessageAndDeviceIsUnverified
            | UtdCause::WithheldForUnverifiedOrInsecureDevice => self.words.needs_confirming(),
            _ => self.words.key_missing(),
        }
    }

    fn event(&self, event: &EventTimelineItem, content: &TimelineItemContent) -> Option<Arc<str>> {
        let who = match event.sender_profile() {
            TimelineDetails::Ready(_) => name(event.sender(), event.sender_profile()),
            _ => self.person(event.sender()).name,
        };
        let told = match content {
            TimelineItemContent::MembershipChange(change) => {
                let whom = change
                    .display_name()
                    .map_or_else(|| self.person(change.user_id()).name, Into::into);
                match change.change()? {
                    MembershipChange::Joined | MembershipChange::InvitationAccepted => {
                        Event::Joined(&whom)
                    }
                    MembershipChange::Left => Event::Left(&whom),
                    MembershipChange::Invited => Event::Added(&who, &whom),
                    MembershipChange::Kicked
                    | MembershipChange::Banned
                    | MembershipChange::KickedAndBanned => Event::Removed(&who, &whom),
                    MembershipChange::InvitationRejected => Event::Declined(&whom),
                    MembershipChange::InvitationRevoked => Event::Uninvited(&who, &whom),
                    _ => return None,
                }
                .tell(self.words)
            }
            TimelineItemContent::ProfileChange(change) => {
                if let Some(name) = change.displayname_change() {
                    let old =
                        name.old.clone().unwrap_or_else(|| change.user_id().localpart().into());
                    let new =
                        name.new.clone().unwrap_or_else(|| change.user_id().localpart().into());
                    if old == new {
                        return None;
                    }
                    Event::NewName(&old, &new).tell(self.words)
                } else {
                    change.avatar_url_change()?;
                    Event::NewPicture(&who).tell(self.words)
                }
            }
            TimelineItemContent::OtherState(state) => match state.content() {
                State::RoomCreate(_) => Event::Started(&who).tell(self.words),
                State::RoomName(StateEventContentChange::Original { content, .. }) => {
                    if content.name.is_empty() {
                        return None;
                    }
                    Event::Named(&who, &content.name).tell(self.words)
                }
                State::RoomAvatar(_) => Event::Pictured(&who).tell(self.words),
                _ => return None,
            },
            TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
                Event::CallStarted(&who).tell(self.words)
            }
            // How calls ring has changed since the SDK learned to read it. What
            // is not encrypted may be the server's own making.
            TimelineItemContent::FailedToParseMessageLike { event_type, .. }
                if *event_type == MessageLikeEventType::RtcNotification
                    && event.encryption_info().is_some()
                    && rings(event) =>
            {
                Event::CallStarted(&who).tell(self.words)
            }
            _ => return None,
        };
        Some(told)
    }
}

impl Event<'_> {
    fn tell(&self, words: Words) -> Arc<str> {
        words.event(self)
    }
}

type UInt = matrix_sdk::ruma::UInt;

fn size(size: Option<(UInt, UInt)>) -> Option<(u32, u32)> {
    let (width, height) = size?;
    Some((u64::from(width).try_into().ok()?, u64::from(height).try_into().ok()?))
}

fn millis(duration: std::time::Duration) -> Millis {
    duration.as_millis().try_into().unwrap_or(Millis::MAX)
}

/// A ring is taken back with another one that has nothing in it.
fn rings(event: &EventTimelineItem) -> bool {
    let content =
        event.latest_json().and_then(|raw| raw.get_field::<serde_json::Value>("content").ok()?);
    content.is_some_and(|content| content.get("lifetime").is_some())
}
