//! Messages that are marked: starred, for myself, and pinned, for everybody in the chat. The server
//! sees which ones, but not what is in them.

use crate::account::House;
use crate::open::Here;
use anyhow::{Context, Result};
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::ruma::events::relation::RelationType;
use matrix_sdk::ruma::events::room::pinned_events::RoomPinnedEventsEventContent;
use matrix_sdk::ruma::events::{AnyGlobalAccountDataEvent, GlobalAccountDataEventType};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{EventId, OwnedEventId, OwnedRoomId, RoomId};
use serde::{Deserialize, Serialize};
use spjallapp_model::{ChatId, Hit, Millis};
use std::sync::Arc;

const KIND: &str = "app.spjall.stars";
/// Matrix does not take more than 64 KB at once, and each is about 150 bytes.
const MOST: usize = 300;

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stars {
    #[serde(default)]
    stars: Vec<Star>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Star {
    chat: OwnedRoomId,
    message: OwnedEventId,
    /// When it was starred.
    at: Millis,
}

impl Stars {
    pub fn has(&self, chat: &RoomId, message: &EventId) -> bool {
        self.stars.iter().any(|star| star.message == message && star.chat == chat)
    }

    fn set(&mut self, chat: &RoomId, message: &EventId, on: bool, at: Millis) {
        self.stars.retain(|star| star.message != message || star.chat != chat);
        if on {
            self.stars.push(Star { chat: chat.to_owned(), message: message.to_owned(), at });
            let more = self.stars.len().saturating_sub(MOST);
            self.stars.drain(..more);
        }
    }
}

pub async fn watch(house: &Arc<House>) {
    house.find_stars().await;
    let weak = Arc::downgrade(house);
    house.client.add_event_handler(async move |event: AnyGlobalAccountDataEvent| {
        if let Some(house) = weak.upgrade()
            && event.event_type() == GlobalAccountDataEventType::from(KIND)
        {
            house.find_stars().await;
        }
    });
}

impl House {
    async fn find_stars(&self) {
        match self.client.account().account_data_raw(KIND.into()).await {
            Ok(Some(kept)) => match serde_json::from_str(kept.json().get()) {
                Ok(stars) => self.now_starred(stars).await,
                Err(error) => log::warn!("which messages are starred: {error}"),
            },
            Ok(None) => {}
            Err(error) => log::warn!("which messages are starred: {error}"),
        }
    }

    async fn now_starred(&self, stars: Stars) {
        let changed = {
            let mut known = self.stars.lock().unwrap();
            let changed = *known != stars;
            *known = stars;
            changed
        };
        self.starred_changed(changed).await;
    }

    async fn starred_changed(&self, changed: bool) {
        if changed {
            if let Ok(here) = self.here().await {
                here.look_again();
            }
            // Only once somebody has looked at the list.
            let shown = self.starred.is_shown();
            if shown {
                self.show_starred().await;
            }
        }
    }

    pub async fn star(&self, chat: &ChatId, message: &str, on: bool) -> Result<()> {
        let (chat, message) = (RoomId::parse(&*chat.0)?, EventId::parse(message)?);
        let turn = self.turn.lock().await;
        let account = self.client.account();
        // Another device may have starred something that has not come here yet.
        let kept = account.fetch_account_data(KIND.into()).await?;
        // What this one cannot read it does not write over either: a newer app may have written it.
        let kept = kept.map(|kept| serde_json::from_str(kept.json().get())).transpose()?;
        let mut stars: Stars = kept.unwrap_or_default();
        stars.set(&chat, &message, on, now());
        let content = Raw::new(&stars)?.cast_unchecked();
        account.set_account_data_raw(KIND.into(), content).await?;
        let changed = std::mem::replace(&mut *self.stars.lock().unwrap(), stars.clone()) != stars;
        // Looking them up takes a while, and nobody else has to wait for that.
        drop(turn);
        self.starred_changed(changed).await;
        Ok(())
    }

    /// Puts them in the view, with what is in them.
    pub async fn show_starred(&self) {
        self.starred.shown.store(true, std::sync::atomic::Ordering::Relaxed);
        let stars = self.stars.lock().unwrap().stars.clone();
        let mut hits = Vec::with_capacity(stars.len());
        for star in stars.iter().rev() {
            hits.extend(self.look_up(&star.chat, &star.message).await);
        }
        self.desk.change(|view| view.starred = Arc::new(hits));
    }

    /// A message in a few words, from this device or the server. Nothing when it was deleted, or when I
    /// am not in the chat any more.
    pub async fn look_up(&self, chat: &RoomId, message: &EventId) -> Option<Hit> {
        let room = self.client.get_room(chat)?;
        if room.state() != matrix_sdk::RoomState::Joined {
            return None;
        }
        let event = match room.load_or_fetch_event(message, None).await {
            Ok(event) => event,
            Err(error) => {
                log::debug!("a marked message: {error}");
                return None;
            }
        };
        let mut hit = self.hit(chat, &event).await?;
        if let Some(text) = self.changed_to(&room, &event).await {
            hit.text = text;
        }
        Some(hit)
    }

    /// What a message says now, if it was changed since.
    async fn changed_to(&self, room: &matrix_sdk::Room, event: &TimelineEvent) -> Option<Arc<str>> {
        let (cache, _keeps) = self.client.event_cache()?.room(room.room_id()).await.ok()?;
        let only = Some(vec![RelationType::Replacement]);
        let id = event.event_id()?;
        let changes = match cache.find_event(id).await.ok()? {
            Some(_) => cache.find_event_relations(id, only).await.ok()?,
            // What is older than what is kept here: the changes to it may not be here either.
            None => room.load_or_fetch_event_with_relations(id, only, None).await.ok()?.1,
        };
        let who = |event: &TimelineEvent| event.raw().get_field::<String>("sender").ok().flatten();
        let mut newest: Option<Hit> = None;
        // Nobody else can change it.
        for change in changes.iter().filter(|change| who(change) == who(event)) {
            let Some(hit) = self.hit(room.room_id(), change).await else { continue };
            if newest.as_ref().is_none_or(|newest| hit.at >= newest.at) {
                newest = Some(hit);
            }
        }
        newest.map(|hit| hit.text)
    }
}

/// Of the list of starred messages.
#[derive(Default)]
pub struct Starred {
    shown: std::sync::atomic::AtomicBool,
}

impl Starred {
    fn is_shown(&self) -> bool {
        self.shown.load(std::sync::atomic::Ordering::Relaxed)
    }
}

fn now() -> Millis {
    matrix_sdk::ruma::MilliSecondsSinceUnixEpoch::now().get().into()
}

impl Here {
    pub async fn pin_message(&self, message: &str, on: bool) -> Result<()> {
        let message = EventId::parse(message).context("no such message")?;
        let house = self.house();
        let _turn = house.turn.lock().await;
        // Not as the SDK does it, which writes what this device knew.
        let mut pins = self.room().load_pinned_events().await?.unwrap_or_default();
        let before = pins.len();
        pins.retain(|pin| *pin != message);
        if on {
            pins.push(message);
        } else if pins.len() == before {
            return Ok(());
        }
        self.room().send_state_event(RoomPinnedEventsEventContent::new(pins)).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_star_is_there_once_and_the_oldest_make_room() {
        let chat = RoomId::parse("!a:x").unwrap();
        let message = |n: usize| EventId::parse(format!("$m{n}")).unwrap();
        let mut stars = Stars::default();
        stars.set(&chat, &message(0), true, 1);
        stars.set(&chat, &message(0), true, 2);
        assert_eq!(stars.stars.len(), 1);
        for n in 1..=MOST {
            stars.set(&chat, &message(n), true, 3);
        }
        assert_eq!(stars.stars.len(), MOST);
        assert!(!stars.has(&chat, &message(0)));
        stars.set(&chat, &message(5), false, 4);
        assert!(!stars.has(&chat, &message(5)));
        assert!(serde_json::to_vec(&stars).unwrap().len() < 60_000);
    }
}
