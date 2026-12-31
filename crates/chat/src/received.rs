//! What has arrived on somebody's devices, before they have read it. Matrix knows only what was read,
//! so our app says this itself, to the devices of whoever wrote. It is not encrypted, no more than what
//! was read is: the server has just handed the message over and knows it anyway.

use crate::account::House;
use anyhow::{Context, Result};
use futures_util::{StreamExt, pin_mut};
use matrix_sdk::config::RequestConfig;
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::ruma::api::client::to_device::send_event_to_device::v3::Request;
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::to_device::DeviceIdOrAllDevices;
use matrix_sdk::ruma::{OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, TransactionId, UserId};
use matrix_sdk::sync::{RoomUpdates, Timeline};
use matrix_sdk::{Room, RoomMemberships, RoomState};
use serde::{Deserialize, Serialize};
use spjallapp_model::Millis;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

pub const KIND: &str = "app.spjall.received";
/// What was last told in every chat, and what others have told, on this disk.
const TOLD: &str = "received.told";
const HEARD: &str = "received.heard";
/// How soon a message is looked at again that came before its key.
const UNLOCKS: Duration = Duration::from_secs(1);
/// How many such messages are kept in mind.
const LOCKED: usize = 20;
/// Messages come in bursts.
const GATHERS: Duration = Duration::from_millis(300);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);
/// What somebody writes. Nobody waits for the rest to arrive.
const WRITTEN: [&str; 3] = ["m.room.message", "m.sticker", "org.matrix.msc3381.poll.start"];

/// In which chats everything up to which event has arrived.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Received {
    pub chats: BTreeMap<OwnedRoomId, OwnedEventId>,
}

/// Until when somebody has received everything in a chat, by the clock of the server.
pub type Heard = HashMap<OwnedRoomId, HashMap<OwnedUserId, Millis>>;

/// Before the first news of the server, so that none is missed.
pub async fn watch(house: &Arc<House>) {
    let heard: Result<Option<Heard>> = house.get(HEARD).await;
    match heard {
        Ok(heard) => {
            let mut heard = heard.unwrap_or_default();
            let there = |id: &RoomId| house.client.get_room(id).is_some();
            heard.retain(|id, _| there(id));
            *house.received.lock().unwrap() = heard;
        }
        Err(error) => log::warn!("what others have received: {error:#}"),
    }
    let said = house.client.subscribe_to_custom_to_device_messages(vec![KIND.into()]);
    let home = house.clone();
    house.run(async move {
        pin_mut!(said);
        while let Some(said) = said.next().await {
            if let Err(error) = home.hear(said.raw.json().get()).await {
                log::debug!("that something was received: {error:#}");
            }
        }
    });
    house.run(tell(house.clone(), house.client.subscribe_to_all_room_updates()));
}

/// What is still to be told, and to whom.
type ToTell = BTreeMap<OwnedUserId, Received>;

/// A message that came without its key, and who wrote it.
struct Locked {
    chat: OwnedRoomId,
    message: OwnedEventId,
    from: OwnedUserId,
}

async fn tell(house: Arc<House>, mut news: tokio::sync::broadcast::Receiver<RoomUpdates>) {
    let mut told: BTreeMap<OwnedRoomId, OwnedEventId> =
        house.get(TOLD).await.ok().flatten().unwrap_or_default();
    let mut waits = ToTell::new();
    let mut pause = GATHERS;
    let mut locked: Vec<Locked> = Vec::new();
    let keys = house.client.encryption().room_keys_received_stream().await;
    let mut keys = pin!(futures_util::stream::iter(keys).flatten().fuse());
    // When the locked ones are looked at, and in which chats.
    let mut look = None;
    let mut fresh = HashSet::new();
    loop {
        // More may come while it waits, and all of it goes together.
        let sleep = tokio::time::sleep(pause);
        pin_mut!(sleep);
        loop {
            tokio::select! {
                new = news.recv() => match new {
                    Ok(new) => {
                        for (id, room) in new.joined {
                            let before = locked.len();
                            house.arrived(&id, &room.timeline, &told, &mut waits, &mut locked).await;
                            if locked.len() > before {
                                look = Some(Instant::now() + UNLOCKS);
                                fresh.insert(id);
                            }
                        }
                        let many = locked.len().saturating_sub(LOCKED);
                        locked.drain(..many);
                        // What did not go the last time is not tried again for every message.
                        if pause == GATHERS {
                            sleep.as_mut().reset(Instant::now() + pause);
                        }
                    }
                    // The next message says it for these too.
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                },
                Some(new) = keys.next() => {
                    let new = new.unwrap_or_default().into_iter().map(|key| key.room_id);
                    fresh.extend(new.filter(|id| locked.iter().any(|one| one.chat == *id)));
                    if !fresh.is_empty() {
                        look.get_or_insert(Instant::now() + UNLOCKS);
                    }
                }
                () = tokio::time::sleep_until(look.unwrap_or_else(Instant::now)), if look.is_some() => {
                    look = None;
                    house.unlocked(&std::mem::take(&mut fresh), &mut locked, &mut waits).await;
                }
                () = &mut sleep, if !waits.is_empty() => break,
            }
        }
        match house.tell_received(&waits).await {
            Ok(()) => {
                let all = std::mem::take(&mut waits);
                told.extend(all.into_values().flat_map(|one| one.chats));
                pause = GATHERS;
                if let Err(error) = house.put(TOLD, &told).await {
                    log::warn!("noting what was said to have arrived: {error:#}");
                }
            }
            Err(error) => {
                log::debug!("saying what has arrived: {error:#}");
                pause = (pause * 4).min(LONGEST_PAUSE);
            }
        }
    }
}

impl House {
    async fn arrived(
        &self,
        id: &RoomId,
        new: &Timeline,
        told: &BTreeMap<OwnedRoomId, OwnedEventId>,
        waits: &mut ToTell,
        kept: &mut Vec<Locked>,
    ) {
        let me = self.client.user_id();
        let Some(newest) = new.events.iter().rev().find_map(TimelineEvent::event_id) else {
            return;
        };
        if told.get(id).is_some_and(|told| **told == *newest) {
            return;
        }
        let from = |event: &TimelineEvent| event.raw().get_field::<OwnedUserId>("sender").ok()?;
        // What cannot be read yet has not arrived, for whoever wrote it.
        let mut locked = Vec::new();
        for event in new.events.iter().filter(|event| event.kind.is_utd()) {
            let Some(from) = from(event) else { continue };
            if Some(&*from) != me
                && let Some(message) = event.event_id()
            {
                let message = (*message).to_owned();
                kept.push(Locked { chat: id.to_owned(), message, from: from.clone() });
            }
            locked.push(from);
        }
        let mut who: Vec<_> =
            new.events.iter().filter(|event| is_written(event)).filter_map(from).collect();
        // There was more than what came, from anybody.
        if new.limited
            && let Some(room) = self.client.get_room(id)
        {
            match room.members(RoomMemberships::JOIN).await {
                Ok(all) => who.extend(all.iter().map(|member| member.user_id().to_owned())),
                Err(error) => log::debug!("who is told that something arrived: {error}"),
            }
        }
        for one in who.into_iter().filter(|one| Some(&**one) != me && !locked.contains(one)) {
            waits.entry(one).or_default().chats.insert(id.to_owned(), (*newest).to_owned());
        }
    }

    /// Finds out which of them can be read by now.
    async fn unlocked(
        &self,
        fresh: &HashSet<OwnedRoomId>,
        locked: &mut Vec<Locked>,
        waits: &mut ToTell,
    ) {
        for one in std::mem::take(locked) {
            if !fresh.contains(&one.chat) {
                locked.push(one);
                continue;
            }
            let Some(room) = self.client.get_room(&one.chat) else { continue };
            // From the server: what is kept here may not have been opened yet.
            match room.event(&one.message, Some(quick())).await {
                Ok(event) if !event.kind.is_utd() => {
                    let chats = &mut waits.entry(one.from).or_default().chats;
                    chats.entry(one.chat).or_insert(one.message);
                }
                Ok(_) => locked.push(one),
                Err(error) => {
                    log::debug!("whether a message can be read now: {error}");
                    locked.push(one);
                }
            }
        }
    }

    async fn tell_received(&self, all: &ToTell) -> Result<()> {
        let mut messages = BTreeMap::new();
        for (who, what) in all {
            let what = Raw::new(what)?.cast_unchecked();
            messages
                .insert(who.clone(), BTreeMap::from([(DeviceIdOrAllDevices::AllDevices, what)]));
        }
        let ask = Request::new_raw(KIND.into(), TransactionId::new(), messages);
        self.client.send(ask).with_request_config(quick()).await?;
        Ok(())
    }

    async fn hear(&self, said: &str) -> Result<()> {
        #[derive(Deserialize)]
        struct Said {
            sender: OwnedUserId,
            content: Received,
        }
        let Said { sender, content } = serde_json::from_str(said)?;
        let mut new = Vec::new();
        for (id, event) in content.chats {
            let Some(room) = self.client.get_room(&id) else { continue };
            // Whoever is not in it has nothing to say about it.
            if room.state() != RoomState::Joined || !is_in(&room, &sender).await {
                continue;
            }
            // When that was is known here, and not taken from them.
            let event = match room.load_or_fetch_event(&event, Some(quick())).await {
                Ok(event) => event,
                Err(error) => {
                    log::debug!("what somebody has received: {error}");
                    continue;
                }
            };
            let at: Option<Millis> = event.raw().get_field("origin_server_ts")?;
            let at = at.context("it came at no time")?;
            let later = {
                let mut heard = self.received.lock().unwrap();
                let before = heard.entry(id.clone()).or_default().entry(sender.clone());
                let before = before.or_default();
                let later = *before < at;
                *before = at.max(*before);
                later
            };
            if later {
                new.push(id);
            }
        }
        if new.is_empty() {
            return Ok(());
        }
        // Before anybody sees it: they may close the app then.
        let heard = self.received.lock().unwrap().clone();
        let kept = self.put(HEARD, &heard).await;
        if let Ok(here) = self.here().await
            && new.iter().any(|id| here.room().room_id() == id)
        {
            here.received();
        }
        kept
    }
}

async fn is_in(room: &Room, who: &UserId) -> bool {
    let member = room.get_member_no_sync(who).await.ok().flatten();
    member.is_some_and(|member| *member.membership() == MembershipState::Join)
}

fn is_written(event: &TimelineEvent) -> bool {
    let kind = event.raw().get_field::<String>("type").ok().flatten();
    kind.is_some_and(|kind| WRITTEN.contains(&&*kind))
}

/// It is tried again later all the same.
fn quick() -> RequestConfig {
    RequestConfig::new().timeout(Duration::from_secs(10)).retry_limit(1)
}
