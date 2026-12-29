//! Permissions, as JSON Web Tokens with HMAC-SHA256: whoever knows the secret of this server, the
//! chat server and the one for call links, says who may be in which call.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail, ensure};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

/// How far apart the clocks of two servers may be, in seconds.
const LEEWAY: u64 = 60;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Claims {
    pub iss: String,
    /// Who it is for.
    pub sub: String,
    pub exp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nbf: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iat: Option<u64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub metadata: String,
    #[serde(skip_serializing_if = "HashMap::is_empty")]
    pub attributes: HashMap<String, String>,
    pub video: Grant,
    /// Of what is sent along with it, for a webhook.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha256: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Grant {
    pub room: String,
    pub room_join: bool,
    pub room_create: bool,
    pub room_list: bool,
    pub room_admin: bool,
    /// Left out, the next three are allowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_publish: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_subscribe: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_publish_data: Option<bool>,
    /// Empty: all of them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub can_publish_sources: Vec<String>,
}

impl Claims {
    /// When it was given, for taking back everything from before some moment.
    pub fn since(&self) -> Option<u64> {
        self.nbf.or(self.iat)
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

/// The one key of this server.
#[derive(Clone)]
pub struct Key {
    pub name: String,
    secret: String,
}

impl Key {
    pub fn new(name: &str, secret: &str) -> Result<Self> {
        ensure!(!name.is_empty(), "the key of the call server has no name");
        ensure!(secret.len() >= 32, "the secret of the call server is shorter than 32 letters");
        Ok(Self { name: name.into(), secret: secret.into() })
    }

    fn mac(&self, text: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.as_bytes()).expect("any length");
        mac.update(text.as_bytes());
        mac
    }

    /// Good from now, for so many seconds.
    pub fn sign(&self, claims: &Claims, lasts: u64) -> String {
        let now = now();
        let claims =
            Claims { iss: self.name.clone(), nbf: Some(now), exp: now + lasts, ..claims.clone() };
        let body = serde_json::to_vec(&claims).expect("claims are plain values");
        let text = format!(
            "{}.{}",
            BASE64_URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#),
            BASE64_URL_SAFE_NO_PAD.encode(body)
        );
        let signature = self.mac(&text).finalize().into_bytes();
        format!("{text}.{}", BASE64_URL_SAFE_NO_PAD.encode(signature))
    }

    /// What a token says, when it is ours and it is time for it.
    pub fn read(&self, token: &str) -> Result<Claims> {
        #[derive(Deserialize)]
        struct Header {
            alg: String,
        }
        let Some((text, signature)) = token.rsplit_once('.') else { bail!("no token") };
        let Some((header, body)) = text.split_once('.') else { bail!("no token") };
        // First of all, so that nothing else is read of what somebody made up.
        let signature = BASE64_URL_SAFE_NO_PAD.decode(signature)?;
        self.mac(text).verify_slice(&signature).map_err(|_| anyhow::anyhow!("not signed by us"))?;
        let header: Header = serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(header)?)?;
        ensure!(header.alg == "HS256", "another kind of signature");
        let claims: Claims = serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(body)?)?;
        ensure!(claims.iss == self.name, "of another key");
        let now = now();
        ensure!(claims.exp + LEEWAY > now, "too late");
        ensure!(claims.nbf.is_none_or(|from| from <= now + LEEWAY), "too early");
        Ok(claims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key {
        Key::new("key", "a secret for tests that is long enough").unwrap()
    }

    #[test]
    fn what_was_signed_can_be_read_and_nothing_else() {
        let claims = Claims {
            sub: "@me:here".into(),
            video: Grant { room: "r".into(), room_join: true, ..Grant::default() },
            ..Claims::default()
        };
        let token = key().sign(&claims, 60);
        let read = key().read(&token).unwrap();
        assert_eq!((read.sub, read.video), (claims.sub.clone(), claims.video.clone()));

        let other = Key::new("key", "another secret, just as long as that").unwrap();
        assert!(other.read(&token).is_err());
        let named = Key::new("other", "a secret for tests that is long enough").unwrap();
        assert!(named.read(&token).is_err());
        let (text, signature) = token.rsplit_once('.').unwrap();
        assert!(key().read(text).is_err());
        assert!(key().read(&format!("{text}.")).is_err());
        let (header, _) = text.split_once('.').unwrap();
        let admin = r#"{"iss":"key","exp":99999999999,"video":{"roomAdmin":true}}"#;
        let made_up = format!("{header}.{}.{signature}", BASE64_URL_SAFE_NO_PAD.encode(admin));
        assert!(key().read(&made_up).is_err());
    }

    #[test]
    fn a_token_has_its_time() {
        let sign = |exp: u64, nbf: Option<u64>| {
            let claims = Claims { iss: "key".into(), exp, nbf, ..Claims::default() };
            let body = BASE64_URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
            let text = format!("{}.{body}", BASE64_URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256"}"#));
            let signature = key().mac(&text).finalize().into_bytes();
            format!("{text}.{}", BASE64_URL_SAFE_NO_PAD.encode(signature))
        };
        assert!(key().read(&sign(now() + 10, None)).is_ok());
        assert!(key().read(&sign(now() - 30, None)).is_ok(), "clocks differ a little");
        assert!(key().read(&sign(now() - 90, None)).is_err());
        assert!(key().read(&sign(now() + 1000, Some(now() + 90))).is_err());
        assert!(key().read(&sign(now() + 1000, Some(now()))).is_ok());
    }
}
