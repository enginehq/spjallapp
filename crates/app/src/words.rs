//! The few words that are in no window.

use spjallapp_meet::link::LinkWhy;
use spjallapp_meet::{Stage, Why};

use crate::links::Trouble;

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub fn open() -> &'static str {
    "Open Spjallapp"
}

#[cfg(any(windows, target_os = "linux"))]
pub fn quit() -> &'static str {
    "Quit"
}

#[cfg(target_os = "android")]
pub fn no_start() -> &'static str {
    "Spjallapp could not start. Close it and open it again."
}

#[cfg(target_os = "macos")]
pub fn updates() -> &'static str {
    "Check for Updates…"
}

#[cfg(target_os = "macos")]
pub fn settings() -> &'static str {
    "Settings…"
}

#[cfg(target_os = "macos")]
pub fn new_chat() -> &'static str {
    "New Chat"
}

#[cfg(target_os = "macos")]
pub fn calls() -> &'static str {
    "Calls"
}

#[cfg(target_os = "macos")]
pub fn sidebar(hidden: bool) -> &'static str {
    if hidden { "Show Sidebar" } else { "Hide Sidebar" }
}

/// In a notice that has the caller's name above it.
pub fn calling(video: bool) -> &'static str {
    if video { "Incoming video call" } else { "Incoming call" }
}

pub fn stage(stage: Stage) -> Option<&'static str> {
    match stage {
        Stage::Joining => Some("Connecting…"),
        Stage::Calling => Some("Calling…"),
        Stage::On { .. } => None,
        Stage::Lost => Some("The connection was lost. Trying again…"),
    }
}

/// The microphone, the camera or the screen; `why` is in the system's own words.
pub fn device(why: &str) -> String {
    format!("Something did not turn on: {why}")
}

/// Stands where a call in a chat has the chat's name.
pub fn by_link() -> &'static str {
    "Call by link"
}

pub fn trouble(trouble: &Trouble) -> &'static str {
    match trouble {
        Trouble::Link(why) => link(why),
        Trouble::StillInCall => "The call you are in could not be left. Try again.",
    }
}

fn link(why: &LinkWhy) -> &'static str {
    match why {
        LinkWhy::Left | LinkWhy::Over => "This call link does not work any more",
        LinkWhy::Full => "The call is full",
        LinkWhy::TooFast => "That was too often. Try again in a minute.",
        LinkWhy::TooMany => "You have too many call links. End the ones you have first.",
        LinkWhy::NotAllowed => "You may not make call links on this server",
        LinkWhy::Lost => "The call ended because the connection was lost",
        LinkWhy::Failed(_) => "The server for call links did not answer as it should. Try again.",
    }
}

/// Nothing when somebody ended it on purpose.
pub fn ended(why: &Why) -> Option<&'static str> {
    Some(match why {
        Why::Left | Why::OtherLeft | Why::Nobody => return None,
        Why::Declined => "The call was declined",
        Why::NoAnswer => "Nobody answered",
        Why::NotReached => "The call could not be made to ring. Try again.",
        Why::Lost => "The call ended because the connection was lost",
        Why::NotEncrypted => "This chat is not encrypted, so there are no calls in it",
        Why::NotAllowed => "You may not start calls in this chat",
        Why::Failed(_) => "The call did not work. Try again.",
    })
}
