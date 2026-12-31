//! What the chat side says to people. The windows have their own.

use matrix_sdk::HttpError;
use matrix_sdk::ruma::api::client::uiaa::{AuthFlow, AuthType};
use matrix_sdk::ruma::api::error::ErrorKind;
use spjallapp_model::Went;
use std::sync::Arc;

/// Something that happened in a chat. The names are who did it and to whom.
pub enum Event<'a> {
    Started(&'a str),
    Added(&'a str, &'a str),
    Joined(&'a str),
    Left(&'a str),
    Removed(&'a str, &'a str),
    /// Did not want to join.
    Declined(&'a str),
    /// The invitation was taken back.
    Uninvited(&'a str, &'a str),
    Named(&'a str, &'a str),
    Pictured(&'a str),
    NewName(&'a str, &'a str),
    NewPicture(&'a str),
    CallStarted(&'a str),
    Described(&'a str),
    PinnedMessage(&'a str),
}

pub fn nobody_in_it() -> Arc<str> {
    "Empty chat".into()
}

pub fn goes_nowhere_open() -> Arc<str> {
    "That chat is not encrypted.".into()
}

pub fn not_in_it() -> Arc<str> {
    "You are not in that chat any more.".into()
}

pub fn sign_in_again() -> Arc<str> {
    "The server wants you to sign in again. Nothing is sent or received until then. What is on this device stays until you sign out.".into()
}

pub fn event(event: &Event) -> Arc<str> {
    match event {
        Event::Started(who) => format!("{who} started the chat").into(),
        Event::Added(who, whom) => format!("{who} added {whom}").into(),
        Event::Joined(who) => format!("{who} joined").into(),
        Event::Left(who) => format!("{who} left").into(),
        Event::Removed(who, whom) => format!("{who} removed {whom}").into(),
        Event::Declined(who) => format!("{who} declined the invitation").into(),
        Event::Uninvited(who, whom) => format!("{who} withdrew the invitation to {whom}").into(),
        Event::Named(who, name) => format!("{who} named the chat “{name}”").into(),
        Event::Pictured(who) => format!("{who} changed the picture of the chat").into(),
        Event::NewName(old, new) => format!("{old} is now called {new}").into(),
        Event::NewPicture(who) => format!("{who} has a new picture").into(),
        Event::CallStarted(who) => format!("{who} called").into(),
        Event::Described(who) => format!("{who} changed the description").into(),
        Event::PinnedMessage(who) => format!("{who} pinned a message").into(),
    }
}

// In notices.

pub fn invited(by: Option<&str>) -> String {
    match by {
        Some(by) => format!("{by} wants to chat with you"),
        None => "You have been invited to a chat".into(),
    }
}

/// With the group's name above it.
pub fn started(by: Option<&str>) -> String {
    match by {
        Some(by) => format!("{by} started a call"),
        None => "A call has started".into(),
    }
}

/// When it cannot be read there.
pub fn new_message() -> String {
    "New message".into()
}

pub fn new_from(name: &str) -> String {
    format!("New message from {name}")
}

// What stands for a message in the list and in a quote.

pub fn picture() -> Arc<str> {
    "Picture".into()
}
/// Several in one message.
pub fn album(pictures: usize, videos: usize, others: usize) -> Arc<str> {
    match (pictures, videos, others) {
        (all, 0, 0) => format!("{all} photos"),
        (0, all, 0) => format!("{all} videos"),
        (pictures, videos, 0) => format!("{} photos and videos", pictures + videos),
        (pictures, videos, others) => format!("{} files", pictures + videos + others),
    }
    .into()
}
pub fn video() -> Arc<str> {
    "Video".into()
}
pub fn sound() -> Arc<str> {
    "Recording".into()
}
pub fn file() -> Arc<str> {
    "File".into()
}
/// A call, in the list of chats.
pub fn call(how: Went, mine: bool) -> Arc<str> {
    match how {
        Went::Missed => "Missed call",
        Went::Declined => "Declined call",
        Went::Unanswered => "No answer",
        Went::Rings | Went::Others => "Call",
        Went::Talked(_) if mine => "Outgoing call",
        Went::Talked(_) => "Incoming call",
    }
    .into()
}
pub fn deleted() -> Arc<str> {
    "Deleted message".into()
}
pub fn locked() -> Arc<str> {
    "Locked message".into()
}
pub fn poll() -> Arc<str> {
    "Poll".into()
}
pub fn place() -> Arc<str> {
    "Location".into()
}
pub fn unknown() -> Arc<str> {
    "Something this version cannot show".into()
}

// Why a message is locked.

pub fn key_missing() -> Arc<str> {
    "Waiting for the key to this message".into()
}
pub fn before_me() -> Arc<str> {
    "Sent before you were in this chat".into()
}
pub fn needs_confirming() -> Arc<str> {
    "Confirm this device to read older messages".into()
}
pub fn confirm_first() -> Arc<str> {
    "Confirm this device first. Until then its recovery key would not be worth much.".into()
}
pub fn leaving_it() -> Arc<str> {
    "You are leaving this chat".into()
}
pub fn not_all_sent() -> Arc<str> {
    "Something you wrote in this chat has not been sent. Send it or discard it first.".into()
}
pub fn password_not_asked() -> Arc<str> {
    "The server did not check the password, so nothing was changed".into()
}
pub fn no_backup() -> Arc<str> {
    "Sent before this device was added, and there is no backup".into()
}
pub fn stranger_device() -> Arc<str> {
    "Sent from a device that its owner has not confirmed".into()
}
pub fn changed_person() -> Arc<str> {
    "The sender’s identity is not the one it was".into()
}

// Why a message is doubtful.

pub fn not_encrypted() -> Arc<str> {
    "This message was not encrypted".into()
}
pub fn doubtful() -> Arc<str> {
    "From a backup: it cannot be proved who sent this".into()
}

// Why comparing pictures stopped.

pub fn check_stopped() -> Arc<str> {
    "The other side stopped".into()
}
pub fn check_differs() -> Arc<str> {
    "The pictures were not the same. Somebody may be listening in: do not trust this chat until you know why.".into()
}
pub fn check_too_late() -> Arc<str> {
    "Nobody answered in time".into()
}
pub fn no_other_device() -> Arc<str> {
    "There is no other device to compare with".into()
}
pub fn no_identity() -> Arc<str> {
    "This person has not set up their encryption yet".into()
}

pub fn thrown_out() -> Arc<str> {
    "This device was signed out from somewhere else".into()
}
pub fn wrong_recovery_key() -> Arc<str> {
    "That is not the recovery key".into()
}
pub fn too_big() -> Arc<str> {
    "The server does not take files this big".into()
}
pub fn changed_people(names: &str) -> Arc<str> {
    format!("The identity of {names} is not the one it was").into()
}
pub fn unconfirmed_sender() -> Arc<str> {
    "Confirm this device first".into()
}

/// Why somebody did not get in.
pub fn way_in(error: &anyhow::Error) -> Arc<str> {
    let refused =
        https(error).any(|http| matches!(http.client_api_error_kind(), Some(ErrorKind::Forbidden)));
    if refused {
        return "Wrong name or password".into();
    }
    self::error(error)
}

/// Says what went wrong as well as it can, without the machinery.
pub fn not_forgotten(error: &anyhow::Error) -> Arc<str> {
    let told = error.root_cause().to_string();
    format!("Not everything could be removed from this device: {told}").into()
}

pub fn error(error: &anyhow::Error) -> Arc<str> {
    if let Some(told) = https(error).find_map(http) {
        return told;
    }
    let told = error.root_cause().to_string();
    format!("That did not work: {told}").into()
}

fn http(error: &HttpError) -> Option<Arc<str>> {
    if let Some(kind) = error.client_api_error_kind() {
        return Some(match kind {
            ErrorKind::Forbidden => "The server does not allow that".into(),
            ErrorKind::UserInUse => "Somebody has that name already".into(),
            ErrorKind::InvalidUsername => {
                "A name can only have the letters a–z, digits and . _ = - /".into()
            }
            ErrorKind::WeakPassword => "The password is too easy to guess".into(),
            ErrorKind::LimitExceeded(_) => "Too many tries. Wait a little and try again.".into(),
            ErrorKind::TooLarge => too_big(),
            ErrorKind::UserDeactivated => "This account has been closed".into(),
            _ => return None,
        });
    }
    if let Some(wants) = error.as_uiaa_response() {
        let password = |flow: &AuthFlow| flow.stages.contains(&AuthType::Password);
        if wants.flows.iter().any(password) {
            return Some("The password is wrong".into());
        }
        return Some("The server did not accept the invite code".into());
    }
    matches!(error, HttpError::Reqwest(_)).then(|| "The server could not be reached".into())
}

/// What the server answered, wherever that is in `error`.
fn https(error: &anyhow::Error) -> impl Iterator<Item = &HttpError> {
    error.chain().filter_map(|cause| {
        if let Some(matrix_sdk::Error::Http(http)) = cause.downcast_ref() {
            return Some(&**http);
        }
        cause.downcast_ref::<HttpError>()
    })
}
