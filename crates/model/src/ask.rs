use crate::{ChatId, LineId, MediaId, PersonId};
use std::path::PathBuf;

/// What a person wants done.
#[derive(Clone, PartialEq)]
pub enum Ask {
    SignIn {
        server: String,
        name: String,
        password: String,
    },
    SignUp(NewAccount),
    /// Also removes everything this device keeps.
    SignOut,

    Open(ChatId),
    Close,
    /// Load more of the open chat's past.
    Older,
    /// The end of the open chat is on the screen.
    Seen,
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
        name: String,
        caption: Option<String>,
        reply: Option<LineId>,
    },
    Edit {
        line: LineId,
        text: String,
    },
    /// Adds the reaction, or takes it back.
    React {
        line: LineId,
        key: String,
    },
    Delete(LineId),
    /// Send a message that failed once more.
    Again(LineId),

    /// Fetch a picture or file so that it is in `View::media`.
    Fetch(MediaId),
    /// Write a file from a message to disk, in the clear.
    Save {
        media: MediaId,
        to: PathBuf,
    },

    FindPeople(String),
    /// Opens the chat there is, or starts one.
    StartPrivate(PersonId),
    StartGroup {
        name: String,
        who: Vec<PersonId>,
    },
    Accept(ChatId),
    Decline(ChatId),
    Leave(ChatId),
    Mute(ChatId, bool),
    /// In the open chat.
    Invite(PersonId),
    Remove(PersonId),
    Rename(String),

    /// What others see me as.
    CallMe(String),
    /// A PNG or JPEG.
    MyPicture(PathBuf),

    MakeRecoveryKey,
    KeyWrittenDown,
    UseRecoveryKey(String),
    /// Compare pictures with my other devices.
    CheckMyDevice,
    /// Compare pictures with somebody in a private chat.
    CheckPerson(PersonId),
    /// Their identity changed, and I know why or do not mind.
    AcceptChange(PersonId),
    CheckAccept,
    CheckSame,
    CheckCancel,

    Dismiss,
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
            Self::SignOut => "SignOut",
            Self::Open(_) => "Open",
            Self::Close => "Close",
            Self::Older => "Older",
            Self::Seen => "Seen",
            Self::Typing(_) => "Typing",
            Self::Say { .. } => "Say",
            Self::SendFiles { .. } => "SendFiles",
            Self::SendPicture { .. } => "SendPicture",
            Self::Edit { .. } => "Edit",
            Self::React { .. } => "React",
            Self::Delete(_) => "Delete",
            Self::Again(_) => "Again",
            Self::Fetch(_) => "Fetch",
            Self::Save { .. } => "Save",
            Self::FindPeople(_) => "FindPeople",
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
            Self::KeyWrittenDown => "KeyWrittenDown",
            Self::UseRecoveryKey(_) => "UseRecoveryKey",
            Self::CheckMyDevice => "CheckMyDevice",
            Self::CheckPerson(_) => "CheckPerson",
            Self::AcceptChange(_) => "AcceptChange",
            Self::CheckAccept => "CheckAccept",
            Self::CheckSame => "CheckSame",
            Self::CheckCancel => "CheckCancel",
            Self::Dismiss => "Dismiss",
        };
        f.write_str(name)
    }
}
