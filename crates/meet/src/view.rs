//! What the app shows of calls, and what it can ask for. Plain data, except the videos.

use std::collections::BTreeMap;
use std::sync::Arc;

use spjallapp_call::webrtc::video_track::RtcVideoTrack;
use spjallapp_model::{ChatId, Millis, PersonId};

#[derive(Clone, Debug, PartialEq)]
pub enum CallAsk {
    /// Starts a call, which rings in a private chat and is told of in a group. When there is one
    /// already, joins that.
    Start {
        chat: ChatId,
        video: bool,
    },
    /// Joins the call that is on, without the camera.
    Join(ChatId),
    /// Joins the call that [`Invite::event`] is about, with the camera if it is a video call. When
    /// that invitation is over, nothing happens: the call we are in goes on.
    Answer {
        chat: ChatId,
        event: Arc<str>,
    },
    Decline {
        chat: ChatId,
        event: Arc<str>,
    },
    Leave,
    /// True turns the microphone off.
    Mute(bool),
    Camera(bool),
    Share(bool),
    /// Has a camera that is on stopped, and the one opened that is chosen now: see
    /// [`crate::Media::choose`].
    OtherCamera,
    /// Forgets how the last call ended, and what went wrong.
    Dismiss,
}

/// All that is known of calls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallsView {
    /// The chats that have a call now.
    pub chats: Arc<BTreeMap<ChatId, Ongoing>>,
    /// The call this device is in.
    pub current: Option<Arc<Current>>,
    /// Calls somebody wants us in and that we have neither joined nor declined, on any device.
    pub invites: Arc<Vec<Invite>>,
    /// How the last call of this device ended. Until [`CallAsk::Dismiss`] or the next call.
    pub ended: Option<Ended>,
}

/// A call in a chat, whether or not we are in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ongoing {
    /// Everybody once, however many devices they are in it with, the first first.
    pub who: Vec<PersonId>,
    pub since: Millis,
    pub video: bool,
    /// We are in it on another device.
    pub elsewhere: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Invite {
    pub chat: ChatId,
    /// Which invitation it is: another one in the same chat is another call.
    pub event: Arc<str>,
    pub from: PersonId,
    pub video: bool,
    /// Ring for it; else only say it, once.
    pub rings: bool,
    /// It is over then at the latest.
    pub until: Millis,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Current {
    pub chat: ChatId,
    pub stage: Stage,
    /// We first, then the others as they came.
    pub people: Vec<Somebody>,
    /// The microphone is off, or does not work.
    pub muted: bool,
    /// Whether the camera and the screen are on, or being turned on.
    pub camera: bool,
    pub sharing: bool,
    /// What went wrong with the microphone, the camera or the screen, in the system's words. Also
    /// when one stops by itself later on, which turns it off.
    pub trouble: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Joining,
    /// It rings where the other is.
    Calling,
    On {
        since: Millis,
    },
    /// The connection was lost and is being tried again.
    Lost,
}

/// One device in the call.
#[derive(Clone, Debug, PartialEq)]
pub struct Somebody {
    /// Stays the same while they are in the call.
    pub id: Arc<str>,
    pub person: PersonId,
    pub mine: bool,
    pub muted: bool,
    pub speaking: bool,
    pub link: Link,
    /// This person has other keys than before, and nobody has said yet that this is all right. They
    /// are heard and seen, as in the chat, where it is said and settled in the same way: whoever has
    /// lost all devices and started over is in calls again at once. Whom we had compared codes with
    /// is `Untrusted` until that is done again. Never by link.
    pub changed: bool,
    pub camera: Option<Video>,
    pub screen: Option<Video>,
}

/// Whether somebody can be heard and seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Ok,
    /// Not connected to the call's server yet.
    Coming,
    /// What they send cannot be decrypted yet.
    WaitingForKey,
    /// Their device is not signed by them, so it could be anybody's: it gets no key from us, and
    /// is neither heard nor seen.
    Untrusted,
}

/// A video to show. The pictures come from `NativeVideoStream::new(video.track.clone())`.
#[derive(Clone)]
pub struct Video {
    /// Another one is another video.
    pub id: Arc<str>,
    pub track: RtcVideoTrack,
}

impl PartialEq for Video {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Debug for Video {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Video({})", self.id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub chat: ChatId,
    pub why: Why,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Left,
    Declined,
    NoAnswer,
    /// It could not be made to ring.
    NotReached,
    /// The other hung up.
    OtherLeft,
    /// There was nobody in it any more.
    Nobody,
    /// The connection was lost and did not come back.
    Lost,
    /// Calls are only in encrypted chats.
    NotEncrypted,
    /// This person may not start calls in this chat.
    NotAllowed,
    /// In words for the log, not for people.
    Failed(Arc<str>),
}
