//! What everybody in a call and the call server say to each other: JSON over a web socket that
//! stays open for as long as somebody is in the call. `web/src/wire.ts` has the same for the page
//! that opens links.
//!
//! Voice and video go beside it, over WebRTC, in one connection whose sections (`mid`) carry one
//! voice or video each. Only the client offers. Each offer says everything: what is sent and what is
//! wanted, and in which section. So nothing has to be remembered of what was said before, and
//! whoever is unsure what the other side knows offers again.
//!
//! The server is not trusted. It passes on what it cannot read, and nothing it says makes anybody
//! send or play something that is not encrypted.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Where it is spoken, after the address of the call server.
pub const PATH: &str = "/v1";
/// A client says something at least this often, and a side that heard nothing for `QUIET` seconds
/// takes the other to be gone.
pub const PING: u64 = 5;
pub const QUIET: u64 = 15;
/// What the streams of a video in several sizes are called, from the smallest.
pub const SIZES: [&str; 3] = ["q", "h", "f"];

/// By a client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "say", rename_all = "kebab-case")]
pub enum Ask {
    /// The first thing that is said.
    Join {
        /// The permission to be in one room under one name.
        token: String,
        /// The kinds of video that they can decode, as `vp9`.
        #[serde(default)]
        can: Vec<String>,
        /// What [`Tell::Welcome`] said before the web socket was lost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    Offer(Offer),
    /// How large the videos are shown, by section. Those that are left out are wanted as large as
    /// they come, and those of size 0 are not looked at now.
    Look {
        sizes: BTreeMap<String, Size>,
    },
    Mute {
        mid: String,
        muted: bool,
    },
    Ping,
    Leave,
}

/// Width and height.
pub type Size = [u32; 2];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    /// The answer has the same.
    pub number: u32,
    pub sdp: String,
    /// What is sent, by section.
    #[serde(default)]
    pub sends: BTreeMap<String, Sends>,
    /// What is wanted, by section, with the numbers from [`Tell::People`]. A section that had
    /// something else in it has to be left out of one offer first.
    #[serde(default)]
    pub gets: BTreeMap<String, u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Microphone,
    Camera,
    Screen,
}

impl Kind {
    pub fn is_sound(self) -> bool {
        self == Self::Microphone
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sends {
    pub kind: Kind,
    #[serde(default)]
    pub muted: bool,
    /// Of a video, from the smallest: see [`SIZES`].
    #[serde(default)]
    pub sizes: Vec<Size>,
}

/// By the server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "say", rename_all = "kebab-case")]
pub enum Tell {
    /// They are in, and next comes an offer of theirs.
    Welcome {
        /// Their name in the call.
        who: String,
        /// With this they can come back to the same connection.
        session: String,
        /// Whether the connection for voice and video that they had before is still known here.
        back: bool,
    },
    /// Everybody else in the call, each time that anything about them is different.
    People {
        people: Vec<Person>,
    },
    Answer {
        number: u32,
        sdp: String,
        /// The sections in which something comes. What was asked for and is not among them was not
        /// there any more.
        gets: Vec<String>,
        /// The sections with something that they may not send, which nobody gets.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refused: Vec<String>,
    },
    /// How many sizes of a video of theirs anybody wants, from the smallest.
    Wanted {
        mid: String,
        sizes: usize,
    },
    /// Everybody who is speaking.
    Speaking {
        who: Vec<String>,
    },
    /// A permission to come back with, for when the first one has run out.
    Token {
        token: String,
    },
    Pong,
    /// The last thing that is said.
    Over {
        why: Why,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Person {
    pub who: String,
    /// What they call themselves.
    pub name: String,
    pub can: Vec<String>,
    pub sends: Vec<Shown>,
}

/// Something that somebody sends.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shown {
    /// The server's own, which nothing else ever has.
    pub number: u64,
    pub kind: Kind,
    pub muted: bool,
}

/// Why somebody is not in the call, or not any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// Their permission is none, or was taken back.
    Refused,
    /// There is no such call.
    Nowhere,
    Full,
    /// The call was ended.
    Closed,
    Removed,
    /// They joined again from somewhere else.
    Elsewhere,
    /// Nothing was heard of them.
    Lost,
    /// What they said made no sense.
    Nonsense,
    /// Something that is not known here yet.
    #[serde(other)]
    Other,
}

impl Why {
    /// Whether it may help to join again with the same permission.
    pub fn can_come_back(self) -> bool {
        matches!(self, Self::Lost | Self::Nonsense)
    }
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Refused => "the call's server does not let us in",
            Self::Nowhere => "the call's server knows of no such call",
            Self::Full => "the call is full",
            Self::Closed => "the call was ended",
            Self::Removed => "we were put out of the call",
            Self::Elsewhere => "we joined again from somewhere else",
            Self::Lost => "the call's server heard nothing of us",
            Self::Nonsense => "the call's server did not understand us",
            Self::Other => "the call's server ended it",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    /// `web/src/wire.ts` is written by hand after this.
    #[test]
    fn how_it_looks() {
        let join = Ask::Join { token: "a.b.c".into(), can: vec!["vp8".into()], session: None };
        assert_eq!(
            to_value(join).unwrap(),
            json!({ "say": "join", "token": "a.b.c", "can": ["vp8"] })
        );
        let sends = Sends { kind: Kind::Camera, muted: false, sizes: vec![[640, 360]] };
        let offer = Offer {
            number: 1,
            sdp: "v=0".into(),
            sends: [("3".into(), sends)].into(),
            gets: [("0".into(), 7)].into(),
        };
        let said = json!({
            "say": "offer", "number": 1, "sdp": "v=0", "gets": { "0": 7 },
            "sends": { "3": { "kind": "camera", "muted": false, "sizes": [[640, 360]] } },
        });
        assert_eq!(to_value(Ask::Offer(offer.clone())).unwrap(), said);
        assert_eq!(from_value::<Ask>(said).unwrap(), Ask::Offer(offer));
        assert_eq!(to_value(Ask::Ping).unwrap(), json!({ "say": "ping" }));
        let over = json!({ "say": "over", "why": "something new" });
        assert_eq!(from_value::<Tell>(over).unwrap(), Tell::Over { why: Why::Other });
    }
}
