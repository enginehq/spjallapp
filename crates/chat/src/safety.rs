//! Making sure that people are who they say, and that messages are not lost
//! with the device.

use crate::account::House;
use crate::words;
use anyhow::{Context, Result, ensure};
use futures_util::stream::{FuturesUnordered, select};
use futures_util::{StreamExt, pin_mut};
use matrix_sdk::deserialized_responses::TimelineEventKind;
use matrix_sdk::encryption::VerificationState;
use matrix_sdk::encryption::backups::BackupState;
use matrix_sdk::encryption::identities::UserIdentity;
use matrix_sdk::encryption::recovery::{RecoveryError, RecoveryState};
use matrix_sdk::encryption::secret_storage::SecretStorageError;
use matrix_sdk::encryption::verification::{
    CancelInfo, SasState, SasVerification, Verification, VerificationRequest,
    VerificationRequestState,
};
use matrix_sdk::event_cache::DecryptionRetryRequest;
use matrix_sdk::ruma::api::client::backup::get_latest_backup_info;
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::events::key::verification::VerificationMethod;
use matrix_sdk::ruma::events::key::verification::cancel::CancelCode;
use matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent;
use matrix_sdk::ruma::events::room::encrypted::OriginalSyncRoomEncryptedEvent;
use matrix_sdk::ruma::{OwnedRoomId, OwnedUserId, UserId};
use matrix_sdk::send_queue::LocalEchoContent;
use matrix_sdk::{Room, SqliteStoreConfig};
use matrix_sdk_base::crypto::secret_storage::SecretStorageKey;
use matrix_sdk_base::crypto::store::CryptoStore;
use matrix_sdk_base::store::QueueWedgeError;
use matrix_sdk_sqlite::SqliteCryptoStore;
use serde::{Deserialize, Serialize};
use spjallapp_model::{Backup, CheckStep, Checking, Device, Person, PersonId};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinSet;

/// The comparing of pictures that is going on.
#[derive(Default)]
pub struct Safe(Mutex<Option<Check>>);

/// A recovery key that somebody still has to write down.
#[derive(Serialize, Deserialize)]
struct NewKey {
    words: String,
    /// It may not open everything yet.
    half: bool,
    /// What the server called this key, and those that were there before it. While it is half made,
    /// any other one is of another device, and somebody has that on paper.
    mine: Vec<Option<String>>,
}

/// The backup that the server has.
#[derive(Debug, PartialEq)]
pub enum There {
    Nothing,
    /// The one that this device has the key to.
    Mine,
    /// Another one, and its name.
    Other(String),
}

struct Check {
    /// One for each device that was asked, until one of them answers.
    requests: Vec<VerificationRequest>,
    pictures: Option<SasVerification>,
    /// Said "they differ" ourselves, so the end needs no other reason.
    differ: bool,
}

impl Check {
    fn id(&self) -> &str {
        self.requests[0].flow_id()
    }
}

const QUARTER: Duration = Duration::from_millis(250);

/// Where the recovery key is until somebody has written it down.
const NEW_KEY: &str = "spjallapp.recovery-key";

/// Only pictures: there is no camera in the chat to scan a code with.
const HOW: [VerificationMethod; 1] = [VerificationMethod::SasV1];

pub async fn watch(house: &Arc<House>) {
    house.run(watch_device(house.clone()));
    house.run(watch_backup(house.clone()));
    house.run(watch_locked(house.clone()));
    house.run(fetch_keys(house.clone()));
    if !matches!(house.get::<NewKey>(NEW_KEY).await, Ok(None)) {
        let alone = house.making_key.clone().lock_owned().await;
        let home = house.clone();
        house.run(async move {
            home.find_new_key().await;
            drop(alone);
        });
    }

    // Somebody asks to compare. Other apps ask people in the chat instead of
    // on the device; the SDK loses what it cannot decrypt at once there.
    let weak = Arc::downgrade(house);
    house.client.add_event_handler(async move |event: ToDeviceKeyVerificationRequestEvent| {
        if let Some(house) = weak.upgrade() {
            // By itself: the sync waits for whoever handles what it brings.
            house.clone().run(async move {
                let flow = event.content.transaction_id.to_string();
                house.asked(&event.sender, &flow).await;
            });
        }
    });
}

/// Locked messages in chats that are not open. The open one looks after its own, see `open.rs`.
async fn watch_locked(house: Arc<House>) {
    let (tell, mut came) = tokio::sync::mpsc::unbounded_channel();
    // What could be decrypted is not of this kind any more.
    house.client.add_event_handler(async move |_: OriginalSyncRoomEncryptedEvent, room: Room| {
        let _ = tell.send(room.room_id().to_owned());
    });
    // It may have been closed right after somebody was accepted.
    for room in house.client.joined_rooms() {
        house.unlock(&room).await;
    }
    let mut trying = JoinSet::new();
    let mut chats = HashMap::new();
    while let Some(chat) = came.recv().await {
        let Some(room) = house.client.get_room(&chat) else { continue };
        while trying.try_join_next().is_some() {}
        let home = house.clone();
        let tries = trying.spawn(async move {
            for wait in [1, 4, 15, 60] {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                if !home.unlock(&room).await {
                    return;
                }
            }
        });
        // From the beginning for the newest, which takes the others along.
        if let Some(before) = chats.insert(chat, tries) {
            before.abort();
        }
    }
}

async fn watch_device(house: Arc<House>) {
    let mut state = house.client.encryption().verification_state();
    let mut now = state.get();
    loop {
        let device = match now {
            VerificationState::Unknown => Device::Unknown,
            VerificationState::Verified => {
                house.see_my_signature().await;
                Device::Trusted
            }
            VerificationState::Unverified => {
                // Every account is like that for a moment, until its first device has made its
                // identity. Nobody is to be asked to do anything about that.
                let mut waited = 0;
                let next = loop {
                    if let Ok(next) = tokio::time::timeout(QUARTER, state.next()).await {
                        break Some(next);
                    }
                    waited += 1;
                    if waited >= 40 || waited >= 4 && house.has_identity().await {
                        break None;
                    }
                };
                match next {
                    Some(Some(next)) => {
                        now = next;
                        continue;
                    }
                    Some(None) => return,
                    None => Device::Unconfirmed,
                }
            }
        };
        house.desk.change(|view| view.safety.device = device);
        if device == Device::Trusted {
            house.send_held_back().await;
        }
        match state.next().await {
            Some(next) => now = next,
            None => return,
        }
    }
}

async fn watch_backup(house: Arc<House>) {
    let encryption = house.client.encryption();
    let (recovery, backups) = (encryption.recovery(), encryption.backups());
    // The first is about the key that was written down, the second about the messages.
    let changes = select(recovery.state_stream().map(drop), backups.state_stream().map(drop));
    pin_mut!(changes);
    while let Some(()) = changes.next().await {
        let backup = match recovery.state() {
            RecoveryState::Unknown => Backup::Unknown,
            RecoveryState::Enabled if backups.are_enabled().await => Backup::On,
            RecoveryState::Enabled => match backups.state() {
                BackupState::Creating | BackupState::Enabling | BackupState::Resuming => {
                    Backup::Unknown
                }
                _ => Backup::Off,
            },
            RecoveryState::Disabled => Backup::Off,
            RecoveryState::Incomplete => Backup::Locked,
        };
        // Noted now, because the app may be closed at any time after it is unlocked.
        if backup == Backup::Locked {
            Fetched::default().write(&house).await;
        }
        house.desk.change(|view| view.safety.backup = backup);
        if backup == Backup::On {
            house.new_keys.notify_one();
        }
    }
}

/// The chats whose old keys have come from the backup. It is on the disk of a device that has seen a
/// backup it could not open, and only there: any other was given every key when it was new.
#[derive(Default, Serialize, Deserialize)]
struct Fetched(BTreeSet<OwnedRoomId>);

impl Fetched {
    const NAME: &str = "spjallapp.fetched";

    /// Nothing when there is nothing to fetch.
    async fn read(house: &House) -> Result<Option<Self>> {
        house.get(Self::NAME).await
    }

    async fn write(&self, house: &House) {
        if let Err(error) = house.put(Self::NAME, self).await {
            log::warn!("noting whose old keys have come: {error:#}");
        }
    }
}

/// What this device was given before it got the key to the backup is still locked, also in chats that
/// nobody opens, and could not be found. So the old keys of every chat are fetched, once and one chat
/// after another. When the app is closed before the end it goes on the next time.
async fn fetch_keys(house: Arc<House>) {
    const FIRST: Duration = Duration::from_secs(5);
    let backups = house.client.encryption().backups();
    let mut wait = FIRST;
    let mut missed = false;
    loop {
        // Until the backup is open, there is another chat, or it is time to try again.
        let news = house.new_keys.notified();
        if missed {
            let _ = tokio::time::timeout(wait, news).await;
            wait = (wait * 2).min(Duration::from_secs(300));
        } else {
            news.await;
            wait = FIRST;
        }
        missed = false;
        let mut came = false;
        for room in house.client.joined_rooms() {
            let id = room.room_id();
            // Read again each time: the backup may have been locked since.
            let fetched = match Fetched::read(&house).await {
                Ok(Some(fetched)) => fetched,
                Ok(None) => break,
                Err(error) => {
                    log::warn!("whose old keys have come: {error:#}");
                    missed = true;
                    break;
                }
            };
            if fetched.0.contains(id) {
                continue;
            }
            match backups.download_room_keys_for_room(id).await {
                // The SDK says this also when the backup is locked, and has done nothing then.
                Ok(()) if !backups.are_enabled().await => break,
                Ok(()) => {
                    came = true;
                    if let Ok(Some(mut fetched)) = Fetched::read(&house).await {
                        fetched.0.insert(id.to_owned());
                        fetched.write(&house).await;
                    } else {
                        // Once more is better than never.
                        missed = true;
                    }
                }
                Err(error) => {
                    log::warn!("the old keys of a chat: {error}");
                    missed = true;
                }
            }
        }
        if came {
            house.new_chat.notify_one();
        }
    }
}

impl House {
    async fn has_identity(&self) -> bool {
        let Some(me) = self.client.user_id() else {
            return false;
        };
        matches!(self.client.encryption().get_user_identity(me).await, Ok(Some(_)))
    }

    async fn unlock_from(&self, who: &UserId) {
        for room in self.client.joined_rooms() {
            if matches!(room.get_member_no_sync(who).await, Ok(Some(_))) {
                self.unlock(&room).await;
            }
        }
    }

    /// Tries the locked ones of the newest messages again, whether the chat is open or not. What the
    /// list says of a chat depends on them. Tells whether there are any.
    async fn unlock(&self, room: &Room) -> bool {
        let Some(cache) = self.client.event_cache() else {
            return false;
        };
        let events = match cache.room(room.room_id()).await {
            Ok((newest, _guards)) => newest.events().await,
            Err(error) => Err(error),
        };
        let events = match events {
            Ok(events) => events,
            Err(error) => {
                log::warn!("locked messages: {error}");
                return false;
            }
        };
        let sessions: BTreeSet<_> = events
            .into_iter()
            .filter_map(|event| match event.kind {
                TimelineEventKind::UnableToDecrypt { utd_info, .. } => utd_info.session_id,
                _ => None,
            })
            .collect();
        if sessions.is_empty() {
            return false;
        }
        cache.request_decryption(DecryptionRetryRequest {
            room_id: room.room_id().to_owned(),
            utd_session_ids: sessions,
            refresh_info_session_ids: BTreeSet::new(),
        });
        true
    }

    /// Messages that could not go because it was not certain who somebody is, or who I am. The ones
    /// that still cannot go come back.
    async fn send_held_back(&self) {
        let waiting = match self.client.send_queue().local_echoes().await {
            Ok(waiting) => waiting,
            Err(error) => return log::warn!("what was held back: {error}"),
        };
        for echo in waiting.into_values().flatten() {
            if let LocalEchoContent::Event { send_handle, send_error: Some(why), .. } = echo.content
                && let QueueWedgeError::InsecureDevices { .. }
                | QueueWedgeError::IdentityViolations { .. }
                | QueueWedgeError::CrossVerificationRequired = why
                && let Err(error) = send_handle.unwedge().await
            {
                log::warn!("sending what was held back: {error}");
            }
        }
    }

    /// Waits until this device has seen for itself that it is signed. Just
    /// after signing it may still hold an older answer from the server, and
    /// then it refuses to send anything.
    async fn see_my_signature(&self) {
        let Some(me) = self.client.user_id() else {
            return;
        };
        let encryption = self.client.encryption();
        for _ in 0..20 {
            let device = encryption.get_own_device().await.ok().flatten();
            let identity = encryption.get_user_identity(me).await.ok().flatten();
            let signed = device.as_ref().is_some_and(|device| device.is_cross_signed_by_owner());
            if signed && identity.is_some_and(|identity| identity.is_verified()) {
                return;
            }
            if let Err(error) = encryption.request_user_identity(me).await {
                log::debug!("my own devices: {error}");
            }
            // The server drops a signature of a device that it does not know yet, as when somebody
            // is very quick with the recovery key.
            let mine = encryption.cross_signing_status().await;
            if let Some(device) = device.filter(|_| !signed)
                && mine.is_some_and(|mine| mine.is_complete())
                && let Err(error) = device.verify().await
            {
                log::debug!("signing this device: {error}");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        log::warn!("the server does not show this device's signature");
    }

    /// With `making_key` held. `replace` is the backup that this device cannot open and that somebody
    /// agreed to lose.
    pub async fn make_recovery_key(&self, replace: Option<&str>) -> Result<()> {
        // The last one still has to be written down.
        if self.desk.view.lock().unwrap().safety.new_key.is_some() {
            return Ok(());
        }
        let encryption = self.client.encryption();
        // The recovery key opens what this device has put behind it. Without my identity in there it
        // would confirm nobody, and the good backup of another device may be gone for it.
        let identity = encryption.cross_signing_status().await;
        ensure!(
            identity.is_some_and(|identity| identity.is_complete()),
            "{}",
            words::confirm_first()
        );
        // Before anything is changed: this device hears of a new backup of another one only when it
        // has something to put into the old one, and may think that all is well.
        let there = self.backup_there().await?;
        let other = match &there {
            There::Other(name) if replace != Some(name) => Some(name.as_str().into()),
            _ => None,
        };
        let asks = other.is_some();
        self.desk.change(|view| view.safety.other_backup = other);
        if asks {
            return Ok(());
        }
        self.lock(there).await
    }

    /// Puts a new key in front of the backup and of my identity. If the app ends before this is done,
    /// [`House::find_new_key`] does it again with another one, for nobody has seen this one.
    async fn lock(&self, there: There) -> Result<()> {
        let key = SecretStorageKey::new();
        // The one before it is worth nothing from the moment that the server has this one, so it must
        // not be lost however the app ends.
        let before = self.get::<NewKey>(NEW_KEY).await?.filter(|before| before.half);
        let mut mine = match before {
            Some(before) => before.mine,
            None => vec![self.default_key().await?],
        };
        mine.push(Some(key.key_id().to_owned()));
        let mut new = NewKey { words: key.to_base58(), half: true, mine };
        self.put(NEW_KEY, &new).await?;
        let encryption = self.client.encryption();
        let recovery = encryption.recovery();
        let backups = encryption.backups();
        if there != There::Mine {
            // It comes before the other one, of which nothing is deleted: should another device have
            // been quicker, what that one kept is still on the server. The SDK's `enable` would not
            // do it, and may believe that mine is still there.
            backups.create().await?;
        }
        if recovery.state() == RecoveryState::Enabled && backups.are_enabled().await {
            recovery.reset_key().with_key(&key).await?;
        } else {
            recovery.enable().with_key(&key).await?;
        }
        new.half = false;
        self.put(NEW_KEY, &new).await?;
        self.show_new_key(&new.words);
        Ok(())
    }

    /// What the server calls the key that opens everything. None after somebody started over.
    async fn default_key(&self) -> Result<Option<String>> {
        let secrets = self.client.encryption().secret_storage();
        let key = secrets.fetch_default_key_id().await?;
        Ok(key.and_then(|key| key.get_field::<String>("key").ok()?))
    }

    fn show_new_key(&self, key: &str) {
        self.desk.change(|view| view.safety.new_key = Some(key.into()));
    }

    pub async fn backup_there(&self) -> Result<There> {
        let there = match self.client.send(get_latest_backup_info::v3::Request::new()).await {
            Ok(there) => there.version,
            Err(error) if error.client_api_error_kind() == Some(&ErrorKind::NotFound) => {
                return Ok(There::Nothing);
            }
            Err(error) => return Err(error.into()),
        };
        // The SDK does not tell which one it has.
        let config = SqliteStoreConfig::new(&self.folder).key(Some(&self.key.key()?));
        let store = SqliteCryptoStore::open_with_config(&config).await?;
        let mine = store.load_backup_keys().await?.backup_version;
        Ok(match mine {
            Some(mine) if mine == there => There::Mine,
            _ => There::Other(there),
        })
    }

    /// A key that was made, but that nobody has said to have written down: the app may have ended
    /// before. With `making_key` held, for until this is over nobody knows if it is worth something.
    pub async fn find_new_key(&self) {
        let mut wait = Duration::from_secs(1);
        loop {
            let found = async {
                let Some(new) = self.get::<NewKey>(NEW_KEY).await? else { return Ok(None) };
                if new.half {
                    let encryption = self.client.encryption();
                    let identity = encryption.cross_signing_status().await;
                    let there = self.backup_there().await?;
                    // Otherwise nothing has been changed, or somebody else was here since.
                    let mine = !matches!(there, There::Other(_))
                        && new.mine.contains(&self.default_key().await?);
                    if mine && identity.is_some_and(|identity| identity.is_complete()) {
                        self.lock(there).await?;
                    } else {
                        self.remove(NEW_KEY).await?;
                    }
                    return Ok(None);
                }
                let secrets = self.client.encryption().secret_storage();
                match secrets.open_secret_store(&new.words).await {
                    Ok(_) => Ok(Some(new.words)),
                    // It never got there, or another one took its place.
                    // It cannot be read either when somebody started over, and it says nothing.
                    Err(
                        SecretStorageError::SecretStorageKey(_)
                        | SecretStorageError::MissingKeyInfo { .. }
                        | SecretStorageError::Json(_),
                    ) => {
                        self.remove(NEW_KEY).await?;
                        Ok(None)
                    }
                    Err(error) => Err(anyhow::Error::from(error)),
                }
            };
            match found.await {
                Ok(Some(key)) => return self.show_new_key(&key),
                Ok(None) => return,
                Err(error) => log::warn!("a recovery key that was made before: {error:#}"),
            }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(Duration::from_secs(60));
        }
    }

    /// Somebody has it on paper.
    pub async fn key_seen(&self) {
        if let Err(error) = self.remove(NEW_KEY).await {
            log::warn!("removing a recovery key: {error:#}");
        }
    }

    pub async fn use_recovery_key(&self, key: &str) -> Result<()> {
        let recovery = self.client.encryption().recovery();
        if let Err(error) = recovery.recover(key.trim()).await {
            // Anything else, such as a server that is away, says nothing about the key.
            if let RecoveryError::SecretStorage(SecretStorageError::SecretStorageKey(error)) =
                &error
            {
                log::warn!("recovery key: {error}");
                self.desk.trouble(words::wrong_recovery_key());
                return Ok(());
            }
            return Err(error.into());
        }
        self.see_my_signature().await;
        Ok(())
    }

    async fn identity(&self, who: &UserId) -> Result<UserIdentity> {
        let encryption = self.client.encryption();
        match encryption.get_user_identity(who).await? {
            Some(identity) => Ok(identity),
            None => encryption
                .request_user_identity(who)
                .await?
                .with_context(|| words::no_identity().to_string()),
        }
    }

    pub async fn check_my_device(self: &Arc<Self>) -> Result<()> {
        let encryption = self.client.encryption();
        let me = self.client.user_id().context("not signed in")?;
        if !encryption.has_devices_to_verify_against().await? {
            // This device may be too new to know of the others.
            encryption.request_user_identity(me).await?;
            ensure!(
                encryption.has_devices_to_verify_against().await?,
                "{}",
                words::no_other_device()
            );
        }
        let request =
            self.identity(me).await?.request_verification_with_methods(HOW.to_vec()).await?;
        self.follow(vec![request], CheckStep::Waiting);
        Ok(())
    }

    pub async fn check_person(self: &Arc<Self>, who: &PersonId) -> Result<()> {
        let who = UserId::parse(&*who.0)?;
        self.identity(&who).await?;
        let mut requests = Vec::new();
        for device in self
            .client
            .encryption()
            .get_user_devices(&who)
            .await?
            .devices()
            .filter(|device| device.is_cross_signed_by_owner())
        {
            let how = HOW.to_vec();
            requests.push(device.request_verification_with_methods(how).await?);
        }
        ensure!(!requests.is_empty(), "{}", words::no_identity());
        self.follow(requests, CheckStep::Waiting);
        Ok(())
    }

    pub async fn accept_change(&self, who: &PersonId) -> Result<()> {
        let identity = self.identity(&UserId::parse(&*who.0)?).await?;
        if identity.was_previously_verified() && !identity.is_verified() {
            identity.withdraw_verification().await?;
        }
        identity.pin().await?;
        self.send_held_back().await;
        self.client.send_queue().set_enabled(true).await;
        // And what they said in the meantime can be read.
        self.unlock_from(identity.user_id()).await;
        Ok(())
    }

    /// Somebody asks to compare pictures.
    async fn asked(self: &Arc<Self>, who: &OwnedUserId, flow: &str) {
        let encryption = self.client.encryption();
        let mut request = encryption.get_verification_request(who, flow).await;
        // It may come from a device that is too new to be known here.
        for wait in [0, 100, 250, 500, 1000, 2000, 4000] {
            if request.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(wait)).await;
            if let Err(error) = encryption.request_user_identity(who).await {
                log::warn!("who asks to compare: {error}");
            }
            request = encryption.get_verification_request(who, flow).await;
        }
        // Too old, or already answered on another device.
        if let Some(request) = request
            && matches!(request.state(), VerificationRequestState::Requested { .. })
        {
            self.follow(vec![request], CheckStep::Asked);
        }
    }

    /// Shows how far the comparing has come until it is over.
    fn follow(self: &Arc<Self>, requests: Vec<VerificationRequest>, step: CheckStep) {
        let who = requests[0].other_user_id();
        let with = match self.me() {
            Some(me) if *me.id.0 == *who.as_str() => me,
            _ => self.person(who),
        };
        // First, so that whoever sees it can answer it.
        // Both at once, or two that ask at the same time could each get one of them.
        let mut safe = self.safe.0.lock().unwrap();
        let before =
            safe.replace(Check { requests: requests.clone(), pictures: None, differ: false });
        self.desk.change(|view| {
            view.safety.checking = Some(Checking {
                id: requests[0].flow_id().into(),
                own: requests[0].is_self_verification(),
                with,
                step,
            });
        });
        drop(safe);
        let house = self.clone();
        self.run(async move {
            // Two at a time would only confuse.
            for request in before.iter().flat_map(|before| &before.requests) {
                give_up(request).await;
            }
            if let Err(error) = house.compare(&requests).await {
                log::warn!("comparing pictures: {error:#}");
                house.step(&requests, CheckStep::Stopped(words::error(&error)));
            }
        });
    }

    /// Who this is, from the chats that are known.
    fn person(&self, id: &UserId) -> Person {
        let view = self.desk.view.lock().unwrap();
        let known = view.open.as_ref().and_then(|open| {
            let member = open.members.iter().find(|member| *member.person.id.0 == *id.as_str())?;
            Some(member.person.clone())
        });
        known.unwrap_or_else(|| Person {
            id: id.as_str().into(),
            name: id.localpart().into(),
            picture: None,
        })
    }

    /// Shows `step`, unless another comparing has taken over.
    fn step(&self, requests: &[VerificationRequest], step: CheckStep) {
        self.desk.change(|view| {
            if let Some(checking) = &mut view.safety.checking
                && *checking.id == *requests[0].flow_id()
            {
                checking.step = step;
            }
        });
    }

    async fn compare(&self, requests: &[VerificationRequest]) -> Result<()> {
        let mut asked: FuturesUnordered<_> =
            requests.iter().map(async |request| (request, started(request).await)).collect();
        let mut why = None;
        let (request, pictures) = loop {
            match asked.next().await {
                Some((request, Ok(Started::Yes(pictures)))) => break (request, *pictures),
                Some((_, Ok(Started::No(no)))) => why = why.or(no),
                Some((_, Err(error))) => return Err(error),
                None => {
                    if let Some(why) = why {
                        self.stopped(requests, &why);
                    }
                    return Ok(());
                }
            }
        };
        for other in requests {
            if other.flow_id() != request.flow_id() {
                give_up(other).await;
            }
        }
        if let Some(check) = &mut *self.safe.0.lock().unwrap()
            && check.id() == requests[0].flow_id()
        {
            check.pictures = Some(pictures.clone());
        }
        let changes = pictures.changes();
        pin_mut!(changes);
        let mut now = pictures.state();
        loop {
            match now {
                SasState::Started { .. } if !pictures.we_started() => pictures.accept().await?,
                SasState::KeysExchanged { .. } => {
                    // None when it is over already; the next state says why.
                    if let Some(shown) = pictures.emoji() {
                        let shown = shown
                            .iter()
                            .map(|it| (it.symbol.into(), it.description.into()))
                            .collect();
                        self.step(requests, CheckStep::Compare(shown));
                    }
                }
                SasState::Confirmed => self.step(requests, CheckStep::Waiting),
                SasState::Done { .. } => {
                    // The SDK stops both when a new one begins before this
                    // one is quite over.
                    let over = over(request);
                    let _ = tokio::time::timeout(Duration::from_secs(5), over).await;
                    self.step(requests, CheckStep::Done);
                    self.unlock_from(request.other_user_id()).await;
                    return Ok(());
                }
                SasState::Cancelled(why) => {
                    self.stopped(requests, &why);
                    return Ok(());
                }
                _ => {}
            }
            now = changes.next().await.context("the comparing ended")?;
        }
    }

    fn stopped(&self, requests: &[VerificationRequest], why: &CancelInfo) {
        log::info!("comparing pictures stopped: {why:?}");
        let id = requests[0].flow_id();
        // Another one has taken over.
        let Some((step, differ)) = self.how_far(id) else {
            return;
        };
        let unanswered = step == CheckStep::Asked;
        let step = match why.cancel_code() {
            // Another device of mine took it, or they took it back.
            code if unanswered || *code == CancelCode::Accepted => {
                return self.put_away(id);
            }
            CancelCode::MismatchedSas | CancelCode::KeyMismatch => {
                CheckStep::Stopped(words::check_differs())
            }
            _ if differ => CheckStep::Stopped(words::check_differs()),
            CancelCode::Timeout => CheckStep::Stopped(words::check_too_late()),
            _ => CheckStep::Stopped(words::check_stopped()),
        };
        self.step(requests, step);
    }

    fn check(&self, id: &str) -> Option<(Vec<VerificationRequest>, Option<SasVerification>)> {
        let check = self.safe.0.lock().unwrap();
        let check = check.as_ref().filter(|check| check.id() == id)?;
        Some((check.requests.clone(), check.pictures.clone()))
    }

    /// What is on the screen of this comparing, and whether we have said that the pictures differ.
    fn how_far(&self, id: &str) -> Option<(CheckStep, bool)> {
        let check = self.safe.0.lock().unwrap();
        let differ = check.as_ref().filter(|check| check.id() == id)?.differ;
        drop(check);
        let view = self.desk.view.lock().unwrap();
        let checking = view.safety.checking.as_ref();
        let checking = checking.filter(|checking| *checking.id == *id)?;
        Some((checking.step.clone(), differ))
    }

    pub async fn check_accept(&self, id: &str) -> Result<()> {
        if let Some((requests, _)) = self.check(id) {
            self.step(&requests, CheckStep::Waiting);
            requests[0].accept_with_methods(HOW.to_vec()).await?;
        }
        Ok(())
    }

    pub async fn check_same(&self, id: &str) -> Result<()> {
        if let Some((_, Some(pictures))) = self.check(id) {
            pictures.confirm().await?;
        }
        Ok(())
    }

    /// Stops, or puts away one that is over. When the pictures are on the
    /// screen, stopping means that they are not the same.
    pub async fn check_cancel(&self, id: &str) -> Result<()> {
        let (Some((requests, pictures)), Some((step, _))) = (self.check(id), self.how_far(id))
        else {
            return Ok(());
        };
        match step {
            CheckStep::Compare(_) => {
                if let Some(check) = &mut *self.safe.0.lock().unwrap()
                    && check.id() == id
                {
                    check.differ = true;
                }
                if let Some(pictures) = pictures {
                    pictures.mismatch().await?;
                }
            }
            CheckStep::Asked | CheckStep::Waiting => {
                self.put_away(id);
                for request in &requests {
                    give_up(request).await;
                }
            }
            _ => self.put_away(id),
        }
        Ok(())
    }

    fn put_away(&self, id: &str) {
        self.safe.0.lock().unwrap().take_if(|check| check.id() == id);
        self.desk.change(|view| {
            view.safety.checking.take_if(|checking| *checking.id == *id);
        });
    }
}

enum Started {
    Yes(Box<SasVerification>),
    /// And why, unless it is done already.
    No(Option<CancelInfo>),
}

/// Waits until the other device has answered `request`.
async fn started(request: &VerificationRequest) -> Result<Started> {
    let changes = request.changes();
    pin_mut!(changes);
    let mut now = request.state();
    loop {
        match now {
            VerificationRequestState::Transitioned {
                verification: Verification::SasV1(pictures),
                ..
            } => return Ok(Started::Yes(Box::new(pictures))),
            VerificationRequestState::Ready { .. } if request.we_started() => {
                if let Some(pictures) = request.start_sas().await? {
                    return Ok(Started::Yes(Box::new(pictures)));
                }
            }
            VerificationRequestState::Cancelled(why) => return Ok(Started::No(Some(why))),
            VerificationRequestState::Done => return Ok(Started::No(None)),
            _ => {}
        }
        now = changes.next().await.context("the comparing ended")?;
    }
}

async fn over(request: &VerificationRequest) {
    let changes = request.changes();
    pin_mut!(changes);
    while !request.is_done() && !request.is_cancelled() {
        if changes.next().await.is_none() {
            return;
        }
    }
}

async fn give_up(request: &VerificationRequest) {
    if request.is_done() || request.is_cancelled() {
        return;
    }
    if let Err(error) = request.cancel().await {
        log::warn!("taking a question back: {error}");
    }
}
