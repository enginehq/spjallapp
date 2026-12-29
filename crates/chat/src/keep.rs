//! What is needed to open the account again: kept apart from the messages, in
//! the system's own place for secrets.

use anyhow::{Context, Result};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A place for one secret.
pub trait Secrets: Send + Sync {
    fn read(&self) -> Result<Option<Vec<u8>>>;
    fn write(&self, secret: &[u8]) -> Result<()>;
    fn remove(&self) -> Result<()>;
}

/// The Keychain on a Mac, the Credential Manager on Windows, the Secret
/// Service on Linux.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub struct Keychain {
    /// Tells accounts apart when somebody has more than one.
    pub name: String,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl Keychain {
    fn entry(&self) -> Result<keyring::Entry> {
        Ok(keyring::Entry::new("Spjallapp", &self.name)?)
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl Secrets for Keychain {
    fn read(&self) -> Result<Option<Vec<u8>>> {
        match self.entry()?.get_secret() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(error).context("the keychain could not be read"),
        }
    }

    fn write(&self, secret: &[u8]) -> Result<()> {
        self.entry()?.set_secret(secret).context("the keychain could not be written")
    }

    fn remove(&self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error).context("the keychain could not be written"),
        }
    }
}

/// A plain file: for tests, where nobody can answer the Keychain's questions.
/// Whoever can read the file can read the messages.
pub struct InFile(pub PathBuf);

impl Secrets for InFile {
    fn read(&self) -> Result<Option<Vec<u8>>> {
        match std::fs::read(&self.0) {
            Ok(secret) => Ok(Some(secret)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn write(&self, secret: &[u8]) -> Result<()> {
        if let Some(folder) = self.0.parent() {
            std::fs::create_dir_all(folder)?;
        }
        Ok(std::fs::write(&self.0, secret)?)
    }

    fn remove(&self) -> Result<()> {
        match std::fs::remove_file(&self.0) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }
}

/// A signed-in device.
#[derive(Serialize, Deserialize)]
pub struct Session {
    pub server: String,
    pub person: String,
    pub device: String,
    pub token: String,
    pub store: StoreKey,
    /// Somebody signs out, and all of it is to be gone.
    #[serde(default)]
    pub leaving: bool,
}

/// Where this session's messages are, and the key to them.
#[derive(Clone, Serialize, Deserialize)]
pub struct StoreKey {
    pub folder: String,
    key: String,
}

impl StoreKey {
    pub fn new() -> Result<Self> {
        let mut random = [0; 40];
        getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("no random numbers: {e}"))?;
        let (folder, key) = random.split_at(8);
        Ok(Self {
            folder: folder.iter().map(|byte| format!("{byte:02x}")).collect(),
            key: BASE64_STANDARD.encode(key),
        })
    }

    pub fn key(&self) -> Result<Vec<u8>> {
        Ok(BASE64_STANDARD.decode(&self.key)?)
    }

    /// For the words of the messages, which are kept apart from them.
    pub fn words_key(&self) -> String {
        self.key.clone()
    }
}

impl Session {
    pub fn read(secrets: &dyn Secrets) -> Result<Option<Self>> {
        match secrets.read()? {
            Some(bytes) => {
                Ok(Some(serde_json::from_slice(&bytes).context("the saved session is damaged")?))
            }
            None => Ok(None),
        }
    }

    pub fn write(&self, secrets: &dyn Secrets) -> Result<()> {
        secrets.write(&serde_json::to_vec(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_read_back_and_removed() {
        let folder = tempfile::tempdir().unwrap();
        let secrets = InFile(folder.path().join("deep/session"));
        assert!(Session::read(&secrets).unwrap().is_none());
        let store = StoreKey::new().unwrap();
        let session = Session {
            server: "https://example.org".into(),
            person: "@anna:example.org".into(),
            device: "ABC".into(),
            token: "secret".into(),
            store: store.clone(),
            leaving: false,
        };
        session.write(&secrets).unwrap();
        let back = Session::read(&secrets).unwrap().unwrap();
        assert_eq!(back.person, "@anna:example.org");
        assert_eq!(back.store.key().unwrap(), store.key().unwrap());
        assert_eq!(store.key().unwrap().len(), 32);
        secrets.remove().unwrap();
        secrets.remove().unwrap();
        assert!(Session::read(&secrets).unwrap().is_none());
    }
}
