//! Finding old messages. The words of every chat are kept on this device, encrypted, and are never
//! asked of the server: it could not read them, and need not know what somebody looks for.

use crate::account::House;
use crate::lines;
use anyhow::Result;
use futures_util::{StreamExt, pin_mut};
use matrix_sdk::Room;
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::event_cache::SearchBackfillStrategy;
use matrix_sdk::ruma::events::room::message::{Relation, RoomMessageEventContentWithoutRelation};
use matrix_sdk::ruma::events::{AnySyncMessageLikeEvent, AnySyncTimelineEvent};
use matrix_sdk::ruma::{EventId, OwnedEventId};
use spjallapp_model::{ChatId, Hit, Said};
use std::sync::Arc;
use std::time::Duration;

/// How many messages are shown for some words: the newest.
const MOST: usize = 50;
/// How far back a chat is loaded to show a message in its place.
const FARTHEST: usize = 20_000;
const PAGE: u16 = 200;

/// Reads what was said in the last months, so that it can be found on a new device too. The SDK
/// looks only at the chats that are there when it begins, and it hears of them bit by bit.
pub async fn look_back(house: Arc<House>) {
    let Some(cache) = house.client.event_cache() else {
        return;
    };
    loop {
        house.new_chat.notified().await;
        // More may come with it.
        tokio::time::sleep(Duration::from_secs(2)).await;
        // What has been read already is on the disk, so doing it again takes little.
        cache.run_search_backfill(SearchBackfillStrategy::Foreground).await;
    }
}

/// Comes after every other letter there is, and is one itself, or the index would drop it.
const LAST: char = '\u{2FA1D}';

/// What the index understands: every word is the beginning of one in the message. It has no other
/// way to say that than as everything between two words. Nothing when there is no word.
fn query(words: &str) -> Option<String> {
    let parts: Vec<_> = words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        // Letters and numbers only, so none of them means anything to the index.
        .map(|part| {
            let part = part.to_lowercase();
            format!("body:[{part} TO {part}{LAST}]")
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" AND "))
}

impl House {
    pub async fn find_messages(&self, words: String, turn: u64) -> Result<()> {
        let mut messages = Vec::new();
        if let Some(query) = query(&words) {
            let pages = self.client.search_messages(query).build_events();
            pin_mut!(pages);
            while messages.len() < MOST
                && self.messages.is(turn)
                && let Some(page) = pages.next().await
            {
                for (room, event) in page? {
                    messages.extend(self.hit(&room, &event).await);
                }
            }
            messages.truncate(MOST);
        }
        self.desk.change(|view| {
            // Something else may be looked for by now.
            if self.messages.is(turn) {
                view.said = Arc::new(Said { words: words.into(), messages });
            }
        });
        Ok(())
    }

    async fn hit(&self, room: &matrix_sdk::ruma::RoomId, event: &TimelineEvent) -> Option<Hit> {
        let room = self.client.get_room(room)?;
        let AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(said)) =
            event.raw().deserialize().ok()?
        else {
            return None;
        };
        let said = said.as_original()?;
        // A message that was changed is found by its new words, and stands where it first did.
        let (content, message): (RoomMessageEventContentWithoutRelation, _) =
            match said.content.relates_to.clone() {
                Some(Relation::Replacement(new)) => (new.new_content, new.event_id),
                _ => (said.content.clone().into(), said.event_id.clone()),
            };
        let mine = Some(&*said.sender) == self.client.user_id();
        Some(Hit {
            chat: room.room_id().as_str().into(),
            message: message.as_str().into(),
            from: name(&room, &said.sender).await,
            mine,
            at: said.origin_server_ts.get().into(),
            text: lines::in_short(self.desk.words, &content.msgtype)?,
        })
    }

    /// Opens the chat and loads its past until the message is there.
    pub async fn reach(self: &Arc<Self>, chat: &ChatId, message: &str, turn: u64) -> Result<()> {
        let message: OwnedEventId = EventId::parse(message)?;
        let opened = self.open_chat(chat, turn).await;
        if opened.is_err() {
            self.not_opened(chat, turn);
        }
        let Some(here) = opened? else {
            return Ok(());
        };
        here.show(message.clone());
        // Unless somebody goes to another chat in the meantime.
        while self.went.is(turn) {
            let (count, there) = here.has(&message);
            if there || count > FARTHEST || here.timeline().paginate_backwards(PAGE).await? {
                break;
            }
        }
        Ok(())
    }
}

async fn name(room: &Room, who: &matrix_sdk::ruma::UserId) -> Arc<str> {
    match room.get_member_no_sync(who).await {
        Ok(Some(member)) => member.name().into(),
        _ => who.localpart().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{LAST, query};

    #[test]
    fn words_that_mean_something_to_the_index_are_only_words() {
        let whole = |words: [&str; 3]| {
            words.map(|word| format!("body:[{word} TO {word}{LAST}]")).join(" AND ")
        };
        assert_eq!(query("Fjöl"), Some(format!("body:[fjöl TO fjöl{LAST}]")));
        assert_eq!(query(" a] OR (b* "), Some(whole(["a", "or", "b"])));
        assert_eq!(query("?! *"), None);
    }
}
