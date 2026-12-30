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

/// What is added to an app's name for the phone's other address, the one that makes it ring.
pub const CALLS: &str = ".voip";

/// In what the phone gets: the sealed [`News`], and the chat's [`tag`].
pub const SEALED: &str = "sealed";
pub const TAG: &str = "tag";

/// The folder that an iPhone's app shares with the part of it that writes notices, by the name that
/// Apple knows, and in that the one with a copy of each account's keys.
pub const SHARED: &str = "group.app.spjall";
pub const SPARE: &str = "keys";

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
