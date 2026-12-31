//! What wakes a phone that is asleep, or whose app is closed. Only Apple can do that, so our server
//! asks Apple, and what it says to the phone goes through there. All of it is sealed with a key that
//! the phone made and gave to our server. Apple learns that something happened, when, and for which
//! phone.

use base64::prelude::{BASE64_STANDARD, Engine};
use chacha20poly1305::aead::Aead;
use chacha20poly1305::{ChaCha20Poly1305, KeyInit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Where the chat server brings the news, and where an app asks whether anybody takes them.
pub const PATH: &str = "/_matrix/push/v1/notify";

/// Tells the server that a call begins, which it cannot know from the call itself: that is
/// encrypted, as every message. It is not, and says no more than [`Ring`]. An app trusts none of it,
/// and looks for the call.
pub const RING: &str = "app.spjall.ring";

/// In the rule of a chat that is quiet for a while: until when, in milliseconds since 1970. Nobody is
/// woken for it before that.
pub const QUIET_UNTIL: &str = "app.spjall.quiet_until";

/// What is added to an app's name for the phone's other address, the one that makes it ring.
pub const CALLS: &str = ".voip";

/// In what the phone gets: the sealed [`News`], and the chat's [`tag`].
pub const SEALED: &str = "sealed";
pub const TAG: &str = "tag";

/// The folder that an iPhone's app shares with the part of it that writes notices, by the name that
/// Apple knows, and in that the one with a copy of each account's keys.
pub const SHARED: &str = "group.app.spjall";
pub const SPARE: &str = "keys";

/// In that folder too: what somebody chose of notices, as [`Telling`] writes it.
pub const TELLING: &str = "notices";

/// Whether a notice says what a message says, and whether it is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Telling {
    pub words: bool,
    pub sound: bool,
}

impl Default for Telling {
    fn default() -> Self {
        Self { words: true, sound: true }
    }
}

impl Telling {
    /// As it stands in this file. When there is one that cannot be read, somebody has chosen something:
    /// then the words stay where they are.
    pub fn of(file: &std::path::Path) -> Self {
        match std::fs::read_to_string(file) {
            Ok(text) => Self::read(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => Self { words: false, sound: true },
        }
    }

    pub fn read(text: &str) -> Self {
        let says = |word| text.lines().any(|line| line.trim() == word);
        Self { words: !says("no words"), sound: !says("no sound") }
    }

    pub fn write(self) -> &'static str {
        match (self.words, self.sound) {
            (true, true) => "",
            (true, false) => "no sound\n",
            (false, true) => "no words\n",
            (false, false) => "no words\nno sound\n",
        }
    }
}

const NONCE: usize = 12;

/// The content of a [`RING`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ring {
    /// The phones are to ring, as in a chat of two. Else it is only said.
    pub rings: bool,
    pub video: bool,
    /// Nobody waits any longer after that, in milliseconds since 1970.
    pub until: u64,
}

/// What an app tells our server about its phone, beside its address at Apple.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phone {
    /// What only the two of them know, in base64.
    pub key: String,
    /// The app is not from TestFlight or the App Store. Apple has another server for these.
    #[serde(default)]
    pub trying: bool,
}

/// Something that happened in a chat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct News {
    pub room: String,
    pub event: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub sender: Option<String>,
    /// What the sender goes by.
    pub name: Option<String>,
    /// What the chat is called, if anything.
    pub chat: Option<String>,
    /// Of an encrypted message this is encrypted here as well.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<serde_json::Value>,
}

/// Known to one phone and our server.
#[derive(Clone, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl Key {
    pub fn new() -> Result<Self, getrandom::Error> {
        let mut key = [0; 32];
        getrandom::fill(&mut key)?;
        Ok(Self(key))
    }

    pub fn read(text: &str) -> Option<Self> {
        Some(Self(BASE64_STANDARD.decode(text).ok()?.try_into().ok()?))
    }

    pub fn write(&self) -> String {
        BASE64_STANDARD.encode(self.0)
    }

    /// `None` when the system has no randomness, which is as good as never.
    pub fn seal(&self, news: &News) -> Option<String> {
        let mut nonce = [0; NONCE];
        getrandom::fill(&mut nonce).ok()?;
        let plain = serde_json::to_vec(news).ok()?;
        let sealed = self.cipher().encrypt(&nonce.into(), &*plain).ok()?;
        Some(BASE64_STANDARD.encode([&nonce[..], &sealed].concat()))
    }

    /// `None` when it is not from somebody who knows the key.
    pub fn open(&self, sealed: &str) -> Option<News> {
        let sealed = BASE64_STANDARD.decode(sealed).ok()?;
        let (nonce, sealed) = sealed.split_first_chunk::<NONCE>()?;
        let plain = self.cipher().decrypt(&(*nonce).into(), sealed).ok()?;
        serde_json::from_slice(&plain).ok()
    }

    /// What a chat is called where Apple sees it: with that the phone shows one notice for each
    /// chat, and the app finds it again.
    pub fn tag(&self, room: &str) -> String {
        let hash = Sha256::new().chain_update(self.0).chain_update(room).finalize();
        hash[..16].iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn cipher(&self) -> ChaCha20Poly1305 {
        ChaCha20Poly1305::new(&self.0.into())
    }
}

/// Not the key, wherever it would end up.
impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_chosen_of_notices_is_read_as_it_was_written() {
        for (words, sound) in [(true, true), (true, false), (false, true), (false, false)] {
            let telling = Telling { words, sound };
            assert_eq!(Telling::read(telling.write()), telling);
        }
    }

    #[test]
    fn only_who_has_the_key_can_open_it() {
        let news = News { room: "!a:x".into(), name: Some("Anna".into()), ..News::default() };
        let key = Key::new().unwrap();
        let sealed = key.seal(&news).unwrap();
        assert!(!sealed.contains("Anna") && sealed != key.seal(&news).unwrap());
        assert_eq!(Key::read(&key.write()).unwrap().open(&sealed), Some(news));
        assert_eq!(Key::new().unwrap().open(&sealed), None);
        let mut other = BASE64_STANDARD.decode(&sealed).unwrap();
        *other.last_mut().unwrap() ^= 1;
        assert_eq!(key.open(&BASE64_STANDARD.encode(other)), None);
        assert_eq!(key.open(""), None);
        assert_eq!(Key::read("AAAA"), None);
    }

    #[test]
    fn a_chat_has_another_tag_on_every_phone() {
        let (one, other) = (Key([1; 32]), Key([2; 32]));
        assert_eq!(one.tag("!a:x"), one.tag("!a:x"));
        assert_ne!(one.tag("!a:x"), one.tag("!b:x"));
        assert_ne!(one.tag("!a:x"), other.tag("!a:x"));
        // Apple takes at most 64 letters.
        assert_eq!(one.tag("!a:x").len(), 32);
    }
}
