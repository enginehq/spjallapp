//! Has the server wake this phone when something comes while the app is closed. The server decides
//! what is worth it, by rules that every Matrix server knows: they are kept there with the account.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use matrix_sdk::ruma::api::client::push::{
    Pusher, PusherIds, PusherInit, PusherKind, set_pushrule,
};
use matrix_sdk::ruma::push::{
    Action, EventMatchConditionData, EventPropertyIsConditionData, HttpPusherData,
    NewConditionalPushRule, NewPushRule, PushCondition, SoundTweakValue, Tweak,
};
use matrix_sdk::ruma::{Int, serde::JsonObject};
use matrix_sdk::{Client, HttpError};
use spjallapp_push::{CALLS, Key, PATH, RING};

use crate::account::House;

/// A phone as Apple knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Phone {
    /// What Apple knows the app by.
    pub app: String,
    /// Where Apple takes notices for it, and calls, which make it ring. In hexadecimal.
    pub notices: Option<String>,
    pub calls: Option<String>,
    /// What only this phone and our server know.
    pub key: Key,
    /// The app is not from TestFlight or the App Store.
    pub trying: bool,
    /// For tests: who asks Apple, instead of the server itself.
    pub through: Option<String>,
}

/// How long the events of a call stay, in milliseconds: who is in it, that it rings, and who declined.
/// What is in them is encrypted as every message is, and nobody is to be told of "a new message" for
/// them. The rules of a server can only look for a number as it is.
const STAYS: [i64; 3] = [3_600_000, 120_000, 60_000];

/// Until the server has it.
pub async fn register(house: Arc<House>) {
    let mut phone = house.desk.phone.subscribe();
    let mut pause = Duration::from_secs(5);
    loop {
        let now = phone.borrow_and_update().clone();
        let done = match &now {
            None => Ok(false),
            Some(phone) => tell(&house.client, phone).await,
        };
        match done {
            Ok(wakes) => {
                house.desk.wakes.send_replace(wakes);
                if phone.changed().await.is_err() {
                    return;
                }
                pause = Duration::from_secs(5);
            }
            Err(error) => {
                log::warn!("the server does not know this phone yet: {error:#}");
                tokio::select! {
                    () = tokio::time::sleep(pause) => {}
                    changed = phone.changed() => if changed.is_err() { return },
                }
                pause = (pause * 2).min(Duration::from_secs(300));
            }
        }
    }
}

/// Whether the server wakes phones at all.
async fn tell(client: &Client, phone: &Phone) -> Result<bool> {
    let to = match &phone.through {
        Some(to) => to.clone(),
        None => client.homeserver().join(PATH).context("the server has no address")?.into(),
    };
    let mut data = JsonObject::new();
    data.insert("key".into(), phone.key.write().into());
    data.insert("trying".into(), phone.trying.into());
    let known = [(&phone.notices, phone.app.clone()), (&phone.calls, phone.app.clone() + CALLS)];
    let known: Vec<_> =
        known.into_iter().filter_map(|(address, app)| Some((address.clone()?, app))).collect();
    if known.is_empty() {
        return Ok(false);
    }
    // First, so that the phone is not woken for nothing.
    for (name, rule) in rules() {
        let asked = client.send(set_pushrule::v3::Request::new(rule)).await;
        asked.with_context(|| format!("the rule {name}"))?;
    }
    for (address, app) in known {
        let mut http = HttpPusherData::new(to.clone());
        http.data = data.clone();
        let pusher: Pusher = PusherInit {
            ids: PusherIds::new(address, app),
            kind: PusherKind::Http(http),
            app_display_name: "Spjallapp".into(),
            device_display_name: "iPhone".into(),
            profile_tag: None,
            lang: "en".into(),
        }
        .into();
        // Not beside what somebody else on this phone had there: their messages are none of ours.
        match client.pusher().set(pusher, false).await {
            Ok(()) => {}
            Err(error) if is_refused(&error) => {
                log::info!("the server wakes no phones");
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(true)
}

fn is_refused(error: &matrix_sdk::Error) -> bool {
    let matrix_sdk::Error::Http(error) = error else { return false };
    let error: &HttpError = error;
    error.as_client_api_error().is_some_and(|error| error.status_code.as_u16() == 403)
}

/// What is quiet comes before everything that is said of one chat, and what is loud comes after a chat
/// that was muted. Both come before the rules that everybody has.
fn rules() -> Vec<(String, NewPushRule)> {
    let rule = |name: String, conditions, actions: Vec<Action>| {
        let loud = !actions.is_empty();
        let rule = NewConditionalPushRule::new(name.clone(), conditions, actions);
        let rule = if loud { NewPushRule::Underride(rule) } else { NewPushRule::Override(rule) };
        (name, rule)
    };
    let is = |key: &str, what: &str| {
        PushCondition::EventMatch(EventMatchConditionData::new(key.into(), what.into()))
    };
    let mut rules = Vec::new();
    for stays in STAYS {
        let key = "msc4354_sticky.duration_ms".to_owned();
        let stays = Int::try_from(stays).expect("it is small");
        let stays = EventPropertyIsConditionData::new(key, stays.into());
        let name = format!("app.spjall.quiet.{}", rules.len());
        rules.push(rule(name, vec![PushCondition::EventPropertyIs(stays)], vec![]));
    }
    // What is said of another message, or put in its place.
    for kind in ["m.annotation", "m.replace"] {
        let name = format!("app.spjall.quiet.{kind}");
        rules.push(rule(name, vec![is(r"content.m\.relates_to.rel_type", kind)], vec![]));
    }
    let loud = vec![Action::Notify, Action::SetTweak(Tweak::Sound(SoundTweakValue::Default))];
    rules.push(rule(RING.into(), vec![is("type", RING)], loud));
    rules
}
