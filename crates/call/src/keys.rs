//! A key per person, as calls in chats have it: everybody sends under a key of their own, which
//! changes when somebody comes or goes.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use libwebrtc::native::frame_cryptor::{
    EncryptionState, KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions,
};
use tokio::sync::Notify;

/// Everybody's keys. They can come before the call is joined.
#[derive(Clone)]
pub struct Keys {
    pub(crate) provider: KeyProvider,
    known: Arc<Mutex<Known>>,
    /// The number of the key we send under.
    index: Arc<AtomicU8>,
    pub(crate) changed: Arc<Notify>,
}

#[derive(Default)]
struct Known {
    /// Whose keys have come.
    have: HashSet<String>,
    /// Who sent something under a key that has not come.
    missing: HashSet<String>,
    /// Of whom something could be decrypted.
    read: HashSet<String>,
}

impl Default for Keys {
    fn default() -> Self {
        Self::new()
    }
}

impl Keys {
    /// How many keys of one person are held at a time; an index is a byte, so any fits.
    pub const SLOTS: u16 = 256;

    pub fn new() -> Self {
        let provider = KeyProvider::new(KeyProviderOptions {
            shared_key: false,
            // New keys are sent, never derived from old ones: who has left could derive them too.
            ratchet_window_size: 0,
            // What other MatrixRTC apps derive with.
            ratchet_salt: b"LKFrameEncryptionKey".to_vec(),
            key_derivation_algorithm: KeyDerivationAlgorithm::HKDF,
            key_ring_size: Self::SLOTS.into(),
            // However often something cannot be decrypted, the next may be.
            failure_tolerance: -1,
        });
        // What ends with these bytes, which a server could choose, would be taken as it is and not
        // decrypted. Nothing does.
        provider.set_sif_trailer(Vec::new());
        Self {
            provider,
            known: Arc::default(),
            index: Arc::default(),
            changed: Arc::new(Notify::new()),
        }
    }

    /// Puts in `who`'s key number `index`.
    pub fn set(&self, who: &str, index: u8, key: Vec<u8>) -> bool {
        let ok = self.provider.set_key(who.to_owned(), index.into(), key);
        if ok {
            let mut known = self.known.lock().unwrap();
            known.have.insert(who.to_owned());
            known.missing.remove(who);
            drop(known);
            self.changed.notify_one();
        }
        ok
    }

    /// Sends under our own key number `index` from now on, also in a call that is joined later.
    pub fn send_under(&self, index: u8) {
        self.index.store(index, Ordering::SeqCst);
        self.changed.notify_one();
    }

    /// The number of the key we send under.
    pub fn index(&self) -> u8 {
        self.index.load(Ordering::SeqCst)
    }

    /// How decrypting what `who` sends goes now.
    pub(crate) fn heard(&self, who: &str, state: EncryptionState) {
        log::debug!("encryption of {who}: {state:?}");
        let mut known = self.known.lock().unwrap();
        match state {
            EncryptionState::Ok => {
                known.missing.remove(who);
                known.read.insert(who.to_owned());
            }
            EncryptionState::MissingKey => {
                known.missing.insert(who.to_owned());
            }
            _ => return,
        }
        drop(known);
        self.changed.notify_one();
    }

    pub(crate) fn can_read(&self, who: &str) -> bool {
        let known = self.known.lock().unwrap();
        known.have.contains(who) && !known.missing.contains(who)
    }

    pub(crate) fn has_read(&self, who: &str) -> bool {
        self.known.lock().unwrap().read.contains(who)
    }
}
