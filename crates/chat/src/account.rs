//! Signing in and out, and everything that runs while signed in.

use crate::keep::{Session, StoreKey};
use crate::open::Open;
use crate::safety::Safe;
use crate::{Desk, files::Files, list, safety};
use anyhow::{Context, Result, bail};
use matrix_sdk::authentication::matrix::MatrixSession;
use matrix_sdk::config::RequestConfig;
use matrix_sdk::encryption::{BackupDownloadStrategy, EncryptionSettings};
use matrix_sdk::ruma::api::client::account::register;
use matrix_sdk::ruma::api::client::uiaa::{self, AuthData, AuthType, UiaaInfo};
use matrix_sdk::ruma::events::room::message::MessageType;
use matrix_sdk::{Client, SessionChange, SessionMeta, SessionTokens, SqliteStoreConfig};
use matrix_sdk_base::crypto::{CollectStrategy, DecryptionSettings, TrustRequirement};
use matrix_sdk_ui::sync_service::{State, SyncService};
use spjalla_model::{Ask, Line, NewAccount, Person, Stage};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use url::Url;

/// A signed-in account and what runs for it. Dropping it stops everything.
pub struct House {
    pub desk: Arc<Desk>,
    pub client: Client,
    pub sync: Arc<SyncService>,
    pub files: Files,
    pub safe: Safe,
    pub open: Mutex<Option<Open>>,
    pub thrown_out: tokio::sync::Notify,
    running: std::sync::Mutex<JoinSet<()>>,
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
            signed_out(desk, Some(desk.words.error(&error)));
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
                tokens: SessionTokens {
                    access_token: session.token.clone(),
                    refresh_token: None,
                },
            })
            .await?;
        House::open_up(desk, client).await
    };
    match made.await {
        Ok(house) => Some(house),
        Err(error) => {
            log::error!("{error:#}");
            signed_out(desk, Some(desk.words.error(&error)));
            None
        }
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
    let asks_for = |what: AuthType| {
        wants
            .flows
            .iter()
            .any(|flow| flow.stages == std::slice::from_ref(&what))
    };
    if asks_for(AuthType::RegistrationToken) {
        let mut token = uiaa::RegistrationToken::new(new.invite.trim().to_owned());
        token.session = session;
        Ok(AuthData::RegistrationToken(token))
    } else if asks_for(AuthType::Dummy) {
        let mut dummy = uiaa::Dummy::new();
        dummy.session = session;
        Ok(AuthData::Dummy(dummy))
    } else {
        bail!("this server wants something for a new account that Spjalla does not know")
    }
}

/// Makes an empty store, gets into the account with `how`, and remembers it.
async fn enter(
    desk: &Arc<Desk>,
    server: &str,
    how: impl AsyncFnOnce(&Client) -> Result<()>,
) -> Option<Arc<House>> {
    desk.change(|view| {
        view.stage = Stage::SignedOut {
            busy: true,
            why: None,
        }
    });
    let store = match StoreKey::new() {
        Ok(store) => store,
        Err(error) => {
            signed_out(desk, Some(desk.words.error(&error)));
            return None;
        }
    };
    let made = async {
        let client = client(desk, find(server).await?, &store).await?;
        how(&client).await?;
        // Until this device is signed on the server, others do not send it
        // their keys, and it never gets the first messages.
        client
            .encryption()
            .wait_for_e2ee_initialization_tasks()
            .await;
        let session = client.matrix_auth().session().context("no session")?;
        let house = House::open_up(desk, client.clone()).await?;
        Session {
            server: client.homeserver().to_string(),
            person: session.meta.user_id.to_string(),
            device: session.meta.device_id.to_string(),
            token: session.tokens.access_token,
            store: store.clone(),
        }
        .write(&*desk.options.secrets)?;
        Ok(house)
    };
    match made.await {
        Ok(house) => Some(house),
        Err(error) => {
            log::warn!("signing in: {error:#}");
            // Nothing in it can be opened any more: its key is only here.
            let _ = tokio::fs::remove_dir_all(folder(desk, &store)).await;
            signed_out(desk, Some(desk.words.error(&error)));
            None
        }
    }
}

/// After signing out: this device keeps nothing.
pub async fn forget(desk: &Arc<Desk>, why: Option<Arc<str>>) {
    desk.client.send_replace(None);
    let store = Session::read(&*desk.options.secrets).ok().flatten();
    desk.check(desk.options.secrets.remove());
    if let Some(session) = store {
        let _ = tokio::fs::remove_dir_all(folder(desk, &session.store)).await;
    }
    signed_out(desk, why);
}

fn signed_out(desk: &Desk, why: Option<Arc<str>>) {
    desk.change(|view| {
        *view = spjalla_model::View {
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

async fn client(desk: &Desk, server: Url, store: &StoreKey) -> Result<Client> {
    let folder = folder(desk, store);
    tokio::fs::create_dir_all(&folder).await?;
    Ok(Client::builder()
        .homeserver_url(server)
        .sqlite_store_with_config_and_cache_path(
            SqliteStoreConfig::new(&folder).key(Some(&store.key()?)),
            None::<PathBuf>,
        )
        .request_config(RequestConfig::new().timeout(Duration::from_secs(30)))
        .with_encryption_settings(EncryptionSettings {
            auto_enable_cross_signing: true,
            backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
            auto_enable_backups: true,
        })
        // Keys go only to devices that their owner has signed, and only
        // messages from such devices are believed. A server that adds a
        // device to somebody's account gets nothing.
        .with_room_key_recipient_strategy(CollectStrategy::IdentityBasedStrategy)
        .with_decryption_settings(DecryptionSettings {
            sender_device_trust_requirement: TrustRequirement::CrossSigned,
        })
        .build()
        .await?)
}

impl House {
    async fn open_up(desk: &Arc<Desk>, client: Client) -> Result<Arc<Self>> {
        let sync = Arc::new(
            SyncService::builder(client.clone())
                .with_offline_mode()
                .build()
                .await?,
        );
        let house = Arc::new(Self {
            desk: desk.clone(),
            files: Files::default(),
            safe: Safe::default(),
            open: Mutex::default(),
            thrown_out: tokio::sync::Notify::new(),
            running: std::sync::Mutex::default(),
            sync,
            client,
        });
        house.show_me().await?;
        house.run(watch_line(house.clone()));
        house.run(watch_session(house.clone()));
        house.run(list::watch(house.clone()));
        safety::watch(&house);
        house.sync.start().await;
        desk.client.send_replace(Some(house.client.clone()));
        Ok(house)
    }

    /// Runs `work` for as long as the house stands. The tasks hold the house
    /// themselves, so it is [`House::close`] that ends them.
    pub fn run(&self, work: impl Future<Output = ()> + Send + 'static) {
        let mut running = self.running.lock().unwrap();
        while running.try_join_next().is_some() {}
        running.spawn(work);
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
        self.desk
            .change(|view| view.stage = Stage::Ready { me, server });
        Ok(())
    }

    pub async fn thrown_out(self: &Arc<Self>) {
        self.thrown_out.notified().await;
        self.close().await;
    }

    pub async fn sign_out(self: &Arc<Self>) {
        self.close().await;
        // If the server is away the device stays in its list, but this device
        // forgets all the same.
        if let Err(error) = self.client.logout().await {
            log::warn!("signing out at the server: {error}");
        }
    }

    async fn close(&self) {
        *self.open.lock().await = None;
        let mut running = std::mem::take(&mut *self.running.lock().unwrap());
        running.shutdown().await;
        self.sync.stop().await;
    }

    /// Does what a person wants. Things that take long go on by themselves,
    /// so that the next ask does not have to wait; those that must happen in
    /// order, such as messages, are only queued here.
    pub async fn ask(house: &Arc<Self>, ask: Ask) {
        let home = house.clone();
        match ask {
            Ask::Open(id) => {
                let opened = home.open_chat(&id).await;
                home.desk.check(opened);
            }
            Ask::Close => home.close_chat().await,
            Ask::Say { text, reply } => {
                let said = home.say(&text, reply).await;
                home.desk.check(said);
            }
            ask => home.clone().run(async move {
                let did = home.do_it(ask).await;
                home.desk.check(did);
            }),
        }
    }

    async fn do_it(self: &Arc<Self>, ask: Ask) -> Result<()> {
        match ask {
            Ask::Older => self.older().await,
            Ask::Seen => self.seen().await,
            Ask::Typing(typing) => self.typing(typing).await,
            Ask::SendFiles {
                paths,
                caption,
                reply,
            } => self.send_files(paths, caption, reply).await,
            Ask::SendPicture {
                png,
                name,
                caption,
                reply,
            } => self.send_bytes(png, name, caption, reply).await,
            Ask::Edit { line, text } => self.edit(&line, &text).await,
            Ask::React { line, key } => self.react(&line, &key).await,
            Ask::Delete(line) => self.delete(&line).await,
            Ask::Again(line) => self.again(&line).await,
            Ask::Fetch(media) => {
                self.fetch(media).await;
                Ok(())
            }
            Ask::Save { media, to } => self.save(&media, to).await,
            Ask::FindPeople(words) => self.find_people(words).await,
            Ask::StartPrivate(who) => self.start_private(&who).await,
            Ask::StartGroup { name, who } => self.start_group(name, who).await,
            Ask::Accept(id) => self.accept(&id).await,
            Ask::Decline(id) | Ask::Leave(id) => self.leave(&id).await,
            Ask::Mute(id, mute) => self.mute(&id, mute).await,
            Ask::Invite(who) => self.invite(&who).await,
            Ask::Remove(who) => self.remove(&who).await,
            Ask::Rename(name) => self.rename(name).await,
            Ask::CallMe(name) => self.call_me(name).await,
            Ask::MyPicture(path) => self.my_picture(path).await,
            Ask::MakeRecoveryKey => self.make_recovery_key().await,
            Ask::KeyWrittenDown => {
                self.desk.change(|view| view.safety.new_key = None);
                Ok(())
            }
            Ask::UseRecoveryKey(key) => self.use_recovery_key(&key).await,
            Ask::CheckMyDevice => self.check_my_device().await,
            Ask::CheckPerson(who) => self.check_person(&who).await,
            Ask::AcceptChange(who) => self.accept_change(&who).await,
            Ask::CheckAccept => self.check_accept().await,
            Ask::CheckSame => self.check_same().await,
            Ask::CheckCancel => self.check_cancel().await,
            // Done before it gets here.
            Ask::Open(_)
            | Ask::Close
            | Ask::Say { .. }
            | Ask::Dismiss
            | Ask::SignIn { .. }
            | Ask::SignUp(_)
            | Ask::SignOut => Ok(()),
        }
    }
}

async fn watch_line(house: Arc<House>) {
    let mut state = house.sync.state();
    let mut now = state.get();
    loop {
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
            // What could not be sent while the server was away goes now.
            State::Running => house.client.send_queue().set_enabled(true).await,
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

async fn watch_session(house: Arc<House>) {
    let mut changes = house.client.subscribe_to_session_changes();
    while let Ok(change) = changes.recv().await {
        if let SessionChange::UnknownToken(_) = change {
            house.thrown_out.notify_one();
            return;
        }
    }
}

/// Whether a message is part of comparing pictures, not something said.
pub fn is_checking(message: &MessageType) -> bool {
    matches!(message, MessageType::VerificationRequest(_))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
