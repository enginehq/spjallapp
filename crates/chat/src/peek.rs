//! What a message says, for the notice about it while the app is closed. Apple starts a small part of
//! the app for that, beside the app itself, which may be running as well.
//!
//! Two that open messages with the same keys would spoil them for each other: every key is used
//! once, and what it leads to is written down. So the app keeps a spare copy of its keys, and the
//! small part takes a copy of that, opens the one message and throws its copy away. Nothing that goes
//! wrong there changes anything for the app, and nothing that is learnt there is kept. The server
//! only forgets the keys it has for us once the app itself says that it has them.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use matrix_sdk::SqliteStoreConfig;
use matrix_sdk::deserialized_responses::{VerificationLevel, VerificationState};
use matrix_sdk::reqwest;
use matrix_sdk::ruma::events::room::message::Relation;
use matrix_sdk::ruma::events::{
    AnyMessageLikeEvent, AnyTimelineEvent, AnyToDeviceEvent, MessageLikeEvent,
};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{OwnedDeviceId, OwnedEventId, OwnedRoomId, OwnedUserId, TransactionId};
use matrix_sdk_base::crypto::{EncryptionSyncChanges, MegolmError, OlmMachineBuilder};
use matrix_sdk_sqlite::SqliteCryptoStore;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use spjallapp_push::{News, RING};
use url::Url;

use crate::account::{House, trusts};
use crate::keep::{Secrets, Session};
use crate::received::{self, Received};
use crate::{lines, words};

/// What the SDK calls it.
const KEYS: &str = "matrix-sdk-crypto.sqlite3";
/// How soon after another the keys are looked at.
const LOOKS: Duration = Duration::from_secs(1);
const PATIENCE: Duration = Duration::from_secs(8);
/// A phone gives half a minute for all of it.
const LONGEST: Duration = Duration::from_secs(20);
/// How long it may take to say that the message has arrived.
const TELLS: Duration = Duration::from_secs(3);
/// If the app runs too it may have taken the key from the server a moment ago. Then it is in the
/// spare copy soon.
const COMES: [u64; 3] = [0, 1500, 2500];

/// Copies the keys whenever they have changed, for as long as the house stands.
pub async fn spare(house: Arc<House>) {
    let Some(all) = house.desk.options.spare.clone() else { return };
    let name = house.key.folder.clone();
    let mut copy = Copy {
        from: house.folder.join(KEYS),
        part: house.folder.join("spare"),
        to: all.join(&name),
        seen: None,
        keys: None,
    };
    let tidied = tokio::task::spawn_blocking(move || others_gone(&all, &name)).await;
    if let Ok(Err(error)) = tidied {
        log::warn!("the keys of an account that is gone: {error:#}");
    }
    loop {
        let began = Instant::now();
        let done = tokio::task::spawn_blocking(move || {
            let done = copy.again();
            (copy, done)
        });
        let Ok((back, done)) = done.await else { return };
        copy = back;
        if let Err(error) = done {
            log::warn!("notices will not say what a message says: {error:#}");
            copy.keys = None;
        }
        // Many keys are many megabytes, and they come in bursts.
        tokio::time::sleep(LOOKS.max(began.elapsed() * 20)).await;
    }
}

/// When an account is gone from this device.
pub fn forget(spare: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(spare) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn others_gone(all: &Path, name: &str) -> std::io::Result<()> {
    let Ok(there) = std::fs::read_dir(all) else { return Ok(()) };
    for one in there {
        let one = one?;
        if one.file_name() != name {
            std::fs::remove_dir_all(one.path())?;
        }
    }
    Ok(())
}

struct Copy {
    from: PathBuf,
    /// Written here first. iOS ends an app that goes to sleep while it writes to a database in a
    /// folder that it shares, and nobody is to find half of one.
    part: PathBuf,
    to: PathBuf,
    seen: Option<i64>,
    keys: Option<Connection>,
}

impl Copy {
    fn again(&mut self) -> Result<()> {
        let keys = match self.keys.take() {
            Some(keys) => keys,
            None => {
                self.seen = None;
                Connection::open_with_flags(&self.from, OpenFlags::SQLITE_OPEN_READ_ONLY)?
            }
        };
        // It is another one whenever somebody else has written.
        let now = keys.query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0))?;
        if self.seen != Some(now) {
            match std::fs::remove_file(&self.part) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => bail!(error),
                _ => {}
            }
            // What is in it is sealed with the key in the keychain, there as here.
            keys.execute("VACUUM INTO ?1", [self.part.to_str().context("an odd folder")?])?;
            std::fs::create_dir_all(&self.to)?;
            std::fs::rename(&self.part, self.to.join(KEYS))?;
            self.seen = Some(now);
        }
        self.keys = Some(keys);
        Ok(())
    }
}

/// What a notice says.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub title: String,
    pub text: String,
}

/// Who it is from and, if it can be read, what it says. `spare` is as in [`crate::Options`], and
/// `desk` an empty place to work in. Without `words` it does not look what a message says.
pub async fn peek(
    news: &News,
    words: bool,
    secrets: &dyn Secrets,
    spare: &Path,
    desk: &Path,
) -> Said {
    let name = news.name.clone().or_else(|| {
        let id = OwnedUserId::try_from(news.sender.as_deref()?).ok()?;
        Some(id.localpart().to_owned())
    });
    let title = news.chat.clone().or_else(|| name.clone()).unwrap_or_else(|| "Spjallapp".into());
    let text = match &*news.kind {
        RING => words::started(name.as_deref()),
        "m.room.member" => words::invited(name.as_deref()),
        "m.room.encrypted" => {
            let text =
                async { if words { read(news, secrets, spare, desk).await } else { Ok(None) } };
            let text = tokio::time::timeout(LONGEST, text).await;
            let text = match text.context("it took too long").flatten() {
                Ok(text) => text,
                Err(error) => {
                    log::warn!("what a message says: {error:#}");
                    None
                }
            };
            // A chat of two has no name of its own, and then theirs is above it.
            let group = name.filter(|_| news.chat.is_some());
            match (text, group) {
                (Some(text), Some(name)) => format!("{name}: {text}"),
                (Some(text), None) => text.to_string(),
                (None, Some(name)) => words::new_from(&name),
                (None, None) => words::new_message(),
            }
        }
        // Anybody at the server could have written it.
        _ => words::new_message(),
    };
    Said { title, text }
}

/// Nothing when it is of a kind that is not shown in a few words.
async fn read(
    news: &News,
    secrets: &dyn Secrets,
    spare: &Path,
    desk: &Path,
) -> Result<Option<Arc<str>>> {
    let session = Session::read(secrets)?.context("nobody is signed in")?;
    if session.leaving {
        bail!("somebody is signing out");
    }
    let server = Server::new(&session)?;
    let room = OwnedRoomId::try_from(&*news.room)?;
    let event = match &news.content {
        Some(content) => json!({
            "type": news.kind,
            "event_id": news.event,
            "sender": news.sender,
            // It is not said, and nothing here depends on it.
            "origin_server_ts": 0,
            "content": content,
        }),
        // It was too long for Apple.
        None => server.event(&news.room, news.event.as_deref().context("it has no name")?).await?,
    };
    let event = Raw::new(&event)?.cast_unchecked();
    let spare = spare.join(&session.store.folder).join(KEYS);
    let mut seen = None;
    for (turn, wait) in COMES.into_iter().enumerate() {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        let now = std::fs::metadata(&spare).and_then(|spare| spare.modified());
        let now = now.context("there is no copy of the keys")?;
        if seen.replace(now) == Some(now) {
            continue;
        }
        let desk = desk.join(turn.to_string());
        std::fs::create_dir_all(&desk)?;
        // On an iPhone's disk this takes no time and no room.
        std::fs::copy(&spare, desk.join(KEYS))?;
        let keys =
            SqliteStoreConfig::with_low_memory_config(&desk).key(Some(&session.store.key()?));
        let keys = SqliteCryptoStore::open_with_config(&keys).await?;
        let person = OwnedUserId::try_from(&*session.person)?;
        let device = OwnedDeviceId::from(&*session.device);
        let machine = OlmMachineBuilder::new(&person, &device).with_crypto_store(keys);
        let machine = machine.build().await?;
        let mut opened = machine.decrypt_room_event(&event, &room, &trusts()).await;
        if let Err(MegolmError::MissingRoomKey(_)) = opened {
            let since = machine.store().next_batch_token().await?;
            let changes = EncryptionSyncChanges {
                to_device_events: server.keys(since).await?,
                changed_devices: &Default::default(),
                one_time_keys_counts: &Default::default(),
                unused_fallback_keys: None,
                next_batch_token: None,
            };
            machine.receive_sync_changes_msc4186(changes, &trusts()).await?;
            opened = machine.decrypt_room_event(&event, &room, &trusts()).await;
        }
        let opened = match opened {
            Err(MegolmError::MissingRoomKey(_)) => continue,
            opened => opened?,
        };
        return match &opened.encryption_info.verification_state {
            VerificationState::Verified
            | VerificationState::Unverified(VerificationLevel::UnverifiedIdentity) => {
                let said = in_short(&opened.event.deserialize()?);
                // The notice waits for this, but not long.
                let told = tokio::time::timeout(TELLS, server.received(news)).await;
                if let Err(error) = told.context("it took too long").flatten() {
                    log::warn!("saying that a message has arrived: {error:#}");
                }
                Ok(said)
            }
            // The app shows such a message with a warning, for which there is no room here.
            VerificationState::Unverified(why) => bail!("it is doubtful: {why}"),
        };
    }
    bail!("its key is not here")
}

fn in_short(event: &AnyTimelineEvent) -> Option<Arc<str>> {
    let AnyTimelineEvent::MessageLike(event) = event else { return None };
    match event {
        AnyMessageLikeEvent::RoomMessage(MessageLikeEvent::Original(message)) => {
            match message.content.relates_to {
                Some(Relation::Replacement(_)) => None,
                _ => lines::in_short(&message.content.msgtype),
            }
        }
        AnyMessageLikeEvent::Sticker(MessageLikeEvent::Original(sticker)) => {
            Some(sticker.content.body.as_str().into())
        }
        AnyMessageLikeEvent::UnstablePollStart(_) => Some(words::poll()),
        _ => None,
    }
}

struct Server<'a> {
    web: reqwest::Client,
    at: Url,
    token: &'a str,
}

impl<'a> Server<'a> {
    fn new(session: &'a Session) -> Result<Self> {
        let web = reqwest::Client::builder().timeout(PATIENCE).build()?;
        Ok(Self { web, at: Url::parse(&session.server)?, token: &session.token })
    }

    async fn event(&self, room: &str, event: &str) -> Result<Value> {
        let mut at = self.at.join("/_matrix/client/v3/rooms/")?;
        at.path_segments_mut()
            .ok()
            .context("an odd address")?
            .pop_if_empty()
            .extend([room, "event", event]);
        let got = self.web.get(at).bearer_auth(self.token).send().await?;
        Ok(serde_json::from_slice(&got.error_for_status()?.bytes().await?)?)
    }

    /// Tells whoever wrote it that it is here, as the app does when it runs, see `received.rs`. This
    /// changes nothing that the app has.
    async fn received(&self, news: &News) -> Result<()> {
        let (Some(event), Some(from)) = (&news.event, &news.sender) else { return Ok(()) };
        let chats = [(OwnedRoomId::try_from(&*news.room)?, OwnedEventId::try_from(&**event)?)];
        let what = json!({ "messages": { from: { "*": Received { chats: chats.into() } } } });
        let mut at = self.at.join("/_matrix/client/v3/sendToDevice/")?;
        at.path_segments_mut()
            .ok()
            .context("an odd address")?
            .pop_if_empty()
            .extend([received::KIND, TransactionId::new().as_str()]);
        let told = self.web.put(at).bearer_auth(self.token);
        let told = told.header("content-type", "application/json").body(what.to_string());
        told.send().await?.error_for_status()?;
        Ok(())
    }

    /// What others have sent to this device alone, which is how keys come. The server takes it that
    /// everything until `since` has arrived, and forgets that. So this must be how far the app itself
    /// has got, and never further.
    async fn keys(&self, since: Option<String>) -> Result<Vec<Raw<AnyToDeviceEvent>>> {
        let mut ask = json!({ "enabled": true, "limit": 1000 });
        if let Some(since) = since {
            ask["since"] = since.into();
        }
        // Under a name of its own, or it would be taken for the app.
        let ask = json!({ "conn_id": "notice", "extensions": { "to_device": ask } });
        let mut at = self.at.join("/_matrix/client/unstable/org.matrix.simplified_msc3575/sync")?;
        // Nobody is here because a notice came.
        at.set_query(Some("timeout=0&set_presence=offline"));
        let got = self.web.post(at).bearer_auth(self.token);
        let got = got.header("content-type", "application/json").body(ask.to_string());
        let got = got.send().await?.error_for_status()?.bytes().await?;
        let mut got: Value = serde_json::from_slice(&got)?;
        let events = got["extensions"]["to_device"]["events"].take();
        Ok(serde_json::from_value::<Option<_>>(events)?.unwrap_or_default())
    }
}
