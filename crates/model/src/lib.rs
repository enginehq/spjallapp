//! What a window shows and what it can ask for: plain types that the chat side
//! fills in and the views read, so neither needs to know the other.
//!
//! The chat side owns one [`View`] and replaces it whole when something
//! changes; big parts are behind [`Arc`], so a copy is cheap. A window sends
//! back [`Ask`]s and never waits for an answer: the answer is the next `View`.

mod ask;
pub mod made_up;

pub use ask::{Ask, Mute, NewAccount};

use std::collections::HashMap;
use std::path::PathBuf;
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

impl LineId {
    /// Whether it is a [`Message::event`], which means the same message for good. The id of a line
    /// means nothing any more when the chat is opened the next time.
    pub fn lasts(&self) -> bool {
        self.0.starts_with('$')
    }
}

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

/// Where copies of photos and videos wait that a phone gave us to send.
pub fn photos_folder() -> std::path::PathBuf {
    std::env::temp_dir().join("spjallapp-photos")
}

/// Takes such a copy away. Any other file is somebody's own and stays.
pub fn photo_is_sent(path: &std::path::Path) {
    let place = path.parent().filter(|place| place.parent() == Some(&photos_folder()));
    if let Some(place) = place {
        let _ = std::fs::remove_file(path);
        // Only when nothing else is in it.
        let _ = std::fs::remove_dir(place);
    }
}

/// Everything a window needs to draw itself.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub stage: Stage,
    pub line: Line,
    /// Newest first.
    pub chats: Arc<Vec<Chat>>,
    pub open: Option<Arc<OpenChat>>,
    /// The last chat that [`Ask::Open`] or [`Ask::Reach`] could not open. The number is another one
    /// every time.
    pub not_opened: Option<(ChatId, u64)>,
    /// What could not even be put in line to be sent, each with its number, until
    /// [`Ask::Resend`] or [`Ask::Drop`].
    pub unsent: Arc<Vec<(u64, Unsent)>>,
    /// What [`Ask::FindPeople`] found, for the words it was asked with.
    pub found: Arc<Found>,
    /// What [`Ask::FindMessages`] found, for the words it was asked with.
    pub said: Arc<Said>,
    /// Pictures and files that have been fetched or are on their way.
    pub media: Arc<HashMap<MediaId, Media>>,
    pub safety: Safety,
    /// Nobody is told what I have read, and I am not told what they have. See
    /// [`Ask::ReadQuietly`].
    pub reads_quietly: bool,
    /// Every call that this device knows of.
    pub calls: Arc<Past>,
    /// The messages I starred, newest first. Filled by [`Ask::Starred`].
    pub starred: Arc<Vec<Hit>>,
    /// Whom I do not want to hear from.
    pub blocked: Arc<Vec<Person>>,
    /// What was sent in the open chat, for a page of its own. Filled by [`Ask::Shared`].
    pub shared: Option<Arc<Shared>>,
    /// A report was taken by the server. The number is another one every time.
    pub reported: u64,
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
    /// The other one, in a private chat.
    pub with: Option<PersonId>,
    pub standing: Standing,
    /// As in [`OpenChat`].
    pub encrypted: bool,
    /// Messages not read yet.
    pub unread: u32,
    /// Some of those name me.
    pub named: bool,
    pub muted: bool,
    /// Until when, if not for good.
    pub muted_until: Option<Millis>,
    /// It stays at the top.
    pub pinned: bool,
    /// It is out of the way, in a list of its own.
    pub archived: bool,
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
    /// What the chat is about, as somebody in it wrote.
    pub about: Arc<str>,
    pub kind: Kind,
    /// Only false for a chat made by another app without encryption.
    pub encrypted: bool,
    pub members: Vec<Member>,
    /// Oldest first.
    pub lines: Arc<Vec<Row>>,
    pub older: Older,
    /// The first message that I had not read when the chat was opened, once it is loaded.
    pub unread: Option<LineId>,
    /// The message that [`Ask::Reach`] wanted and its line, once it has one.
    pub reached: Option<(Arc<str>, LineId)>,
    /// Who is writing now, not counting me.
    pub typing: Vec<Arc<str>>,
    pub call: Option<Call>,
    pub may: May,
    /// What was being written in it the last time, see [`Ask::Draft`].
    pub draft: Arc<str>,
    /// The messages that somebody pinned for everybody, the last one pinned first.
    pub pins: Arc<Vec<Hit>>,
}

/// What I am allowed to do in the open chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct May {
    pub invite: bool,
    pub remove: bool,
    pub rename: bool,
    pub picture: bool,
    pub describe: bool,
    pub pin: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub person: Person,
    /// Asked, but has not answered.
    pub invited: bool,
    pub admin: bool,
    /// I may make them an admin, or take that back.
    pub may_admin: bool,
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
    /// Something that happened: "Anna added Bjorn".
    Event {
        at: Millis,
        text: Arc<str>,
    },
    /// Somebody called.
    Call(Arc<PastCall>),
    Message(Arc<Message>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// What the server calls it: the same after the chat was closed, unlike the line's id. Nothing
    /// until it is sent.
    pub event: Option<Arc<str>>,
    pub from: Person,
    pub mine: bool,
    pub at: Millis,
    pub body: Body,
    pub reply: Option<Quote>,
    pub reactions: Vec<Reaction>,
    pub edited: bool,
    pub sent: Sent,
    /// Who has read just this far, not counting me and the one who wrote it.
    pub seen: Vec<Reader>,
    /// Everybody else who has read it, however much further they have come. Only for mine.
    pub read: Arc<Vec<Person>>,
    /// Everybody else on one of whose devices it has arrived, and those who have read it. Only for mine.
    pub received: Arc<Vec<Person>>,
    /// Why this may not be from who it says, in words for the person.
    pub doubt: Option<Arc<str>>,
    pub can_edit: bool,
    pub can_delete: bool,
    /// Only I see that.
    pub starred: bool,
    /// Everybody sees that, see [`OpenChat::pins`].
    pub pinned: bool,
    /// Somebody else wrote it, somewhere else.
    pub forwarded: bool,
}

/// Somebody who has read as far as a message.
#[derive(Clone, Debug, PartialEq)]
pub struct Reader {
    pub who: Person,
    pub at: Option<Millis>,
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
    /// Several of those four in one message.
    Album(Arc<Album>),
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

#[derive(Clone, Debug, PartialEq)]
pub struct Album {
    /// Only pictures, videos, sounds and files.
    pub all: Vec<Body>,
    /// What is said with all of them.
    pub caption: Option<Arc<str>>,
}

impl Body {
    /// What was sent with the message, if that is one file.
    pub fn file(&self) -> Option<&File> {
        match self {
            Self::Picture(file) | Self::Video(file) | Self::Sound(file) | Self::File(file) => {
                Some(file)
            }
            _ => None,
        }
    }

    /// The files of the message, one or several.
    pub fn files(&self) -> impl Iterator<Item = &Self> {
        let all = match self {
            Self::Album(album) => &album.all[..],
            one => std::slice::from_ref(one),
        };
        all.iter().filter(|one| one.file().is_some())
    }

    /// What is said with a file, or with several.
    pub fn caption(&self) -> Option<&Arc<str>> {
        match self {
            Self::Album(album) => album.caption.as_ref(),
            one => one.file()?.caption.as_ref(),
        }
    }
}

/// The message this one answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    /// The line it is on, if it is loaded.
    pub line: Option<LineId>,
    pub from: Arc<str>,
    pub text: Arc<str>,
}

/// Something that was written but is on no line, so that it is not lost.
#[derive(Clone, PartialEq)]
pub struct Unsent {
    pub chat: ChatId,
    pub text: Option<String>,
    pub reply: Option<LineId>,
    /// The message that `text` was to take the place of.
    pub edit: Option<LineId>,
    pub files: Vec<PathBuf>,
    /// Pictures that are not files. Or what was one, and was in line to be sent.
    pub pictures: Vec<Pasted>,
}

#[derive(Clone, PartialEq)]
pub struct Pasted {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Unsent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Unsent, {} files", self.files.len() + self.pictures.len())
    }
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
    /// Not sent: why. [`Ask::Again`] or [`Ask::GiveUp`]. The message itself, or what I did with it
    /// since: changed it, deleted it or answered with a picture.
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

#[derive(Clone, Debug, Default)]
pub struct Said {
    pub words: Arc<str>,
    /// Newest first.
    pub messages: Vec<Hit>,
}

/// A message that was looked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub chat: ChatId,
    /// For [`Ask::Reach`]. It is no line: the chat may not be open.
    pub message: Arc<str>,
    pub from: Arc<str>,
    pub mine: bool,
    pub at: Millis,
    pub text: Arc<str>,
}

/// The calls there were.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Past {
    /// Newest first.
    pub calls: Vec<PastCall>,
    /// How many I missed since [`Ask::CallsSeen`].
    pub missed: u32,
}

/// One call, or one try to call.
#[derive(Clone, Debug, PartialEq)]
pub struct PastCall {
    pub chat: ChatId,
    /// The message that called.
    pub event: Arc<str>,
    pub from: Arc<str>,
    pub mine: bool,
    pub at: Millis,
    pub how: Went,
}

/// What became of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Went {
    /// It rings.
    Rings,
    /// We talked, for this long once it is over.
    Talked(Option<Millis>),
    /// They called and I was not there.
    Missed,
    /// I did not want to.
    Declined,
    /// I called and nobody came.
    Unanswered,
    /// It was not for me.
    Others,
}

/// What was sent in a chat, newest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub chat: ChatId,
    /// Pictures and videos.
    pub pictures: Vec<SharedFile>,
    /// Files and recordings.
    pub files: Vec<SharedFile>,
    pub links: Vec<Linked>,
    pub older: Older,
}

/// A file in a message.
#[derive(Clone, Debug, PartialEq)]
pub struct SharedFile {
    pub message: Arc<str>,
    pub from: Arc<str>,
    pub at: Millis,
    pub body: Body,
}

/// An address in a message.
#[derive(Clone, Debug, PartialEq)]
pub struct Linked {
    pub message: Arc<str>,
    pub from: Arc<str>,
    pub at: Millis,
    pub link: Arc<str>,
}

/// How well this account and this device are protected.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Safety {
    pub device: Device,
    pub backup: Backup,
    /// How many times signing out was given up because not every message was sent and in the backup.
    pub behind: u32,
    pub checking: Option<Checking>,
    /// The recovery key that was just made. Shown once, to write down;
    /// gone after [`Ask::KeyWrittenDown`].
    pub new_key: Option<Arc<str>>,
    /// A recovery key was asked for, but another device keeps a backup that this one cannot open:
    /// [`Ask::ReplaceBackup`] or [`Ask::KeepBackup`].
    /// This is its name.
    pub other_backup: Option<Arc<str>>,
    /// Where I am signed in, this device first. Filled by [`Ask::MyDevices`].
    pub devices: Arc<Vec<MyDevice>>,
}

/// A device that is signed in to my account.
#[derive(Clone, Debug, PartialEq)]
pub struct MyDevice {
    pub id: Arc<str>,
    /// What it called itself, or its id.
    pub name: Arc<str>,
    pub this: bool,
    /// Another device of mine, or my recovery key, says that it is mine.
    pub confirmed: bool,
    /// When the server last heard from it.
    pub seen: Option<Millis>,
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
    /// Another one is another comparing.
    pub id: Arc<str>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_copy_goes_when_it_is_sent() {
        let ours = photos_folder().join("1-only-for-tests").join("a.jpg");
        let theirs = std::env::temp_dir().join("spjallapp-only-for-tests").join("a.jpg");
        for path in [&ours, &theirs] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"picture").unwrap();
            photo_is_sent(path);
        }
        assert!(!ours.exists() && theirs.exists());
        std::fs::remove_dir_all(theirs.parent().unwrap()).unwrap();
    }
}
