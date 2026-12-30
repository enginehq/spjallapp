use crate::{Backup, ChatId, LineId, MediaId, PersonId};
use std::path::PathBuf;
use std::sync::Arc;

/// What a person wants done. Where a line is asked for, [`Message::event`](crate::Message) will do
/// too.
#[derive(Clone, PartialEq)]
pub enum Ask {
    SignIn {
        server: String,
        name: String,
        password: String,
    },
    SignUp(NewAccount),
    /// Also removes everything this device keeps. Unless it is done `anyway`, it waits until every
    /// message is sent and in the backup, and does not happen when that takes too long: see
    /// `Safety::behind`.
    SignOut {
        anyway: bool,
        /// What the person who wants it was told about the backup. It does not happen either when
        /// there was one then and is none by now.
        told: Backup,
    },

    Open(ChatId),
    Close,
    /// Do this in that chat, whichever is open by now. It has to be the open one, or the one that
    /// was before it.
    In(ChatId, Box<Ask>),
    /// Load more of the open chat's past.
    Older,
    /// The end of the open chat is on the screen.
    /// Up to this line.
    Seen(LineId),
    /// Whether nobody is told what I have read. Counts on all my devices.
    ReadQuietly(bool),
    Typing(bool),

    /// Markdown, to the open chat.
    Say {
        text: String,
        reply: Option<LineId>,
    },
    SendFiles {
        paths: Vec<PathBuf>,
        caption: Option<String>,
        reply: Option<LineId>,
    },
    /// A picture that is not a file, such as one from the clipboard: a PNG.
    SendPicture {
        png: Vec<u8>,
        caption: Option<String>,
        reply: Option<LineId>,
    },
    Edit {
        line: LineId,
        text: String,
    },
    /// Keeps what is being written in a chat, for when the app is started again.
    Draft {
        chat: ChatId,
        text: String,
    },
    /// Try once more to send this one of `View::unsent`, or let it be.
    Resend(u64),
    Drop(u64),
    /// Adds the reaction, or takes it back.
    React {
        line: LineId,
        key: String,
    },
    Delete(LineId),
    /// Send a message that failed once more.
    Again(LineId),
    /// Or not to try any more: a message goes away, a change of one is undone.
    GiveUp(LineId),

    /// Fetch a picture or file so that it is in `View::media`.
    Fetch(MediaId),
    /// The same from the server, whatever is kept here: what came could not be read.
    FetchAgain(MediaId),
    /// Write a file from a message to disk, in the clear.
    Save {
        media: MediaId,
        to: PathBuf,
    },

    FindPeople(String),
    /// In all chats, on this device.
    FindMessages(String),
    /// Opens the chat where a message from `View::said` is, and shows it there.
    Reach {
        chat: ChatId,
        message: Arc<str>,
    },
    /// Opens the chat there is, or starts one.
    StartPrivate(PersonId),
    StartGroup {
        name: String,
        who: Vec<PersonId>,
    },
    Accept(ChatId),
    Decline(ChatId),
    Leave(ChatId),
    Mute(ChatId, Mute),
    /// Keeps the chat at the top, on all my devices.
    Pin(ChatId, bool),
    /// Puts it in a list of its own, or back.
    Archive(ChatId, bool),
    /// In the open chat.
    Invite(PersonId),
    Remove(PersonId),
    Rename(String),
    /// What the open chat is about.
    Describe(String),
    /// The picture of the open chat: a PNG or JPEG.
    Picture(PathBuf),
    /// Makes somebody in the open chat an admin, or takes that back.
    Admin(PersonId, bool),

    /// Sends the message on to these chats, as it is.
    Forward {
        line: LineId,
        to: Vec<ChatId>,
    },
    /// Marks a message for myself. By [`Message::event`](crate::Message).
    Star {
        chat: ChatId,
        message: Arc<str>,
        on: bool,
    },
    /// Fill `View::starred`.
    Starred,
    /// Shows a message at the top of the open chat, for everybody.
    PinMessage {
        message: Arc<str>,
        on: bool,
    },
    /// Fill `View::shared` for the open chat, and with `more` look further back first.
    Shared {
        more: bool,
    },
    /// The list of calls was looked at.
    CallsSeen,

    /// Hear no more from somebody, or again.
    Block(PersonId, bool),
    /// Tells whoever runs the server about somebody in the open chat. The server cannot read
    /// messages, so what is in the message goes with it.
    Report {
        who: PersonId,
        message: Option<Arc<str>>,
        why: String,
    },

    /// What others see me as.
    CallMe(String),
    /// A PNG or JPEG.
    MyPicture(PathBuf),

    MakeRecoveryKey,
    /// The same when there is a backup that this device cannot open: a new one takes its place.
    ReplaceBackup(Arc<str>),
    /// Or not. See [`Safety::other_backup`](crate::Safety::other_backup).
    KeepBackup,
    KeyWrittenDown,
    UseRecoveryKey(String),
    /// Compare pictures with my other devices.
    CheckMyDevice,
    /// Compare pictures with somebody in a private chat.
    CheckPerson(PersonId),
    /// Their identity changed, and I know why or do not mind.
    AcceptChange(PersonId),
    /// These are about the comparing with this `Checking::id`, and do nothing when there is another
    /// one by now.
    CheckAccept(Arc<str>),
    CheckSame(Arc<str>),
    CheckCancel(Arc<str>),

    /// Look again which devices are signed in, for `Safety::devices`.
    MyDevices,
    /// Signs another device of mine out for good: a lost one, or one that is
    /// not mine at all.
    RemoveDevice {
        device: String,
        password: String,
    },
    /// Every other device and the recovery key are gone: make a new identity.
    /// Old messages stay locked, and others are told that I changed.
    StartOver {
        password: String,
    },
    ChangePassword {
        old: String,
        new: String,
    },

    /// Closes my account for good, and removes everything this device keeps.
    DeleteAccount {
        password: String,
    },

    Dismiss,
}

/// How long a chat is not to disturb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mute {
    No,
    Until(crate::Millis),
    Always,
}

#[derive(Clone, PartialEq)]
pub struct NewAccount {
    pub server: String,
    pub name: String,
    pub password: String,
    /// Given out by whoever runs the server, so that strangers cannot join.
    pub invite: String,
}

/// Leaves out passwords and keys, so that an `Ask` can be logged.
impl std::fmt::Debug for Ask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::SignIn { .. } => "SignIn",
            Self::SignUp(_) => "SignUp",
            Self::SignOut { .. } => "SignOut",
            Self::Open(_) => "Open",
            Self::Close => "Close",
            Self::In(_, ask) => return write!(f, "In({ask:?})"),
            Self::Older => "Older",
            Self::Seen(_) => "Seen",
            Self::ReadQuietly(_) => "ReadQuietly",
            Self::Typing(_) => "Typing",
            Self::Say { .. } => "Say",
            Self::SendFiles { .. } => "SendFiles",
            Self::SendPicture { .. } => "SendPicture",
            Self::Edit { .. } => "Edit",
            Self::Draft { .. } => "Draft",
            Self::Resend(_) => "Resend",
            Self::Drop(_) => "Drop",
            Self::React { .. } => "React",
            Self::Delete(_) => "Delete",
            Self::Again(_) => "Again",
            Self::GiveUp(_) => "GiveUp",
            Self::Fetch(_) => "Fetch",
            Self::FetchAgain(_) => "FetchAgain",
            Self::Save { .. } => "Save",
            Self::FindPeople(_) => "FindPeople",
            Self::FindMessages(_) => "FindMessages",
            Self::Reach { .. } => "Reach",
            Self::StartPrivate(_) => "StartPrivate",
            Self::StartGroup { .. } => "StartGroup",
            Self::Accept(_) => "Accept",
            Self::Decline(_) => "Decline",
            Self::Leave(_) => "Leave",
            Self::Mute(..) => "Mute",
            Self::Invite(_) => "Invite",
            Self::Remove(_) => "Remove",
            Self::Rename(_) => "Rename",
            Self::CallMe(_) => "CallMe",
            Self::MyPicture(_) => "MyPicture",
            Self::MakeRecoveryKey => "MakeRecoveryKey",
            Self::ReplaceBackup(_) => "ReplaceBackup",
            Self::KeepBackup => "KeepBackup",
            Self::KeyWrittenDown => "KeyWrittenDown",
            Self::UseRecoveryKey(_) => "UseRecoveryKey",
            Self::CheckMyDevice => "CheckMyDevice",
            Self::CheckPerson(_) => "CheckPerson",
            Self::AcceptChange(_) => "AcceptChange",
            Self::CheckAccept(_) => "CheckAccept",
            Self::CheckSame(_) => "CheckSame",
            Self::CheckCancel(_) => "CheckCancel",
            Self::MyDevices => "MyDevices",
            Self::RemoveDevice { .. } => "RemoveDevice",
            Self::StartOver { .. } => "StartOver",
            Self::ChangePassword { .. } => "ChangePassword",
            Self::Pin(..) => "Pin",
            Self::Archive(..) => "Archive",
            Self::Describe(_) => "Describe",
            Self::Picture(_) => "Picture",
            Self::Admin(..) => "Admin",
            Self::Forward { .. } => "Forward",
            Self::Star { .. } => "Star",
            Self::Starred => "Starred",
            Self::PinMessage { .. } => "PinMessage",
            Self::Shared { .. } => "Shared",
            Self::CallsSeen => "CallsSeen",
            Self::Block(..) => "Block",
            Self::Report { .. } => "Report",
            Self::DeleteAccount { .. } => "DeleteAccount",
            Self::Dismiss => "Dismiss",
        };
        f.write_str(name)
    }
}
