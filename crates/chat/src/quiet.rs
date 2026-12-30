//! Where a chat stands in the list, and whether it may disturb. All of it is kept with the account, so
//! it is the same on all my devices.
//!
//! Muting is a rule of the server: it wakes no phone for that chat. Matrix has no rules that end by
//! themselves, and a phone that sleeps cannot end one. So a rule that is to end does wake phones, and
//! says until when it is not to: whoever passes it on to Apple, which is our own server, goes by that,
//! and so does this app.

use crate::account::House;
use crate::list;
use anyhow::{Context, Result};
use matrix_sdk::Room;
use matrix_sdk::notification_settings::{IsEncrypted, IsOneToOne, RoomNotificationMode};
use matrix_sdk::ruma::api::client::push::set_pushrule;
use matrix_sdk::ruma::push::{Action, NewPushRule, NewSimplePushRule, Ruleset, Tweak};
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedRoomId, RoomId};
use spjallapp_model::{ChatId, Kind, Millis, Mute};
use spjallapp_push::QUIET_UNTIL;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

fn now() -> Millis {
    MilliSecondsSinceUnixEpoch::now().get().into()
}

/// The chats that are quiet for a while, and until when.
fn for_a_while(rules: &Ruleset) -> impl Iterator<Item = (&RoomId, Millis)> {
    rules.room.iter().filter(|rule| rule.enabled).filter_map(|rule| {
        let until = rule.actions.iter().find_map(|action| match action {
            Action::SetTweak(tweak) if tweak.set_tweak() == QUIET_UNTIL => {
                serde_json::from_str(tweak.value()?.get()).ok()
            }
            _ => None,
        });
        Some((&*rule.rule_id, until?))
    })
}

/// Which chats are quiet for a while, once for the whole list.
pub async fn quiet(house: &House) -> std::collections::HashMap<OwnedRoomId, Millis> {
    let rules = house.client.notification_settings().await.ruleset().await;
    for_a_while(&rules).map(|(id, until)| (id.to_owned(), until)).collect()
}

/// Takes the rules away that are over.
pub async fn watch(house: Arc<House>) {
    let settings = house.client.notification_settings().await;
    let mut changes = settings.subscribe_to_changes();
    let mut pause = Duration::ZERO;
    loop {
        let all = quiet(&house).await;
        let next = all.values().min().map(|until| until.saturating_sub(now()));
        // A computer that slept does not count the time, so it looks now and then.
        let next = next.map(|wait| Duration::from_millis(wait).min(Duration::from_secs(60)));
        tokio::select! {
            changed = changes.recv() => if let Err(RecvError::Closed) = changed { return },
            () = tokio::time::sleep(next.unwrap_or_default().max(pause)), if next.is_some() => {}
        }
        pause = Duration::ZERO;
        for (id, _) in quiet(&house).await.into_iter().filter(|(_, until)| *until <= now()) {
            if let Err(error) = house.mute(&id.as_str().into(), Mute::No).await {
                log::warn!("a chat may be heard again: {error:#}");
                pause = Duration::from_secs(30);
            }
        }
    }
}

impl House {
    fn chat_room(&self, id: &ChatId) -> Result<Room> {
        self.client.get_room(&RoomId::parse(&*id.0)?).context("no such chat")
    }

    pub async fn mute(&self, id: &ChatId, mute: Mute) -> Result<()> {
        let room = self.chat_room(id)?;
        let settings = self.client.notification_settings().await;
        match mute {
            Mute::Always => {
                settings
                    .set_room_notification_mode(room.room_id(), RoomNotificationMode::Mute)
                    .await?;
            }
            Mute::No => {
                let private = list::kind(&room).await == Kind::Private;
                // What is quiet for a while is not muted for the SDK.
                settings.delete_user_defined_room_rules(room.room_id()).await?;
                settings
                    .unmute_room(
                        room.room_id(),
                        IsEncrypted::from(room.latest_encryption_state().await?.is_encrypted()),
                        IsOneToOne::from(private),
                    )
                    .await?;
            }
            Mute::Until(until) => {
                settings.delete_user_defined_room_rules(room.room_id()).await?;
                let until = serde_json::value::to_raw_value(&until)?;
                let until = Tweak::new(QUIET_UNTIL.into(), Some(until))?;
                let actions = vec![Action::Notify, Action::SetTweak(until)];
                let rule = NewSimplePushRule::new(room.room_id().to_owned(), actions);
                let rule = NewPushRule::Room(rule);
                self.client.send(set_pushrule::v3::Request::new(rule)).await?;
            }
        }
        Ok(())
    }

    pub async fn pin(&self, id: &ChatId, on: bool) -> Result<()> {
        Ok(self.chat_room(id)?.set_is_favourite(on, None).await?)
    }

    pub async fn archive(&self, id: &ChatId, on: bool) -> Result<()> {
        Ok(self.chat_room(id)?.set_is_low_priority(on, None).await?)
    }
}
