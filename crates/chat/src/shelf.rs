//! What we keep ourselves, beside what the SDK keeps. It is in the SDK's store, which hides the names
//! of such things but not what is in them: that is done here, with the SDK's own cipher.

use crate::account::House;
use crate::keep::StoreKey;
use anyhow::{Context, Result};
use matrix_sdk::DynStateStore;
use matrix_sdk_store_encryption::StoreCipher;
use serde::{Serialize, de::DeserializeOwned};

const CIPHER: &[u8] = b"spjallapp.cipher";

pub struct Shelf(StoreCipher);

impl Shelf {
    /// The key is kept with what it opens, and is itself only opened with the one in the keychain.
    pub async fn open(store: &DynStateStore, key: &StoreKey) -> Result<Self> {
        let key = key.key()?;
        if let Some(kept) = store.get_custom_value(CIPHER).await? {
            let cipher = StoreCipher::import_with_key(&key, &kept);
            return Ok(Self(cipher.context("what is kept beside the messages")?));
        }
        let cipher = StoreCipher::new()?;
        store.set_custom_value_no_read(CIPHER, cipher.export_with_key(&key)?).await?;
        Ok(Self(cipher))
    }
}

impl House {
    pub async fn put(&self, name: &str, what: &impl Serialize) -> Result<()> {
        let hidden = self.shelf.0.encrypt_value_data(rmp_serde::to_vec_named(what)?)?;
        let hidden = rmp_serde::to_vec_named(&hidden)?;
        let store = self.client.state_store();
        Ok(store.set_custom_value_no_read(name.as_bytes(), hidden).await?)
    }

    pub async fn get<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let hidden = self.client.state_store().get_custom_value(name.as_bytes()).await?;
        let Some(hidden) = hidden else { return Ok(None) };
        let what = self.shelf.0.decrypt_value_data(rmp_serde::from_slice(&hidden)?)?;
        Ok(Some(rmp_serde::from_slice(&what)?))
    }

    pub async fn remove(&self, name: &str) -> Result<()> {
        self.client.state_store().remove_custom_value(name.as_bytes()).await?;
        Ok(())
    }
}
