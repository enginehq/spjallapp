//! Signing in and out, and everything that runs while signed in.

use crate::keep::{Session, StoreKey};
use crate::open::{Here, Open};
use crate::safety::{Safe, There};
use crate::shelf::Shelf;
use crate::unsent::{Kept, PICTURE};
use crate::words;
use crate::{
    Desk, block, files::Files, list, marks, past, peek, people, quiet, reading, received, safety,
    search, woken,
};
use anyhow::{Context, Result, bail};
use matrix_sdk::RoomState;
use matrix_sdk::authentication::matrix::MatrixSession;
use matrix_sdk::config::RequestConfig;
use matrix_sdk::encryption::{BackupDownloadStrategy, EncryptionSettings};
use matrix_sdk::ruma::api::client::account::register;
use matrix_sdk::ruma::api::client::uiaa::{self, AuthData, AuthType, UiaaInfo};
use matrix_sdk::ruma::{OwnedRoomId, RoomId};
use matrix_sdk::search_index::SearchIndexStoreKind;
use matrix_sdk::store::QueuedRequestKind;
use matrix_sdk::{
    Client, DynStateStore, SessionChange, SessionMeta, SessionTokens, SqliteStoreConfig, StoreError,
};
use matrix_sdk_base::crypto::{CollectStrategy, DecryptionSettings, TrustRequirement};
use matrix_sdk_ui::room_list_service;
use matrix_sdk_ui::sync_service::{State, SyncService};
use spjallapp_model::{Ask, Backup, ChatId, Line, NewAccount, Pasted, Person, Stage, Unsent};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Mutex, oneshot};
use tokio::task::JoinSet;
use url::Url;

/// A signed-in account and what runs for it. Dropping it stops everything.
pub struct House {
    pub desk: Arc<Desk>,
    pub client: Client,
    pub sync: Arc<SyncService>,
    /// Held by whoever stops the connection to begin it again.
    pub connecting: Mutex<()>,
    /// The chat that the server tells more about than the others.
    pub near: std::sync::Mutex<Option<OwnedRoomId>>,
    pub files: Files,
    pub safe: Safe,
    pub open: Mutex<Option<Open>>,
    /// The one that was open before it.
    pub before: std::sync::Mutex<Option<Here>>,
    pub thrown_out: tokio::sync::Notify,
    /// Which chat is wanted, and who and what is looked for.
    pub went: Turns,
    pub people: Turns,
    pub messages: Turns,
    /// Which list of my devices is the newest.
    pub devices: Turns,
    /// There is a chat that I was not in before: for whoever looks for old messages, and for whoever
    /// fetches old keys.
    pub new_chat: tokio::sync::Notify,
    pub new_keys: tokio::sync::Notify,
    /// One recovery key at a time: a second one would make the first worthless.
    pub making_key: Arc<Mutex<()>>,
    pub shelf: Shelf,
    /// Opens the store.
    pub key: StoreKey,
    pub unsent: Kept,
    /// In which chats something is on its way to the line of what is to be sent, and how much.
    coming: std::sync::Mutex<HashMap<ChatId, usize>>,
    /// Nobody is told what I read, see `reading.rs`.
    pub quiet: AtomicBool,
    /// See `received.rs`.
    pub received: std::sync::Mutex<received::Heard>,
    /// The calls in each chat, see `past.rs`.
    pub calls: std::sync::Mutex<past::Calls>,
    /// There is another one, for the list of chats.
    pub new_calls: tokio::sync::Notify,
    /// See `marks.rs`.
    pub stars: std::sync::Mutex<marks::Stars>,
    pub starred: marks::Starred,
    /// Whoever writes a whole list anew does it one after the other, and reads it from the server.
    pub turn: tokio::sync::Mutex<()>,
    /// Which chats I am leaving: nothing is written there any more.
    pub leaving: std::sync::Mutex<HashSet<ChatId>>,
    /// The most bytes that the server takes in one file, once it has said so.
    pub largest: OnceLock<u64>,
    /// What is kept on this disk.
    pub folder: PathBuf,
    running: std::sync::Mutex<JoinSet<()>>,
    /// Where it runs, as the system may ask for something from a thread of its own.
    runtime: Handle,
    /// What is on its way to the line of what is to be sent.
    sending: std::sync::Mutex<JoinSet<()>>,
    /// Ends when what was last written in a chat has got there.
    last: std::sync::Mutex<HashMap<ChatId, oneshot::Receiver<()>>>,
}

/// Something is on its way in this chat, also if whoever sends it is stopped.
struct Coming(Arc<House>, ChatId);

impl Coming {
    fn new(house: &Arc<House>, chat: &ChatId) -> Self {
        *house.coming.lock().unwrap().entry(chat.clone()).or_default() += 1;
        Self(house.clone(), chat.clone())
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        let mut coming = self.0.coming.lock().unwrap();
        if let Some(count) = coming.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                coming.remove(&self.1);
            }
        }
    }
}

/// Tells what was asked for last from what was asked for before it and takes longer.
#[derive(Default)]
pub struct Turns(AtomicU64);

impl Turns {
    pub fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn is(&self, turn: u64) -> bool {
        self.0.load(Ordering::SeqCst) == turn
    }
}

pub async fn restore(desk: &Arc<Desk>) -> Option<Arc<House>> {
    let session = match Session::read(&*desk.options.secrets) {
        Ok(Some(session)) => session,
        Ok(None) => {
            signed_out(desk, None);
            return None;
        }
        // Without the key nothing can be opened, but it may be there again
        // the next time, so nothing is removed.
        Err(error) => {
            log::error!("{error:#}");
            signed_out(desk, Some(words::error(&error)));
            return None;
        }
    };
    let made = async {
        let client = client(desk, Url::parse(&session.server)?, &session.store).await?;
        client
            .restore_session(MatrixSession {
                meta: SessionMeta {
                    user_id: session.person.as_str().try_into()?,
                    device_id: session.device.as_str().into(),
                },
                tokens: SessionTokens { access_token: session.token.clone(), refresh_token: None },
            })
            .await?;
        if session.leaving {
            backed_up(&client).await;
            log_out(&client).await;
            rest(&client).await;
            return Ok(None);
        }
        House::open_up(desk, client, &session.store).await.map(Some)
    };
    let made = made.await;
    if session.leaving {
        if let Err(error) = made {
            log::warn!("signing out at last: {error:#}");
        }
        forget(desk, None, &folder(desk, &session.store)).await;
        return None;
    }
    match made {
        Ok(house) => house,
        Err(error) => {
            log::error!("{error:#}");
            signed_out(desk, Some(words::error(&error)));
            None
        }
    }
}

/// Signing out takes a while. If the app ends before it is done, it goes on when it is started
/// again.
pub fn note_leaving(desk: &Desk) {
    let noted = Session::read(&*desk.options.secrets).and_then(|session| match session {
        Some(mut session) => {
            session.leaving = true;
            session.write(&*desk.options.secrets)
        }
        None => Ok(()),
    });
    if let Err(error) = noted {
        log::warn!("noting that somebody signs out: {error:#}");
    }
}

pub async fn sign_in(
    desk: &Arc<Desk>,
    server: &str,
    name: &str,
    password: &str,
) -> Option<Arc<House>> {
    enter(desk, server, async |client: &Client| {
        client
            .matrix_auth()
            .login_username(name.trim(), password)
            .initial_device_display_name(&desk.options.device)
            .send()
            .await?;
        Ok(())
    })
    .await
}

pub async fn sign_up(desk: &Arc<Desk>, new: &NewAccount) -> Option<Arc<House>> {
    enter(desk, &new.server, async |client: &Client| {
        let mut request = register::v3::Request::new();
        request.username = Some(new.name.trim().to_lowercase());
        request.password = Some(new.password.clone());
        request.initial_device_display_name = Some(desk.options.device.clone());
        // The first answer says what else the server wants to know.
        let Err(answer) = client.matrix_auth().register(request.clone()).await else {
            return Ok(());
        };
        let Some(wants) = answer.as_uiaa_response() else {
            return Err(answer.into());
        };
        request.auth = Some(proof(wants, new)?);
        client.matrix_auth().register(request).await?;
        Ok(())
    })
    .await
}

fn proof(wants: &UiaaInfo, new: &NewAccount) -> Result<AuthData> {
    let session = wants.session.clone();
    let asks_for =
        |what: AuthType| wants.flows.iter().any(|flow| flow.stages == std::slice::from_ref(&what));
    if asks_for(AuthType::RegistrationToken) {
        let mut token = uiaa::RegistrationToken::new(new.invite.trim().to_owned());
        token.session = session;
        Ok(AuthData::RegistrationToken(token))
    } else if asks_for(AuthType::Dummy) {
        let mut dummy = uiaa::Dummy::new();
        dummy.session = session;
        Ok(AuthData::Dummy(dummy))
    } else {
        bail!("this server wants something for a new account that Spjallapp does not know")
    }
}

/// Makes an empty store, gets into the account with `how`, and remembers it.
async fn enter(
    desk: &Arc<Desk>,
    server: &str,
    how: impl AsyncFnOnce(&Client) -> Result<()>,
) -> Option<Arc<House>> {
    desk.change(|view| view.stage = Stage::SignedOut { busy: true, why: None });
    let store = match StoreKey::new() {
        Ok(store) => store,
        Err(error) => {
            signed_out(desk, Some(words::error(&error)));
            return None;
        }
    };
    let mut inside = None;
    let mut noted = false;
    let made = async {
        let client = client(desk, find(server).await?, &store).await?;
        how(&client).await?;
        inside = Some(client.clone());
        // Until this device is signed on the server, others do not send it
        // their keys, and it never gets the first messages.
        client.encryption().wait_for_e2ee_initialization_tasks().await;
        let session = client.matrix_auth().session().context("no session")?;
        // Before anything runs for the account: without this it could not be opened again.
        Session {
            server: client.homeserver().to_string(),
            person: session.meta.user_id.to_string(),
            device: session.meta.device_id.to_string(),
            token: session.tokens.access_token,
            store: store.clone(),
            leaving: false,
        }
        .write(&*desk.options.secrets)?;
        noted = true;
        House::open_up(desk, client, &store).await
    };
    match made.await {
        Ok(house) => Some(house),
        Err(error) => {
            log::warn!("signing in: {error:#}");
            if let Some(client) = inside {
                log_out(&client).await;
                rest(&client).await;
            }
            if noted && let Err(error) = desk.options.secrets.remove() {
                log::warn!("{error:#}");
            }
            // Nothing in it can be opened any more: its key is only here.
            let _ = tokio::fs::remove_dir_all(folder(desk, &store)).await;
            signed_out(desk, Some(words::way_in(&error)));
            None
        }
    }
}

/// After signing out: this device keeps nothing. `folder` is where it kept it.
pub async fn forget(desk: &Arc<Desk>, why: Option<Arc<str>>, folder: &Path) {
    let mut left = desk.options.secrets.remove().err();
    if let Err(error) = remove(folder).await {
        left.get_or_insert(error.into());
    }
    if let Some(spare) = &desk.options.spare
        && let Err(error) = peek::forget(spare)
    {
        left.get_or_insert(error.into());
    }
    let left = left.map(|error| {
        log::error!("forgetting an account: {error:#}");
        words::not_forgotten(&error)
    });
    signed_out(
        desk,
        match (why, left) {
            (Some(why), Some(left)) => Some(format!("{why}. {left}").into()),
            (why, left) => why.or(left),
        },
    );
}

/// Whoever was copying the keys when everything was stopped writes one more file, see `peek.rs`.
async fn remove(folder: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match tokio::fs::remove_dir_all(folder).await {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) if tries < 10 => tokio::time::sleep(Duration::from_millis(200)).await,
            done => return done,
        }
        tries += 1;
    }
}

/// Waits a while until all that this device can read is in the backup, where there is one.
async fn backed_up(client: &Client) -> bool {
    let backups = client.encryption().backups();
    let done = backups.wait_for_steady_state().into_future();
    match tokio::time::timeout(Duration::from_secs(10), done).await {
        Ok(Ok(())) => true,
        Ok(Err(error)) => {
            log::warn!("the backup before signing out: {error}");
            false
        }
        Err(_) => false,
    }
}

/// If the server is away the device stays in its list, but this device forgets all the same.
async fn log_out(client: &Client) {
    // The SDK would try for a quarter of an hour.
    match tokio::time::timeout(Duration::from_secs(10), client.logout()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => log::warn!("signing out at the server: {error}"),
        Err(_) => log::warn!("signing out at the server took too long"),
    }
}

/// Waits until the SDK is done with the disk, also with what it does by itself, such as noting that
/// a message was sent.
async fn rest(client: &Client) {
    match tokio::time::timeout(Duration::from_secs(10), client.pause()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => log::warn!("closing what is kept: {error}"),
        Err(_) => log::warn!("closing what is kept took too long"),
    }
}

fn signed_out(desk: &Desk, why: Option<Arc<str>>) {
    desk.change(|view| {
        *view = spjallapp_model::View {
            stage: Stage::SignedOut { busy: false, why },
            ..Default::default()
        };
    });
}

fn folder(desk: &Desk, store: &StoreKey) -> PathBuf {
    desk.options.home.join(&store.folder)
}

/// Turns what somebody typed into the server's address.
async fn find(typed: &str) -> Result<Url> {
    let typed = typed.trim().trim_end_matches('/');
    let (scheme, name) = match typed.split_once("://") {
        Some((scheme, name)) => (Some(scheme), name),
        None => (None, typed),
    };
    let here = is_this_machine(name);
    match scheme {
        // The password goes to this address, so it must not be readable on
        // the way.
        Some("http") if !here => bail!("the address must start with https://"),
        Some(_) => Ok(Url::parse(typed)?),
        None if here => Ok(Url::parse(&format!("http://{name}"))?),
        None => {
            let found = Client::builder()
                .server_name(name.try_into().context("not a server's name")?)
                .build()
                .await?;
            Ok(found.homeserver())
        }
    }
}

fn is_this_machine(name: &str) -> bool {
    Url::parse(&format!("http://{name}")).is_ok_and(|url| match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    })
}

/// Whose messages are opened at all.
pub fn trusts() -> DecryptionSettings {
    DecryptionSettings { sender_device_trust_requirement: TrustRequirement::CrossSignedOrLegacy }
}

async fn client(desk: &Desk, server: Url, store: &StoreKey) -> Result<Client> {
    let folder = folder(desk, store);
    tokio::fs::create_dir_all(&folder).await?;
    Ok(Client::builder()
        .homeserver_url(server)
        .sqlite_store_with_config_and_cache_path(
            SqliteStoreConfig::new(&folder).key(Some(&store.key()?)),
            None::<PathBuf>,
        )
        .search_index_store(SearchIndexStoreKind::EncryptedDirectory(
            folder.join("search"),
            store.words_key(),
        ))
        .with_enable_automatic_back_pagination(true)
        .request_config(RequestConfig::new().timeout(Duration::from_secs(30)))
        .with_encryption_settings(EncryptionSettings {
            auto_enable_cross_signing: true,
            backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
            auto_enable_backups: true,
        })
        // Keys go only to devices that their owner has signed, and only
        // messages from such devices are believed. A server that adds a
        // device to somebody's account gets nothing. "Legacy" is what the SDK
        // calls keys from the backup: without it a restored device could read
        // nothing old. Such messages are shown as doubtful.
        .with_room_key_recipient_strategy(CollectStrategy::IdentityBasedStrategy)
        .with_decryption_settings(trusts())
        .build()
        .await?)
}

impl House {
    async fn open_up(desk: &Arc<Desk>, client: Client, key: &StoreKey) -> Result<Arc<Self>> {
        let folder = folder(desk, key);
        let sync = SyncService::builder(client.clone()).with_offline_mode();
        let sync = Arc::new(sync.build().await?);
        let been_here = !client.rooms().is_empty();
        let house = Arc::new(Self {
            desk: desk.clone(),
            files: Files::default(),
            safe: Safe::default(),
            open: Mutex::default(),
            before: std::sync::Mutex::default(),
            thrown_out: tokio::sync::Notify::new(),
            went: Turns::default(),
            people: Turns::default(),
            messages: Turns::default(),
            devices: Turns::default(),
            new_chat: tokio::sync::Notify::new(),
            new_keys: tokio::sync::Notify::new(),
            making_key: Arc::default(),
            shelf: Shelf::open(client.state_store(), key).await?,
            key: key.clone(),
            unsent: Kept::default(),
            coming: std::sync::Mutex::default(),
            quiet: AtomicBool::default(),
            received: std::sync::Mutex::default(),
            calls: std::sync::Mutex::default(),
            new_calls: tokio::sync::Notify::new(),
            stars: std::sync::Mutex::default(),
            starred: marks::Starred::default(),
            turn: tokio::sync::Mutex::default(),
            leaving: std::sync::Mutex::default(),
            largest: OnceLock::new(),
            folder,
            running: std::sync::Mutex::default(),
            runtime: Handle::current(),
            sending: std::sync::Mutex::default(),
            last: std::sync::Mutex::default(),
            connecting: Mutex::default(),
            near: std::sync::Mutex::default(),
            sync,
            client,
        });
        // In case there was no time for it when the app was closed. Before anything looks into the
        // chats, see `forget_left`.
        house.forget_left().await;
        house.tidy_line().await;
        house.find_unsent().await;
        house.show_me().await?;
        house.run(send_the_rest(house.clone()));
        house.run(woken::register(house.clone()));
        house.run(peek::spare(house.clone()));
        house.run(watch_line(house.clone()));
        house.run(watch_sending(house.clone()));
        house.run(watch_session(house.clone()));
        house.run(list::watch(house.clone()));
        house.run(people::get_to_know(house.clone()));
        safety::watch(&house).await;
        reading::watch(&house).await;
        received::watch(&house).await;
        block::watch(&house).await;
        marks::watch(&house).await;
        house.run(quiet::watch(house.clone()));
        house.run(past::watch(house.clone()));
        house.sync.start().await;
        if been_here {
            house.run(hear_of_calls(house.clone()));
        }
        house.run(search::look_back(house.clone()));
        *desk.house.lock().unwrap() = Arc::downgrade(&house);
        desk.client.send_replace(Some(house.client.clone()));
        Ok(house)
    }

    /// Runs `work` for as long as the house stands. The tasks hold the house
    /// themselves, so it is [`House::close`] that ends them.
    pub fn run(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut running = self.running.lock().unwrap();
        while running.try_join_next().is_some() {}
        running.spawn_on(work, &self.runtime);
    }

    pub async fn show_me(&self) -> Result<()> {
        let id = self.client.user_id().context("not signed in")?;
        // What was known the last time will do when the server is away.
        let account = self.client.account();
        let (name, picture) = tokio::join!(account.get_display_name(), account.get_avatar_url());
        let me = Person {
            id: id.as_str().into(),
            name: match name {
                Ok(Some(name)) => name.into(),
                _ => id.localpart().into(),
            },
            picture: picture.ok().flatten().map(|uri| self.files.plain(uri)),
        };
        let server = id.server_name().as_str().into();
        self.desk.change(|view| view.stage = Stage::Ready { me, server });
        Ok(())
    }

    pub async fn sign_out(&self) {
        self.stop().await;
        log_out(&self.client).await;
        rest(&self.client).await;
    }

    /// Whether a recovery key was just made that nobody has written down yet. The one before it is
    /// worth nothing any more.
    pub async fn key_waits(&self) -> bool {
        let made = self.making_key.lock();
        let made = tokio::time::timeout(Duration::from_secs(10), made).await;
        made.is_err() || self.desk.view.lock().unwrap().safety.new_key.is_some()
    }

    /// Whether there was a backup when somebody was `told` about it, and is none now.
    pub fn backup_gone(&self, told: Backup) -> bool {
        told == Backup::On && self.desk.view.lock().unwrap().safety.backup != Backup::On
    }

    /// Whether nothing is lost with this device: what was written is sent, and all is in the backup.
    /// Whoever has no backup has been told.
    pub async fn can_go(&self) -> bool {
        if !self.all_sent(None).await {
            return false;
        }
        // Nothing is sent any more in a chat that I am not in, so it comes back. After the
        // waiting, because somebody may have removed me meanwhile.
        let rooms = self.client.rooms().into_iter();
        for room in rooms.filter(|room| room.state() != RoomState::Joined) {
            if let Err(error) = self.rescue(&room).await {
                log::warn!("what was not sent in a chat I am not in: {error:#}");
                return false;
            }
        }
        if !self.none_unsent().await {
            return false;
        }
        // The keys to what was sent now belong in the backup too.
        let backup = self.desk.view.lock().unwrap().safety.backup;
        // Another device may have put another backup in its place since, and with nothing to upload
        // the SDK does not hear of that.
        backup != Backup::On
            || backed_up(&self.client).await && matches!(self.backup_there().await, Ok(There::Mine))
    }

    /// Waits a while for it, unless the server is away. For one chat or all that I am in.
    pub async fn all_sent(&self, chat: Option<&RoomId>) -> bool {
        let name = chat.map(|chat| ChatId::from(chat.as_str()));
        for _ in 0..50 {
            let coming = {
                let coming = self.coming.lock().unwrap();
                name.as_ref().map_or(!coming.is_empty(), |name| coming.contains_key(name))
            };
            let chats = match chat {
                Some(chat) => vec![chat.to_owned()],
                None => {
                    let chats = self.client.joined_rooms();
                    chats.iter().map(|room| room.room_id().to_owned()).collect()
                }
            };
            let waiting = in_line(self.client.state_store(), &chats).await;
            let waiting = waiting.unwrap_or_else(|error| {
                log::warn!("what is still to be sent: {error}");
                true
            });
            if !coming && !waiting {
                return true;
            }
            if self.desk.view.lock().unwrap().line == Line::Offline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    /// Stops everything, so that nobody writes to the disk any more. What was just written gets in
    /// line first: from there it is sent when the app is started again.
    pub async fn close(&self) {
        let mut sending = std::mem::take(&mut *self.sending.lock().unwrap());
        let all = async { while sending.join_next().await.is_some() {} };
        // The app gives all of its closing twelve seconds, and the store needs some of them too.
        if tokio::time::timeout(Duration::from_secs(6), all).await.is_err() {
            log::warn!("something was not put in line to be sent any more");
            // Or it would go on while the store is closed.
            sending.shutdown().await;
        }
        self.stop().await;
        self.forget_left().await;
        rest(&self.client).await;
    }

    /// The same for an account that is gone.
    pub async fn shut(&self) {
        self.stop().await;
        rest(&self.client).await;
    }

    async fn stop(&self) {
        self.desk.client.send_replace(None);
        self.desk.wakes.send_replace(false);
        self.client.send_queue().set_enabled(false).await;
        // No chat that is still being opened comes after this.
        self.went.next();
        *self.open.lock().await = None;
        *self.before.lock().unwrap() = None;
        for work in [&self.running, &self.sending] {
            let mut work = std::mem::take(&mut *work.lock().unwrap());
            work.shutdown().await;
        }
        self.sync.stop().await;
    }

    /// Does what a person wants. Things that take long go on by themselves,
    /// so that the next ask does not have to wait; those that must happen in
    /// order, such as messages, are only queued here.
    pub async fn ask(house: &Arc<Self>, ask: Ask) {
        let home = house.clone();
        if let Ask::Resend(number) = ask {
            if let Some(what) = house.take_unsent(number) {
                house.send(home.here_in(&what.chat).await, what, number);
            }
            return;
        }
        // Now, because whoever signs out next is asked whether it was.
        if let Ask::KeyWrittenDown = ask {
            house.key_seen().await;
            return house.desk.change(|view| view.safety.new_key = None);
        }
        if let Ask::KeepBackup = ask {
            return house.desk.change(|view| view.safety.other_backup = None);
        }
        if let Ask::Drop(number) = ask {
            // While it is on the disk it is there again the next time, so it stays to be seen.
            if house.desk.check(house.let_go(number).await).is_some() {
                house.take_unsent(number);
            }
            return;
        }
        // Now, so that nothing that is written after this gets in line. Not when it is pressed twice.
        if let Ask::Decline(id) | Ask::Leave(id) = &ask
            && !house.leaving.lock().unwrap().insert(id.clone())
        {
            return;
        }
        // One after the other, so that the last one stays.
        if let Ask::Draft { chat, text } = ask {
            if let Err(error) = house.keep_draft(&chat, text).await {
                log::warn!("keeping what is being written: {error:#}");
            }
            return;
        }
        // Now, because another one may be open before the work is done.
        let (ask, here, chat) = match ask {
            Ask::In(chat, ask) => (*ask, home.here_in(&chat).await, Some(chat)),
            ask => {
                let here = home.here().await;
                let chat = here.as_ref().ok().map(|here| here.room().room_id().as_str().into());
                (ask, here, chat)
            }
        };
        let ask = match written(ask, chat) {
            Ok(what) => {
                let number = house.note(&what, None).await;
                return house.send(here, what, number);
            }
            Err(ask) => ask,
        };
        let turn = match &ask {
            Ask::Open(_)
            | Ask::Close
            | Ask::Reach { .. }
            | Ask::Accept(_)
            | Ask::StartPrivate(_)
            | Ask::StartGroup { .. } => home.went.next(),
            Ask::FindPeople(_) => home.people.next(),
            Ask::FindMessages(_) => home.messages.next(),
            _ => 0,
        };
        match ask {
            // Now, so that whoever signs out next waits for it. Not when it is pressed twice.
            Ask::MakeRecoveryKey | Ask::ReplaceBackup(_) => {
                let Ok(alone) = home.making_key.clone().try_lock_owned() else { return };
                let replace = match ask {
                    Ask::ReplaceBackup(name) => Some(name),
                    _ => None,
                };
                home.clone().run(async move {
                    let made = home.make_recovery_key(replace.as_deref()).await;
                    let failed = made.is_err();
                    home.desk.check(made);
                    if failed {
                        // The server may have it all the same.
                        home.find_new_key().await;
                    }
                    drop(alone);
                });
            }
            Ask::Open(id) => {
                let opened = home.open_chat(&id, turn).await;
                if opened.is_err() {
                    home.not_opened(&id, turn);
                }
                home.desk.check(opened);
            }
            Ask::Close => home.close_chat().await,
            ask => home.clone().run(async move {
                let did = home.do_it(ask, here, turn).await;
                home.desk.check(did);
            }),
        }
    }

    /// Puts it in line to be sent, after what was written in the same chat before it. What cannot
    /// be goes back to whoever wrote it. `number` is the one that it has on the disk.
    fn send(self: &Arc<Self>, here: Result<Here>, what: Unsent, number: u64) {
        let here = match self.leaving.lock().unwrap().contains(&what.chat) {
            true => Err(anyhow::anyhow!("{}", words::leaving_it())),
            false => here,
        };
        let coming = Coming::new(self, &what.chat);
        let (done, last) = oneshot::channel();
        let previous = self.last.lock().unwrap().insert(what.chat.clone(), last);
        let home = self.clone();
        let mut sending = self.sending.lock().unwrap();
        while sending.try_join_next().is_some() {}
        sending.spawn(async move {
            if let Some(previous) = previous {
                // An error only means that it is over.
                let _ = previous.await;
            }
            let mut what = what;
            let sent = match here {
                Ok(here) => here.send(&mut what, number).await,
                Err(error) => Err(error),
            };
            match sent {
                Ok(()) => drop(home.desk.check(home.let_go(number).await)),
                Err(_) => home.give_back(what, number).await,
            }
            home.desk.check(sent);
            drop(coming);
            drop(done);
        });
    }

    /// Whoever waits for this chat need not wait any more, unless they went elsewhere.
    pub fn not_opened(&self, id: &ChatId, turn: u64) {
        if self.went.is(turn) {
            self.desk.change(|view| view.not_opened = Some((id.clone(), turn)));
        }
    }

    /// `here` is the chat that was open when this was asked for, and `turn` tells whether something
    /// else has been asked for since.
    async fn do_it(self: &Arc<Self>, ask: Ask, here: Result<Here>, turn: u64) -> Result<()> {
        match ask {
            Ask::Older => here?.older().await,
            Ask::Seen(line) => here?.seen(&line).await,
            Ask::ReadQuietly(quiet) => self.read_quietly(quiet).await,
            Ask::Typing(typing) => here?.typing(typing).await,
            Ask::React { line, key } => here?.react(&line, &key).await,
            Ask::Delete(line) => here?.delete(&line).await,
            Ask::Again(line) => here?.again(&line).await,
            Ask::GiveUp(line) => here?.give_up(&line).await,
            Ask::Fetch(media) => {
                self.fetch(media, false).await;
                Ok(())
            }
            Ask::FetchAgain(media) => {
                self.fetch(media, true).await;
                Ok(())
            }
            Ask::Save { media, to } => self.save(&media, to).await,
            Ask::FindPeople(words) => self.find_people(words, turn).await,
            Ask::FindMessages(words) => self.find_messages(words, turn).await,
            Ask::Reach { chat, message } => self.reach(&chat, &message, turn).await,
            Ask::StartPrivate(who) => self.start_private(&who, turn).await,
            Ask::StartGroup { name, who } => self.start_group(name, who, turn).await,
            Ask::Accept(id) => self.accept(&id, turn).await,
            Ask::Decline(id) | Ask::Leave(id) => self.leave(&id).await,
            Ask::Mute(id, mute) => self.mute(&id, mute).await,
            Ask::Invite(who) => here?.invite(&who).await,
            Ask::Remove(who) => here?.remove(&who).await,
            Ask::Rename(name) => here?.rename(name).await,
            Ask::Describe(about) => here?.describe(&about).await,
            Ask::Picture(path) => here?.picture(path).await,
            Ask::Admin(who, on) => here?.admin(&who, on).await,
            Ask::Pin(id, on) => self.pin(&id, on).await,
            Ask::Archive(id, on) => self.archive(&id, on).await,
            Ask::Forward { line, to } => here?.forward(&line, &to).await,
            Ask::Star { chat, message, on } => self.star(&chat, &message, on).await,
            Ask::Starred => {
                self.show_starred().await;
                Ok(())
            }
            Ask::PinMessage { message, on } => here?.pin_message(&message, on).await,
            Ask::Shared { more } => here?.shared(more).await,
            Ask::CallsSeen => self.calls_seen().await,
            Ask::Block(who, on) => self.block(&who, on).await,
            Ask::Report { who, message, why } => here?.report(&who, message.as_deref(), &why).await,
            Ask::CallMe(name) => self.call_me(name).await,
            Ask::MyPicture(path) => self.my_picture(path).await,
            Ask::UseRecoveryKey(key) => self.use_recovery_key(&key).await,
            Ask::CheckMyDevice => self.check_my_device().await,
            Ask::CheckPerson(who) => self.check_person(&who).await,
            Ask::AcceptChange(who) => self.accept_change(&who).await,
            Ask::CheckAccept(id) => self.check_accept(&id).await,
            Ask::CheckSame(id) => self.check_same(&id).await,
            Ask::CheckCancel(id) => self.check_cancel(&id).await,
            Ask::MyDevices => self.my_devices().await,
            Ask::RemoveDevice { device, password } => self.remove_device(&device, &password).await,
            Ask::StartOver { password } => self.start_over(&password).await,
            Ask::ChangePassword { old, new } => self.change_password(&old, &new).await,
            // Done before it gets here.
            Ask::Open(_)
            | Ask::Close
            | Ask::In(..)
            | Ask::Draft { .. }
            | Ask::Resend(_)
            | Ask::Drop(_)
            | Ask::MakeRecoveryKey
            | Ask::ReplaceBackup(_)
            | Ask::KeepBackup
            | Ask::KeyWrittenDown
            | Ask::Say { .. }
            | Ask::SendFiles { .. }
            | Ask::Edit { .. }
            | Ask::Dismiss
            | Ask::SignIn { .. }
            | Ask::SignUp(_)
            | Ask::DeleteAccount { .. }
            | Ask::SignOut { .. } => Ok(()),
        }
    }
}

/// What was written in `chat`, if that is what the ask is about.
fn written(ask: Ask, chat: Option<ChatId>) -> Result<Unsent, Ask> {
    let Some(chat) = chat else { return Err(ask) };
    let plain =
        |text, reply| Unsent { chat, text, reply, edit: None, files: vec![], pictures: vec![] };
    Ok(match ask {
        Ask::Say { text, reply } => plain(Some(text), reply),
        Ask::SendFiles { pictures, paths, caption, reply } => {
            let pasted = |bytes| Pasted { name: PICTURE.into(), bytes };
            let pictures = pictures.into_iter().map(pasted).collect();
            Unsent { files: paths, pictures, ..plain(caption, reply) }
        }
        Ask::Edit { line, text } => Unsent { edit: Some(line), ..plain(Some(text), None) },
        ask => return Err(ask),
    })
}

/// Who is in a call, and which calls ring, is written down nowhere here, and the server says it again
/// only to somebody who begins anew. It would then not say what I was removed from while the app was
/// closed, so first the connection goes on where it was.
async fn hear_of_calls(house: Arc<House>) {
    let mut state = house.sync.room_list_service().state();
    let mut now = state.get();
    while now != room_list_service::State::Running {
        match state.next().await {
            Some(next) => now = next,
            None => return,
        }
    }
    let _alone = house.connecting.lock().await;
    house.sync.expire_sessions().await;
    // That was forgotten with the rest.
    let near = house.near.lock().unwrap().clone();
    if let Some(near) = near {
        house.sync.room_list_service().set_room_subscriptions(&[&near]).await;
    }
    house.sync.start().await;
}

async fn watch_line(house: Arc<House>) {
    let mut state = house.sync.state();
    let mut now = state.get();
    loop {
        // It is mostly stopped to begin again at once, and that is nothing to tell.
        if matches!(now, State::Terminated)
            && let Ok(next) = tokio::time::timeout(Duration::from_secs(1), state.next()).await
        {
            match next {
                Some(next) => now = next,
                None => return,
            }
            continue;
        }
        let line = match &now {
            State::Idle => Line::Connecting,
            State::Running => Line::Online,
            State::Offline => Line::Offline,
            State::Terminated => Line::Offline,
            State::Error(error) => {
                log::warn!("the connection broke: {error}");
                Line::Offline
            }
        };
        house.desk.change(|view| view.line = line);
        match now {
            State::Running => {
                // What could not be sent while the server was away goes now.
                house.client.send_queue().set_enabled(true).await;
                if house.largest.get().is_none() {
                    house.run(ask_largest(house.clone()));
                }
            }
            State::Terminated | State::Error(_) => {
                tokio::time::sleep(Duration::from_secs(3)).await;
                house.sync.start().await;
            }
            _ => {}
        }
        match state.next().await {
            Some(next) => now = next,
            None => return,
        }
    }
}

/// Before anybody sends a file, so that nobody who does has to wait for the answer.
async fn ask_largest(house: Arc<House>) {
    match house.client.load_or_fetch_max_upload_size().await {
        Ok(bytes) => drop(house.largest.set(bytes.into())),
        Err(error) => log::warn!("how big a file may be: {error}"),
    }
}

impl House {
    /// The message of a file that has been uploaded gets in line, and then the note that it waits for
    /// that is removed. If the app ends between the two, the SDK trips over that note for ever: the
    /// file is there twice, and nobody can leave the chat or sign out. Before anything is sent.
    async fn tidy_line(&self) {
        let store = self.client.state_store();
        for room in self.client.joined_rooms() {
            let tidy = async {
                let chat = room.room_id();
                let line = store.load_send_queue_requests(chat).await?;
                for request in store.load_dependent_queued_requests(chat).await? {
                    let name = &request.own_transaction_id;
                    if line.iter().any(|other| *other.transaction_id == **name) {
                        store.remove_dependent_queued_request(chat, name).await?;
                    }
                }
                // And before that, a file gets in line before its message does. It would be uploaded
                // for nothing, or hold up what comes after it. Its message is still written down.
                let waits = store.load_dependent_queued_requests(chat).await?;
                for request in line {
                    let QueuedRequestKind::MediaUpload { related_to, .. } = &request.kind else {
                        continue;
                    };
                    let told = waits.iter().any(|other| *other.own_transaction_id == **related_to);
                    // One that was uploaded may still be in line too, but its picture is not where
                    // it would look for it. What waits for it knows: its message, or the next
                    // picture of an album.
                    let there = waits.iter().any(|other| {
                        other.parent_transaction_id == request.transaction_id
                            && other.parent_key.is_some()
                    });
                    if !told || there {
                        store.remove_send_queue_request(chat, &request.transaction_id).await?;
                    }
                }
                Ok::<_, StoreError>(())
            };
            if let Err(error) = tidy.await {
                log::warn!("tidying what is to be sent: {error}");
            }
        }
    }
}

/// Files that were uploaded just before the app ended, and whose message is not in line. The SDK only
/// goes on by itself in chats where something is.
async fn send_the_rest(house: Arc<House>) {
    let store = house.client.state_store();
    for room in house.client.joined_rooms() {
        match store.load_dependent_queued_requests(room.room_id()).await {
            // That is enough to begin.
            Ok(waiting) if !waiting.is_empty() => drop(room.send_queue()),
            Ok(_) => {}
            Err(error) => log::warn!("what is still to be sent: {error}"),
        }
    }
}

/// Whether something in these chats is still to be sent. The SDK's own list of that leaves a file out
/// for a moment: when it has been uploaded and its message is not in line yet. Until then the message
/// is kept with what waits for something else, and leaves there only once it is in line. So whatever
/// goes from the first to the second is seen in one of them, as long as they are read in that order.
async fn in_line(store: &DynStateStore, chats: &[OwnedRoomId]) -> Result<bool, StoreError> {
    for chat in chats {
        if !store.load_dependent_queued_requests(chat).await?.is_empty() {
            return Ok(true);
        }
    }
    let waiting = store.load_rooms_with_unsent_requests().await?;
    Ok(waiting.iter().any(|chat| chats.contains(chat)))
}

/// The SDK stops sending in a chat after a failure that may pass, and leaves it
/// to us to try again. Also while the line looks fine: just after the server
/// has come back it may still refuse something.
async fn watch_sending(house: Arc<House>) {
    let mut errors = house.client.send_queue().subscribe_errors();
    loop {
        match errors.recv().await {
            Ok(error) if !error.is_recoverable => continue,
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
        if matches!(house.sync.state().get(), State::Running) {
            house.client.send_queue().set_enabled(true).await;
        }
    }
}

async fn watch_session(house: Arc<House>) {
    let mut changes = house.client.subscribe_to_session_changes();
    loop {
        match changes.recv().await {
            // It only wants the password again, and that is no reason to remove anything. Spjallapp's
            // own server never does this.
            Ok(SessionChange::UnknownToken(why)) if why.soft_logout => {
                house.desk.trouble(words::sign_in_again());
            }
            Ok(SessionChange::UnknownToken(_)) => return house.thrown_out.notify_one(),
            // Several requests are refused at once, and the channel holds one.
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::MemoryStore;
    use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, TransactionId};
    use matrix_sdk::store::{ChildTransactionId, DependentQueuedRequestKind, IntoStateStore};

    #[tokio::test]
    async fn a_password_is_never_sent_in_the_clear() {
        assert!(find("http://example.org").await.is_err());
        assert!(find("http://localhost.example.org").await.is_err());
        assert!(find("http://127.0.0.1.example.org").await.is_err());
        let found = async |typed| find(typed).await.unwrap().to_string();
        assert_eq!(found("localhost:8008").await, "http://localhost:8008/");
        assert_eq!(found(" 127.0.0.1:8008/ ").await, "http://127.0.0.1:8008/");
        assert_eq!(found("[::1]:8008").await, "http://[::1]:8008/");
        assert_eq!(found("https://example.org").await, "https://example.org/");
    }

    #[tokio::test]
    async fn a_file_that_has_been_uploaded_is_still_to_be_sent() {
        let store = MemoryStore::new().into_state_store();
        let chat = RoomId::parse("!chat:example.org").unwrap();
        let chats = [chat.clone()];
        assert!(!in_line(&*store, &chats).await.unwrap());
        // As it is between the two: only what waited for the upload is there.
        let message = DependentQueuedRequestKind::RedactEventWithReason { reason: None };
        let now = MilliSecondsSinceUnixEpoch::now();
        store
            .save_dependent_queued_request(
                &chat,
                &TransactionId::new(),
                ChildTransactionId::new(),
                now,
                message,
            )
            .await
            .unwrap();
        assert!(store.load_rooms_with_unsent_requests().await.unwrap().is_empty());
        assert!(in_line(&*store, &chats).await.unwrap());
        // What is left in a chat that nobody can write in any more keeps nobody.
        assert!(!in_line(&*store, &[]).await.unwrap());
    }
}
