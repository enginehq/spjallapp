//! Pictures, files and links that were sent in the open chat, for a page of their own.

use crate::account::House;
use crate::lines;
use crate::open::Here;
use anyhow::Result;
use matrix_sdk::ruma::events::room::message::{MessageType, Relation};
use matrix_sdk::ruma::events::{AnySyncMessageLikeEvent, AnySyncTimelineEvent};
use spjallapp_model::{Body, Linked, Older, Shared, SharedFile};
use std::collections::HashMap;
use std::sync::Arc;

/// How many messages are loaded for more of it.
const PAGE: u16 = 200;

impl Here {
    pub async fn shared(&self, more: bool) -> Result<()> {
        let house = self.house();
        let chat: spjallapp_model::ChatId = self.room().room_id().as_str().into();
        if more {
            house.desk.change(|view| {
                if let Some(shared) = view.shared.as_mut().filter(|shared| shared.chat == chat) {
                    Arc::make_mut(shared).older = Older::Loading;
                }
            });
        }
        let whole = if more { self.timeline().paginate_backwards(PAGE).await } else { Ok(false) };
        let known = self.is_whole() || matches!(whole, Ok(true));
        let shared = self.house().find_shared(self, known).await?;
        house.desk.change(|view| view.shared = Some(Arc::new(shared)));
        whole?;
        Ok(())
    }
}

impl House {
    async fn find_shared(&self, here: &Here, whole: bool) -> Result<Shared> {
        let room = here.room();
        let mut shared = Shared {
            chat: room.room_id().as_str().into(),
            pictures: vec![],
            files: vec![],
            links: vec![],
            older: if whole { Older::Beginning } else { Older::More },
        };
        let mut events = self.kept_events(room.room_id(), "m.room.message").await?;
        events.sort_by_cached_key(|event| {
            std::cmp::Reverse(event.raw().get_field::<u64>("origin_server_ts").ok().flatten())
        });
        // What was changed says what it says now. The newest is first.
        let mut changed = HashMap::new();
        for event in events {
            let Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::RoomMessage(said))) =
                event.raw().deserialize()
            else {
                continue;
            };
            // Nothing is left of one that was deleted.
            let Some(said) = said.as_original() else { continue };
            // Any change is newer than the message, but a clock may be wrong: then it stays as it was.
            if let Some(Relation::Replacement(new)) = &said.content.relates_to {
                let what = (new.event_id.clone(), said.sender.clone());
                changed.entry(what).or_insert_with(|| new.new_content.msgtype.clone());
                continue;
            }
            let message: Arc<str> = said.event_id.as_str().into();
            let from = crate::search::name(room, &said.sender).await;
            let at = said.origin_server_ts.get().into();
            let kind = changed.get(&(said.event_id.clone(), said.sender.clone()));
            let kind = kind.unwrap_or(&said.content.msgtype);
            let said = lines::body(&self.files, kind);
            // The first of an album is the first here too.
            for body in said.iter().flat_map(Body::files) {
                let list = match body {
                    Body::Picture(_) | Body::Video(_) => Some(&mut shared.pictures),
                    Body::Sound(_) | Body::File(_) => Some(&mut shared.files),
                    _ => None,
                };
                if let Some(list) = list {
                    let (message, from, body) = (message.clone(), from.clone(), body.clone());
                    list.push(SharedFile { message, from, at, body });
                }
            }
            for link in links(words(kind)) {
                shared.links.push(Linked {
                    message: message.clone(),
                    from: from.clone(),
                    at,
                    link: link.into(),
                });
            }
        }
        Ok(shared)
    }
}

fn words(message: &MessageType) -> &str {
    match message {
        MessageType::Image(it) => it.caption(),
        MessageType::Video(it) => it.caption(),
        MessageType::Audio(it) => it.caption(),
        MessageType::File(it) => it.caption(),
        MessageType::Gallery(it) => Some(&*it.body),
        other => Some(other.body()),
    }
    .unwrap_or_default()
}

/// The addresses in a text, each once.
fn links(text: &str) -> Vec<&str> {
    let mut links = Vec::new();
    let ends = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`' | '|');
    for part in text.split(ends) {
        let starts = ["https://", "http://"];
        let Some(at) = starts.iter().filter_map(|start| part.find(start)).min() else { continue };
        let mut link = &part[at..];
        loop {
            let last = link.chars().next_back();
            let closes = match last {
                Some('.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_') => true,
                // Unless it was opened in the address, as in one of Wikipedia.
                Some(')') => link.matches(')').count() > link.matches('(').count(),
                Some(']') => link.matches(']').count() > link.matches('[').count(),
                _ => false,
            };
            if !closes {
                break;
            }
            link = &link[..link.len() - 1];
        }
        if url::Url::parse(link).is_ok_and(|url| url.has_host()) && !links.contains(&link) {
            links.push(link);
        }
    }
    links
}

#[cfg(test)]
mod tests {
    use super::links;

    #[test]
    fn finds_addresses_as_people_write_them() {
        let found = links(
            "See https://example.org/a?b=c, or (https://en.wikipedia.org/wiki/Red_(colour)). \
             [here](http://x.is/y) <https://example.org/a?b=c> **https://z.is** https:// nothttp",
        );
        assert_eq!(
            found,
            [
                "https://example.org/a?b=c",
                "https://en.wikipedia.org/wiki/Red_(colour)",
                "http://x.is/y",
                "https://z.is",
            ]
        );
    }
}
