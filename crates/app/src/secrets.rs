//! Where a phone keeps what opens the account again.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rune::credentials::Credentials;
use spjallapp_chat::Secrets;

/// The Keychain on an iPhone, and a key in the Keystore on Android.
pub struct OnPhone {
    /// Tells accounts apart when somebody has more than one.
    pub name: String,
    /// Where the messages are.
    pub home: PathBuf,
}

impl Secrets for OnPhone {
    fn read(&self) -> Result<Option<Vec<u8>>> {
        #[cfg(target_os = "android")]
        if let Some(found) = crate::android::secret(&self.name) {
            return found.context("the phone's store for secrets could not be read");
        }
        let found = Credentials::system().read_account(crate::ID, &self.name);
        let found = found.context("the phone's store for secrets could not be read")?;
        let Some(found) = found else { return Ok(None) };
        // An iPhone keeps this when the app is deleted, but not the messages. Without them the
        // account would be the same device twice to everybody else, so it is signed in anew.
        if !has_messages(&self.home, found.secret())? {
            log::warn!("the key is of messages that are gone");
            self.remove()?;
            return Ok(None);
        }
        // For what an older version wrote.
        #[cfg(target_os = "ios")]
        if let Err(error) = crate::iphone::stays_here(&self.name) {
            log::warn!("{error:#}");
        }
        Ok(Some(found.secret().to_vec()))
    }

    fn write(&self, secret: &[u8]) -> Result<()> {
        let written = Credentials::system().write_account(crate::ID, &self.name, secret);
        written.context("the phone's store for secrets could not be written")?;
        #[cfg(target_os = "ios")]
        crate::iphone::stays_here(&self.name)?;
        Ok(())
    }

    fn remove(&self) -> Result<()> {
        let removed = Credentials::system().delete_account(crate::ID, &self.name);
        removed.context("the phone's store for secrets could not be written")?;
        Ok(())
    }
}

/// Whether the folder is there that the secret is for. A secret that cannot be read says no more than
/// that, and a folder that cannot be looked at may well be there.
fn has_messages(home: &Path, secret: &[u8]) -> Result<bool> {
    let secret: serde_json::Value = serde_json::from_slice(secret).unwrap_or_default();
    let Some(folder) = secret["store"]["folder"].as_str() else { return Ok(true) };
    home.join(folder).try_exists().context("the messages could not be looked at")
}
