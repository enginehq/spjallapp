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
use matrix_sdk::ruma::api::client::push::{RuleKind, delete_pushrule, get_pushrule, set_pushrule};
use matrix_sdk::ruma::push::{Action, NewPushRule, NewSimplePushRule, Ruleset, Tweak};
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, OwnedRoomId, RoomId};
use spjallapp_model::{ChatId, Kind, Millis, Mute};
use spjallapp_push::QUIET_UNTIL;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

fn now() -> Millis {
    MilliSecondsSinceUnixEpoch::now().get().into()
}

fn until(actions: &[Action]) -> Option<Millis> {
    actions.iter().find_map(|action| match action {
        Action::SetTweak(tweak) if tweak.set_tweak() == QUIET_UNTIL => {
            serde_json::from_str(tweak.value()?.get()).ok()
        }
        _ => None,
    })
}

/// The chats that are quiet for a while, and until when.
fn for_a_while(rules: &Ruleset) -> impl Iterator<Item = (&RoomId, Millis)> {
    let rules = rules.room.iter().filter(|rule| rule.enabled);
    rules.filter_map(|rule| Some((&*rule.rule_id, until(&rule.actions)?)))
}

/// Which chats are quiet for a while, once for the whole list. Not those whose time is over.
pub async fn quiet(house: &House) -> HashMap<OwnedRoomId, Millis> {
    let now = now();
    kept(house).await.into_iter().filter(|(_, until)| *until > now).collect()
}

async fn kept(house: &House) -> HashMap<OwnedRoomId, Millis> {
    let rules = house.client.notification_settings().await.ruleset().await;
    for_a_while(&rules).map(|(id, until)| (id.to_owned(), until)).collect()
}

/// When the first of these is over. A computer that slept does not count the time, so it looks now
/// and then.
pub fn next(quiet: &HashMap<OwnedRoomId, Millis>) -> Option<Duration> {
    let next = quiet.values().min()?.saturating_sub(now());
    Some(Duration::from_millis(next).min(Duration::from_secs(60)))
}

/// A rule whose time is over does nothing any more, so there is no hurry to take it away: another
/// device's clock may not be there yet.
const OVER: Millis = 5 * 60_000;

/// Takes the rules away that are over.
pub async fn watch(house: Arc<House>) {
    loop {
        for (id, until) in kept(&house).await {
            if until + OVER < now()
                && let Err(error) = house.quiet_is_over(&id, until).await
            {
                log::warn!("a rule that is over stays: {error:#}");
            }
        }
        tokio::time::sleep(Duration::from_millis(OVER)).await;
    }
}

impl House {
    fn chat_room(&self, id: &ChatId) -> Result<Room> {
        self.client.get_room(&RoomId::parse(&*id.0)?).context("no such chat")
    }

    /// This device may not have heard yet that somebody has muted the chat anew.
    async fn quiet_is_over(&self, id: &RoomId, until: Millis) -> Result<()> {
        let ask = get_pushrule::v3::Request::new(RuleKind::Room, id.to_string());
        let rule = self.client.send(ask).await?.rule;
        if self::until(&rule.actions) != Some(until) {
            return Ok(());
        }
        // Only this rule: it may be muted for good by now, and that is another one.
        let ask = delete_pushrule::v3::Request::new(RuleKind::Room, id.to_string());
        self.client.send(ask).await?;
        Ok(())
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
                let id = room.room_id();
                let until = serde_json::value::to_raw_value(&until)?;
                let until = Tweak::new(QUIET_UNTIL.into(), Some(until))?;
                let actions = vec![Action::Notify, Action::SetTweak(until)];
                let rule = NewSimplePushRule::new(id.to_owned(), actions);
                let rule = NewPushRule::Room(rule);
                self.client.send(set_pushrule::v3::Request::new(rule)).await?;
                // What it was muted with before goes only now, so that it is never heard in between.
                let before = settings.ruleset().await;
                if before.override_.iter().any(|rule| rule.rule_id == *id.as_str()) {
                    let ask = delete_pushrule::v3::Request::new(RuleKind::Override, id.to_string());
                    self.client.send(ask).await?;
                }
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
