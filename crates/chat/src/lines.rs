//! Turns what the Matrix SDK keeps of a chat into the lines that are shown.

use crate::files::Files;
use crate::send::{FORWARDED, my_reactions};
use crate::words::{self, Event};
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk::ruma::events::room::message::{GalleryItemType, MessageType};
use matrix_sdk::ruma::events::{MessageLikeEventType, StateEventContentChange};
use matrix_sdk::ruma::{EventId, OwnedEventId, OwnedUserId, UserId};
use matrix_sdk_base::crypto::types::events::UtdCause;
use matrix_sdk_ui::timeline::{
    AnyOtherStateEventContentChange as State, EventSendState, EventTimelineItem, MembershipChange,
    MsgLikeContent, MsgLikeKind, Profile, TimelineDetails, TimelineEventShieldState,
    TimelineEventShieldStateCode as Shield, TimelineItem, TimelineItemContent, TimelineItemKind,
    VirtualTimelineItem,
};
use serde_json::Value;
use spjallapp_model::{
    Album, Body, File, LineId, Message, Millis, PastCall, Person, Quote, Reaction, Reader, Row,
    Sent, What,
};
use std::collections::HashMap;
use std::sync::Arc;

pub struct Maker<'a> {
    pub files: &'a Files,
    pub me: &'a UserId,
    /// Everybody who is or was in the chat, as far as known.
    pub people: &'a HashMap<OwnedUserId, Person>,
    /// Who has read what is not shown.
    pub quiet: bool,
    pub calls: &'a HashMap<Arc<str>, PastCall>,
    /// What is marked, as the server calls it.
    pub starred: &'a dyn Fn(&EventId) -> bool,
    pub pinned: &'a [OwnedEventId],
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
pub fn summary(content: &TimelineItemContent) -> Option<Arc<str>> {
    summary_of(content.as_msglike()?)
}

fn summary_of(content: &MsgLikeContent) -> Option<Arc<str>> {
    Some(match &content.kind {
        MsgLikeKind::Message(message) => return in_short(message.msgtype()),
        MsgLikeKind::Sticker(sticker) => sticker.content().body.as_str().into(),
        MsgLikeKind::Poll(_) => words::poll(),
        MsgLikeKind::Redacted => words::deleted(),
        MsgLikeKind::UnableToDecrypt(_) => words::locked(),
        MsgLikeKind::LiveLocation(_) => words::place(),
        MsgLikeKind::Other(_) => return None,
    })
}

/// The same for the message itself.
pub fn in_short(message: &MessageType) -> Option<Arc<str>> {
    Some(match message {
        MessageType::Image(it) => it.caption().map_or_else(|| words::picture(), Into::into),
        MessageType::Video(it) => it.caption().map_or_else(|| words::video(), Into::into),
        MessageType::Audio(it) => it.caption().map_or_else(|| words::sound(), Into::into),
        MessageType::File(it) => it.caption().unwrap_or(it.filename()).into(),
        MessageType::Gallery(it) => match it.body.trim() {
            "" => album_in_short(&it.itemtypes),
            caption => caption.into(),
        },
        MessageType::Location(_) => words::place(),
        MessageType::VerificationRequest(_) => return None,
        // The list shows one line of it.
        _ => message.body().split_whitespace().collect::<Vec<_>>().join(" ").into(),
    })
}

fn album_in_short(all: &[GalleryItemType]) -> Arc<str> {
    let count = |of: fn(&GalleryItemType) -> bool| all.iter().filter(|one| of(one)).count();
    let pictures = count(|one| matches!(one, GalleryItemType::Image(_)));
    let videos = count(|one| matches!(one, GalleryItemType::Video(_)));
    match (pictures, videos, all.len()) {
        (1, 0, 1) => words::picture(),
        (0, 1, 1) => words::video(),
        (pictures, videos, all) => words::album(pictures, videos, all - pictures - videos),
    }
}

/// One of an album, as the message that it would be by itself.
pub fn alone(item: &GalleryItemType) -> Option<MessageType> {
    Some(match item.clone() {
        GalleryItemType::Image(it) => MessageType::Image(it),
        GalleryItemType::Video(it) => MessageType::Video(it),
        GalleryItemType::Audio(it) => MessageType::Audio(it),
        GalleryItemType::File(it) => MessageType::File(it),
        _ => return None,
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
            // Where the new ones begin is said by `OpenChat::unread`: this one never goes away.
            TimelineItemKind::Virtual(
                VirtualTimelineItem::ReadMarker | VirtualTimelineItem::TimelineStart,
            ) => return None,
            TimelineItemKind::Event(event) => match event.content() {
                TimelineItemContent::MsgLike(content) => {
                    answers = content.in_reply_to.as_ref().map(|reply| reply.event_id.clone());
                    What::Message(Arc::new(self.message(event, content)?))
                }
                content => {
                    let call = event.event_id().and_then(|id| self.calls.get(id.as_str()));
                    match call {
                        Some(call) => What::Call(Arc::new(call.clone())),
                        None => What::Event {
                            at: event.timestamp().get().into(),
                            text: self.event(event, content)?,
                        },
                    }
                }
            },
        };
        let row = Row { id: LineId::from(item.unique_id().0.as_str()), what };
        Some(Made { row, answers })
    }

    pub fn person(&self, id: &UserId) -> Person {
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
                body(self.files, message.msgtype())?
            }
            MsgLikeKind::Sticker(sticker) => Body::Unknown(sticker.content().body.as_str().into()),
            MsgLikeKind::Poll(poll) => {
                Body::Unknown(poll.fallback_text().map_or_else(|| words::poll(), Into::into))
            }
            MsgLikeKind::LiveLocation(_) => Body::Unknown(words::place()),
            MsgLikeKind::Redacted => Body::Deleted,
            MsgLikeKind::UnableToDecrypt(locked) => {
                Body::Locked(self.why_locked(locked.utd_cause().unwrap_or_default()))
            }
            MsgLikeKind::Other(_) => Body::Unknown(words::unknown()),
        };
        let reply = content.in_reply_to.as_ref().map(|reply| match &reply.event {
            TimelineDetails::Ready(quoted) => Quote {
                line: None,
                from: name(&quoted.sender, &quoted.sender_profile),
                text: summary(&quoted.content).unwrap_or_default(),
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
            .iter()
            .filter(|(id, _)| !self.quiet && *id != self.me && *id != event.sender())
            .map(|(id, receipt)| Reader {
                who: self.person(id),
                at: receipt.ts.map(|at| at.get().into()),
            })
            .collect();
        let gone = matches!(body, Body::Deleted);
        let is = |marked: &dyn Fn(&EventId) -> bool| event.event_id().is_some_and(marked);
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
            read: Arc::default(),
            received: Arc::default(),
            doubt: self.doubt(event, &body),
            can_edit: event.is_editable(),
            can_delete: event.is_own() && !gone,
            starred: !gone && is(self.starred),
            pinned: !gone && is(&|id| self.pinned.iter().any(|pinned| pinned == id)),
            forwarded: !gone && is_forwarded(event),
            body,
        })
    }

    fn sent(&self, event: &EventTimelineItem) -> Sent {
        let states = [event.send_state(), event.edit_send_state(), event.redaction_send_state()];
        let mut sent = Sent::Yes;
        for state in states.into_iter().flatten() {
            match state {
                EventSendState::NotSentYet { progress } => {
                    sent = Sent::Sending(progress.as_ref().and_then(|progress| {
                        // Of an album this is said of each by itself.
                        let all = event.content().as_message().map_or(1, |message| {
                            match message.msgtype() {
                                MessageType::Gallery(it) => it.itemtypes.len().max(1),
                                _ => 1,
                            }
                        });
                        let (before, progress) = (progress.index, &progress.progress);
                        let part = progress.current as f32 / progress.total.max(1) as f32;
                        (progress.total > 0).then_some((before as f32 + part) / all as f32)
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
                    words::changed_people(&names.join(", "))
                }
                _ => words::unconfirmed_sender(),
            };
        }
        words::error(&anyhow::Error::from(error.clone()))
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
            Shield::SentInClear => Some(words::not_encrypted()),
            Shield::UnknownDevice | Shield::UnsignedDevice => Some(words::stranger_device()),
            Shield::VerificationViolation => Some(words::changed_person()),
            Shield::AuthenticityNotGuaranteed | Shield::MismatchedSender => Some(words::doubtful()),
        }
    }

    fn why_locked(&self, cause: UtdCause) -> Arc<str> {
        match cause {
            UtdCause::SentBeforeWeJoined => words::before_me(),
            UtdCause::VerificationViolation => words::changed_person(),
            UtdCause::UnsignedDevice | UtdCause::UnknownDevice => words::stranger_device(),
            UtdCause::HistoricalMessageAndBackupIsDisabled => words::no_backup(),
            UtdCause::HistoricalMessageAndDeviceIsUnverified
            | UtdCause::WithheldForUnverifiedOrInsecureDevice => words::needs_confirming(),
            _ => words::key_missing(),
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
                .tell()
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
                    Event::NewName(&old, &new).tell()
                } else {
                    change.avatar_url_change()?;
                    Event::NewPicture(&who).tell()
                }
            }
            TimelineItemContent::OtherState(state) => match state.content() {
                State::RoomCreate(_) => Event::Started(&who).tell(),
                State::RoomName(StateEventContentChange::Original { content, .. }) => {
                    if content.name.is_empty() {
                        return None;
                    }
                    Event::Named(&who, &content.name).tell()
                }
                State::RoomAvatar(_) => Event::Pictured(&who).tell(),
                State::RoomTopic(_) => Event::Described(&who).tell(),
                State::RoomPinnedEvents(StateEventContentChange::Original {
                    content,
                    prev_content,
                }) => {
                    let before = prev_content.as_ref().and_then(|before| before.pinned.as_ref());
                    let before = before.map_or(0, Vec::len);
                    if content.pinned.len() <= before {
                        return None;
                    }
                    Event::PinnedMessage(&who).tell()
                }
                _ => return None,
            },
            TimelineItemContent::CallInvite | TimelineItemContent::RtcNotification { .. } => {
                Event::CallStarted(&who).tell()
            }
            // How calls ring has changed since the SDK learned to read it. What
            // is not encrypted may be the server's own making.
            TimelineItemContent::FailedToParseMessageLike { event_type, .. }
                if *event_type == MessageLikeEventType::RtcNotification
                    && event.encryption_info().is_some()
                    && rings(event) =>
            {
                Event::CallStarted(&who).tell()
            }
            _ => return None,
        };
        Some(told)
    }
}

impl Event<'_> {
    fn tell(&self) -> Arc<str> {
        words::event(self)
    }
}

/// Nothing for what has its own window.
pub fn body(files: &Files, message: &MessageType) -> Option<Body> {
    Some(match message {
        MessageType::Text(text) => Body::Text(text.body.as_str().into()),
        MessageType::Notice(text) => Body::Text(text.body.as_str().into()),
        MessageType::Emote(text) => Body::Emote(text.body.as_str().into()),
        MessageType::Image(it) => {
            let info = it.info.as_deref();
            Body::Picture(File {
                bytes: info.and_then(|info| info.size).map(Into::into),
                size: size(info.and_then(|info| info.width.zip(info.height))),
                ..file(files, &it.source, it.filename(), it.caption())
            })
        }
        MessageType::Video(it) => {
            let info = it.info.as_deref();
            Body::Video(File {
                bytes: info.and_then(|info| info.size).map(Into::into),
                size: size(info.and_then(|info| info.width.zip(info.height))),
                millis: info.and_then(|info| info.duration).map(millis),
                ..file(files, &it.source, it.filename(), it.caption())
            })
        }
        MessageType::Audio(it) => {
            let info = it.info.as_deref();
            Body::Sound(File {
                bytes: info.and_then(|info| info.size).map(Into::into),
                millis: info.and_then(|info| info.duration).map(millis),
                ..file(files, &it.source, it.filename(), it.caption())
            })
        }
        MessageType::File(it) => Body::File(File {
            bytes: it.info.as_deref().and_then(|info| info.size).map(Into::into),
            ..file(files, &it.source, it.filename(), it.caption())
        }),
        MessageType::Gallery(it) => {
            let all = it.itemtypes.iter().filter_map(|one| body(files, &alone(one)?)).collect();
            let caption = Some(it.body.trim()).filter(|text| !text.is_empty());
            Body::Album(Arc::new(Album { all, caption: caption.map(Into::into) }))
        }
        MessageType::Location(_) => Body::Unknown(words::place()),
        // Comparing pictures has its own window.
        MessageType::VerificationRequest(_) => return None,
        other => Body::Unknown(other.body().into()),
    })
}

fn file(files: &Files, source: &MediaSource, name: &str, caption: Option<&str>) -> File {
    File {
        media: files.note(source),
        name: name.into(),
        caption: caption.map(Into::into),
        bytes: None,
        size: None,
        millis: None,
    }
}

/// All that a message says, for somebody who cannot see it.
pub fn told(content: &TimelineItemContent) -> Option<String> {
    let content = content.as_msglike()?;
    let MsgLikeKind::Message(message) = &content.kind else {
        return summary_of(content).map(|text| text.to_string());
    };
    Some(told_of(message.msgtype()))
}

fn told_of(message: &MessageType) -> String {
    let file = |kind: Arc<str>, name: &str, caption: Option<&str>| match caption {
        Some(caption) => format!("[{kind}: {name}] {caption}"),
        None => format!("[{kind}: {name}]"),
    };
    match message {
        MessageType::Gallery(it) => {
            let all = it.itemtypes.iter().filter_map(|one| Some(told_of(&alone(one)?)));
            let caption = (!it.body.is_empty()).then(|| it.body.clone());
            all.chain(caption).collect::<Vec<_>>().join(" ")
        }
        MessageType::Image(it) => file(words::picture(), it.filename(), it.caption()),
        MessageType::Video(it) => file(words::video(), it.filename(), it.caption()),
        MessageType::Audio(it) => file(words::sound(), it.filename(), it.caption()),
        MessageType::File(it) => file(words::file(), it.filename(), it.caption()),
        other => other.body().to_owned(),
    }
}

fn is_forwarded(event: &EventTimelineItem) -> bool {
    // What is still on its way here is mine, and says so when it is sent.
    let content = event.latest_json().and_then(|raw| raw.get_field::<Value>("content").ok()?);
    content.is_some_and(|content| content[FORWARDED] == true)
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
    let content = event.latest_json().and_then(|raw| raw.get_field::<Value>("content").ok()?);
    content.is_some_and(|content| content.get("lifetime").is_some())
}
