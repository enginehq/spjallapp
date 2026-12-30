//! Messages that are marked: starred, for myself, and pinned, for everybody in the chat. The server
//! sees which ones, but not what is in them.

use crate::account::House;
use crate::open::Here;
use anyhow::{Context, Result};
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
            Ok(Some(kept)) => {
                self.now_starred(serde_json::from_str(kept.json().get()).unwrap_or_default()).await;
            }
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
        // One after the other: each writes all of them.
        let _turn = self.starred.turn.lock().await;
        let account = self.client.account();
        // Another device may have starred something that has not come here yet.
        let kept = account.fetch_account_data(KIND.into()).await?;
        let mut stars: Stars =
            kept.and_then(|kept| serde_json::from_str(kept.json().get()).ok()).unwrap_or_default();
        stars.set(&chat, &message, on, now());
        let content = Raw::new(&stars)?.cast_unchecked();
        account.set_account_data_raw(KIND.into(), content).await?;
        self.now_starred(stars).await;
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
        match room.load_or_fetch_event(message, None).await {
            Ok(event) => self.hit(chat, &event).await,
            Err(error) => {
                log::debug!("a marked message: {error}");
                None
            }
        }
    }
}

/// Of the list of starred messages.
#[derive(Default)]
pub struct Starred {
    turn: tokio::sync::Mutex<()>,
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
        match on {
            true => self.room().pin_event(&message).await?,
            false => self.room().unpin_event(&message).await?,
        };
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
