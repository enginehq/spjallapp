//! What a window shows and what it can ask for: plain types that the chat side
//! fills in and the views read, so neither needs to know the other.
//!
//! The chat side owns one [`View`] and replaces it whole when something
//! changes; big parts are behind [`Arc`], so a copy is cheap. A window sends
//! back [`Ask`]s and never waits for an answer: the answer is the next `View`.

mod ask;
pub mod made_up;

pub use ask::{Ask, NewAccount};

use std::collections::HashMap;
use std::sync::Arc;

/// A chat's id as the server knows it, `!abc:example.org`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChatId(pub Arc<str>);

/// A person's id, `@anna:example.org`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PersonId(pub Arc<str>);

/// One line in an open chat. It stays the same when a message that is being
/// sent becomes a sent one, so a view can use it as its key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LineId(pub Arc<str>);

/// A picture, file or recording in a message, or somebody's picture.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaId(pub Arc<str>);

macro_rules! id {
    ($($name:ident)*) => { $(
        impl From<&str> for $name {
            fn from(id: &str) -> Self {
                Self(id.into())
            }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    )* };
}
id!(ChatId PersonId LineId MediaId);

/// Milliseconds since 1970, UTC.
pub type Millis = u64;

/// Everything a window needs to draw itself.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub stage: Stage,
    pub line: Line,
    /// Newest first.
    pub chats: Arc<Vec<Chat>>,
    pub open: Option<Arc<OpenChat>>,
    /// What [`Ask::FindPeople`] found, for the words it was asked with.
    pub found: Arc<Found>,
    /// Pictures and files that have been fetched or are on their way.
    pub media: Arc<HashMap<MediaId, Media>>,
    pub safety: Safety,
    /// Something went wrong that belongs to no line in a chat. Shown until
    /// [`Ask::Dismiss`].
    pub trouble: Option<Arc<str>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    /// Reading what is on disk; lasts a moment.
    #[default]
    Starting,
    SignedOut {
        /// An answer is on its way.
        busy: bool,
        /// Why the last try failed, in words for the person.
        why: Option<Arc<str>>,
    },
    Ready {
        me: Person,
        server: Arc<str>,
    },
}

/// Whether the server can be reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Line {
    #[default]
    Connecting,
    Online,
    /// Lost, and being tried again.
    Offline,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Person {
    pub id: PersonId,
    /// What they call themselves, or the first part of the id.
    pub name: Arc<str>,
    pub picture: Option<MediaId>,
}

/// A chat in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub id: ChatId,
    pub name: Arc<str>,
    pub picture: Option<MediaId>,
    pub kind: Kind,
    pub standing: Standing,
    /// Messages not read yet.
    pub unread: u32,
    /// Some of those name me.
    pub named: bool,
    pub muted: bool,
    pub last: Option<Last>,
    /// Somebody is in a call in this chat.
    pub call: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Two people.
    Private,
    Group,
}

/// My part in a chat.
#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    In,
    /// Asked to join; [`Ask::Accept`] or [`Ask::Decline`].
    Invited {
        by: Option<Person>,
    },
}

/// The newest message, for the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Last {
    pub at: Millis,
    /// Nobody for things that happened rather than were said.
    pub from: Option<Arc<str>>,
    pub mine: bool,
    pub text: Arc<str>,
}

/// The chat that is open.
#[derive(Clone, Debug)]
pub struct OpenChat {
    pub id: ChatId,
    pub name: Arc<str>,
    pub picture: Option<MediaId>,
    pub kind: Kind,
    /// Only false for a chat made by another app without encryption.
    pub encrypted: bool,
    pub members: Vec<Member>,
    /// Oldest first.
    pub lines: Arc<Vec<Row>>,
    pub older: Older,
    /// Who is writing now, not counting me.
    pub typing: Vec<Arc<str>>,
    pub call: Option<Call>,
    pub may: May,
}

/// What I am allowed to do in the open chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct May {
    pub invite: bool,
    pub remove: bool,
    pub rename: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub person: Person,
    /// Asked, but has not answered.
    pub invited: bool,
    pub admin: bool,
    pub trust: Trust,
}

/// How sure we are that a person is who they say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trust {
    /// Seen for the first time and the same since.
    #[default]
    Unchecked,
    /// We compared the pictures, [`Checking`].
    Checked,
    /// Their identity is not the one it was. Either they started over, or
    /// somebody is pretending.
    Changed,
}

/// Whether there is more to scroll back to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Older {
    #[default]
    More,
    Loading,
    /// The chat begins with the first line.
    Beginning,
}

/// Somebody is in a call in this chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub who: Vec<Person>,
    pub since: Millis,
    /// It is ringing for me: started just now, and I have not answered.
    pub ringing: bool,
}

/// One line in a chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: LineId,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// What follows was written on this day.
    Day(Millis),
    /// What follows is new since the last visit.
    New,
    /// Something that happened: "Anna added Bjorn".
    Event {
        at: Millis,
        text: Arc<str>,
    },
    Message(Arc<Message>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub from: Person,
    pub mine: bool,
    pub at: Millis,
    pub body: Body,
    pub reply: Option<Quote>,
    pub reactions: Vec<Reaction>,
    pub edited: bool,
    pub sent: Sent,
    /// Who has read this far, not counting me and the one who wrote it.
    pub seen: Vec<Person>,
    /// Why this may not be from who it says, in words for the person.
    pub doubt: Option<Arc<str>>,
    pub can_edit: bool,
    pub can_delete: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// Markdown, as it was typed.
    Text(Arc<str>),
    /// "/me waves": told about the one who wrote it.
    Emote(Arc<str>),
    Picture(File),
    Video(File),
    Sound(File),
    File(File),
    /// Taken back.
    Deleted,
    /// We do not have the key: why, in words for the person. It may still come.
    Locked(Arc<str>),
    /// Something this version does not know.
    Unknown(Arc<str>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub media: MediaId,
    pub name: Arc<str>,
    pub caption: Option<Arc<str>>,
    pub bytes: Option<u64>,
    /// Of a picture or video.
    pub size: Option<(u32, u32)>,
    /// Of a sound or video.
    pub millis: Option<u64>,
}

/// The message this one answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    /// The line it is on, if it is loaded.
    pub line: Option<LineId>,
    pub from: Arc<str>,
    pub text: Arc<str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub key: Arc<str>,
    pub who: Vec<Arc<str>>,
    pub mine: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Sent {
    /// On its way; a file says how much of it, 0 to 1.
    Sending(Option<f32>),
    /// Not sent: why. [`Ask::Again`] or [`Ask::Delete`].
    Failed(Arc<str>),
    Yes,
}

/// A picture or file. What was fetched is only ever in memory: on disk it is
/// encrypted.
#[derive(Clone, Debug)]
pub enum Media {
    Loading,
    /// The file as it was sent: a PNG, a JPEG, anything.
    Ready(Arc<[u8]>),
    Failed(Arc<str>),
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub words: Arc<str>,
    pub people: Vec<Person>,
}

/// How well this account and this device are protected.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Safety {
    pub device: Device,
    pub backup: Backup,
    pub checking: Option<Checking>,
    /// The recovery key that was just made. Shown once, to write down;
    /// gone after [`Ask::KeyWrittenDown`].
    pub new_key: Option<Arc<str>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Device {
    #[default]
    Unknown,
    /// Signed by my own account.
    Trusted,
    /// Signed in, but not yet confirmed by another device or the recovery key.
    /// Others see a warning, and old messages stay locked.
    Unconfirmed,
}

/// Whether old messages can be read on a new device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backup {
    #[default]
    Unknown,
    /// If every device is lost, so are the messages. [`Ask::MakeRecoveryKey`].
    Off,
    On,
    /// There is one, but this device needs the recovery key to use it.
    Locked,
}

/// Two devices make sure that they talk to each other and to nobody between:
/// both show seven pictures and the people compare them.
#[derive(Clone, Debug, PartialEq)]
pub struct Checking {
    pub with: Person,
    /// Another device of mine, not another person.
    pub own: bool,
    pub step: CheckStep,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CheckStep {
    /// They asked: [`Ask::CheckAccept`] or [`Ask::CheckCancel`].
    Asked,
    /// Waiting for the other side.
    Waiting,
    /// Seven pictures and their names: [`Ask::CheckSame`] or
    /// [`Ask::CheckCancel`].
    Compare(Vec<(Arc<str>, Arc<str>)>),
    Done,
    Stopped(Arc<str>),
}
