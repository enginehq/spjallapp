//! People I do not want to hear from, and telling whoever runs the server about them.
//!
//! The list of the blocked is kept with the account, and the server goes by it: it passes on nothing
//! that they write, no invitation and no notice. Nobody is told that they were blocked.

use crate::account::House;
use crate::lines;
use crate::open::Here;
use crate::people::unknown;
use anyhow::{Context, Result};
use matrix_sdk::ruma::api::client::reporting::report_user;
use matrix_sdk::ruma::events::ignored_user_list::{IgnoredUser, IgnoredUserListEventContent};
use matrix_sdk::ruma::events::{AnyGlobalAccountDataEvent, GlobalAccountDataEventType};
use matrix_sdk::ruma::{EventId, OwnedUserId, UserId};
use spjallapp_model::{Person, PersonId};
use std::sync::Arc;

/// The most bytes that the server takes for a reason.
const ROOM: usize = 1900;

pub async fn watch(house: &Arc<House>) {
    house.find_blocked().await;
    let weak = Arc::downgrade(house);
    house.client.add_event_handler(async move |event: AnyGlobalAccountDataEvent| {
        if let Some(house) = weak.upgrade()
            && event.event_type() == GlobalAccountDataEventType::IgnoredUserList
        {
            house.find_blocked().await;
        }
    });
}

impl House {
    async fn find_blocked(&self) {
        let kept = self.client.account().account_data::<IgnoredUserListEventContent>().await;
        let who: Vec<OwnedUserId> = match kept.map(|kept| kept.map(|kept| kept.deserialize())) {
            Ok(Some(Ok(kept))) => kept.ignored_users.into_keys().collect(),
            Ok(None) => vec![],
            Ok(Some(Err(error))) => return log::warn!("who is blocked: {error}"),
            Err(error) => return log::warn!("who is blocked: {error}"),
        };
        let mut people = Vec::with_capacity(who.len());
        for id in who {
            people.push(self.known(&id).await);
        }
        people.sort_by_cached_key(|person| person.name.to_lowercase());
        self.desk.change(|view| {
            if *view.blocked != people {
                view.blocked = Arc::new(people);
            }
        });
    }

    /// Somebody as they are in any of my chats.
    async fn known(&self, id: &UserId) -> Person {
        for room in self.client.rooms() {
            if let Ok(Some(member)) = room.get_member_no_sync(id).await {
                return Person {
                    id: id.as_str().into(),
                    name: member.name().into(),
                    picture: member.avatar_url().map(|uri| self.files.plain(uri.to_owned())),
                };
            }
        }
        unknown(&id.as_str().into())
    }

    pub async fn block(&self, who: &PersonId, on: bool) -> Result<()> {
        let who = UserId::parse(&*who.0)?;
        let account = self.client.account();
        // The SDK would write what it knew before, without what was changed a moment ago.
        let _turn = self.turn.lock().await;
        let kept = account.fetch_account_data_static::<IgnoredUserListEventContent>().await?;
        let mut list = match kept {
            Some(kept) => kept.deserialize()?,
            None => IgnoredUserListEventContent::default(),
        };
        let changed = match on {
            true => list.ignored_users.insert(who, IgnoredUser::new()).is_none(),
            false => list.ignored_users.remove(&who).is_some(),
        };
        if changed {
            account.set_account_data(list).await?;
        }
        Ok(())
    }
}

impl Here {
    pub async fn report(&self, who: &PersonId, message: Option<&str>, why: &str) -> Result<()> {
        let house = self.house();
        let why = why.trim();
        match message {
            Some(message) => {
                let message = EventId::parse(message).context("no such message")?;
                let event = self.timeline().item_by_event_id(&message).await;
                let said = event.and_then(|event| lines::told(event.content()));
                let said = said.context("nothing is left of that message")?;
                let reason = format!("{}\n\nMessage: ", cut(why, ROOM / 2));
                let left = ROOM.saturating_sub(reason.len());
                let reason = format!("{reason}{}", cut(&said, left));
                self.room().report_content(message, Some(reason)).await?;
            }
            None => {
                let who = UserId::parse(&*who.0)?;
                let request = report_user::v3::Request::new(who, cut(why, ROOM).into_owned());
                house.client.send(request).await?;
            }
        }
        house.desk.change(|view| view.reported += 1);
        Ok(())
    }
}

/// With a sign at the end where something is left out.
fn cut(text: &str, bytes: usize) -> std::borrow::Cow<'_, str> {
    if text.len() <= bytes {
        return text.into();
    }
    let sign = "…";
    format!("{}{sign}", &text[..text.floor_char_boundary(bytes.saturating_sub(sign.len()))]).into()
}

#[cfg(test)]
mod tests {
    use super::cut;

    #[test]
    fn a_long_message_is_cut_between_letters() {
        assert_eq!(cut("þþþ", 5), "þ…");
        assert_eq!(cut("abc", 5), "abc");
    }
}
