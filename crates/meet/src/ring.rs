//! When to ring. Everything about it is in the chat's sticky events, those that stay for a while
//! and are given to every device: who called, who declined. So nothing is remembered here, and
//! all of somebody's devices come to the same answer. Only that a call was answered is not in
//! them once who answered it has left; [`answered`] says what to remember of that.

use matrix_rtc_core::wire_event_type;
use matrix_sdk::Room;
use matrix_sdk::ruma::TransactionId;
use matrix_sdk::ruma::api::client::message::send_message_event;
use matrix_sdk::ruma::events::AnySyncTimelineEvent;
use matrix_sdk::ruma::serde::Raw;
use serde_json::{Value, json};
use spjallapp_model::Millis;
use spjallapp_push::RING;
use std::time::Duration;

use crate::work::SLOT;

/// What MatrixRTC says, whatever the call asks for.
const LONGEST: Millis = 120_000;

/// Somebody wants people in a call.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub event: String,
    pub from: String,
    pub device: Option<String>,
    pub sent: Millis,
    pub lasts: Millis,
    /// It is meant for us.
    pub for_us: bool,
}

impl Call {
    /// It is over then at the latest.
    pub fn until(&self) -> Millis {
        self.sent + self.lasts
    }
}

/// What the sticky events of a chat say about ringing.
#[derive(Debug, Default)]
pub struct Rings {
    pub calls: Vec<Call>,
    /// Who declined which call.
    pub declined: Vec<(String, String)>,
}

pub fn invite_type() -> &'static str {
    wire_event_type("m.rtc.invite")
}

pub fn decline_type() -> &'static str {
    wire_event_type("m.rtc.decline")
}

/// Whether an event says that somebody is in the chat's call. One who left says so with an event
/// of the same kind, which stays for as long.
pub fn is_there(kind: &str, content: &Value) -> bool {
    kind == wire_event_type("m.rtc.member")
        && content["slot_id"] == SLOT
        && content["member"]["membership"] == "join"
}

/// Whether anybody seems to be in the chat's call.
pub fn somebody(room: &Room) -> bool {
    room.sticky_events().live().iter().any(|event| {
        event.encryption_info().is_some()
            && field::<Value>(event.raw(), "content")
                .is_some_and(|content| is_there(&event.key.event_type.to_string(), &content))
    })
}

/// Whether the server has told us that we left a call, as it tells the others.
pub fn has_left(room: &Room, member: &str) -> bool {
    room.sticky_events().live().iter().any(|event| {
        event.key.sender == room.own_user_id()
            && field::<Value>(event.raw(), "content").is_some_and(|content| {
                content["member"]["id"] == member
                    && !is_there(&event.key.event_type.to_string(), &content)
            })
    })
}

pub fn read(room: &Room) -> Rings {
    let me = room.own_user_id().as_str();
    let mut rings = Rings::default();
    for event in room.sticky_events().live() {
        // Anybody, the server too, can say what is not encrypted.
        let Some(sealed) = event.encryption_info() else { continue };
        let from = event.key.sender.to_string();
        let device = sealed.sender_device.as_ref().map(ToString::to_string);
        let kind = event.key.event_type.to_string();
        let Some(content) = field::<Value>(event.raw(), "content") else { continue };
        if kind == invite_type() {
            let sent = field(event.raw(), "origin_server_ts").unwrap_or(0);
            rings.calls.extend(call(&content, me, event.event_id.to_string(), from, device, sent));
        } else if kind == decline_type()
            && let Some(which) = content["m.relates_to"]["event_id"].as_str()
        {
            rings.declined.push((from, which.to_owned()));
        }
    }
    rings
}

fn call(
    content: &Value,
    me: &str,
    event: String,
    from: String,
    device: Option<String>,
    sent: Millis,
) -> Option<Call> {
    // One that was taken back has nothing but its key.
    if content["slot_id"].as_str()? != SLOT {
        return None;
    }
    let mentions = &content["m.mentions"];
    let named = |who: &Value| who.as_array().is_some_and(|who| who.iter().any(|id| id == me));
    Some(Call {
        event,
        from,
        device,
        sent,
        lasts: content["lifetime"].as_u64()?.min(LONGEST),
        for_us: mentions["room"] == true || named(&mentions["user_ids"]),
    })
}

fn field<T: serde::de::DeserializeOwned>(raw: &Raw<AnySyncTimelineEvent>, name: &str) -> Option<T> {
    raw.get_field(name).ok().flatten()
}

/// Somebody in the call, as far as ringing goes.
#[derive(Clone, Copy, Debug)]
pub struct Present<'a> {
    pub who: &'a str,
    pub device: Option<&'a str>,
    /// When they joined.
    pub since: Millis,
}

/// The call to ring for, if any. `there` is who is in it.
pub fn now<'a>(rings: &'a Rings, me: &str, there: &[Present], now: Millis) -> Option<&'a Call> {
    // Answered, here or on another device.
    if there.iter().any(|somebody| somebody.who == me) {
        return None;
    }
    waiting(rings, me, there, now).max_by_key(|call| call.sent)
}

/// The calls that ask for us, and that we have not declined, by who else is `there`.
pub fn waiting<'a>(
    rings: &'a Rings,
    me: &str,
    there: &[Present],
    now: Millis,
) -> impl Iterator<Item = &'a Call> {
    rings.calls.iter().filter(move |call| {
        let caller_waits = there.iter().any(|somebody| {
            somebody.who == call.from
                && (somebody.device.is_none() || somebody.device == call.device.as_deref())
                // One who gave up and came back later did not call again.
                && somebody.since <= call.sent
        });
        let declined = rings.declined.iter().any(|(who, what)| who == me && *what == call.event);
        call.from != me && call.for_us && caller_waits && !declined && now < call.until()
    })
}

/// The calls that one of our devices has answered, by who is `there`. `here` says that this
/// device is in the call, or joining it.
///
/// A device that was there before the call was made answers nothing: it may have died in the call
/// before this one, and the server has not noticed yet.
pub fn answered<'a>(
    rings: &'a Rings,
    me: &str,
    there: &[Present],
    here: bool,
) -> impl Iterator<Item = &'a Call> {
    let ours = there.iter().filter(|somebody| somebody.who == me).map(|somebody| somebody.since);
    let last = if here { Some(Millis::MAX) } else { ours.max() };
    rings.calls.iter().filter(move |call| last.is_some_and(|last| call.sent <= last))
}

/// Tells the caller and our other devices. It is tried for as long as it matters.
pub async fn decline(room: Room, call: Call) {
    let content = json!({
        "m.relates_to": { "rel_type": "m.reference", "event_id": call.event },
        "msc4354_sticky_key": call.event,
    });
    let lasts = Duration::from_millis(call.lasts);
    let sent = async {
        let mut pause = Duration::from_millis(250);
        while let Err(error) =
            room.send_raw(decline_type(), &content).with_sticky_duration(lasts).await
        {
            log::warn!("declining: {error}");
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(Duration::from_secs(5));
        }
    };
    let _ = tokio::time::timeout(lasts, sent).await;
}

/// Has the server wake the phones of the others: see [`RING`]. It is tried for as long as it matters.
pub async fn wake(room: Room, ring: spjallapp_push::Ring) {
    let lasts = Duration::from_millis(ring.until.saturating_sub(crate::work::now()));
    let sent = async {
        let mut pause = Duration::from_millis(250);
        // The same each time, so that the server does it once.
        let once = TransactionId::new();
        loop {
            let content = Raw::new(&ring).map(Raw::cast_unchecked);
            let Ok(content) = content else { return };
            // Not through the room, which would encrypt it.
            let ask = send_message_event::v3::Request::new_raw(
                room.room_id().to_owned(),
                once.clone(),
                RING.into(),
                content,
            );
            let Err(error) = room.client().send(ask).await else { return };
            log::warn!("waking the others: {error}");
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(Duration::from_secs(5));
        }
    };
    let _ = tokio::time::timeout(lasts, sent).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "@me:x";
    const ANNA: &str = "@anna:x";

    fn anna_calls() -> Rings {
        let content = json!({
            "slot_id": SLOT, "lifetime": 60_000, "m.mentions": { "user_ids": [], "room": true },
        });
        let call = call(&content, ME, "$1".into(), ANNA.into(), Some("A".into()), 1000);
        Rings { calls: vec![call.unwrap()], declined: vec![] }
    }

    fn there(who: &str, since: Millis) -> Present<'_> {
        Present { who, device: Some("A"), since }
    }

    #[test]
    fn rings_while_the_caller_waits() {
        let rings = anna_calls();
        assert!(now(&rings, ME, &[there(ANNA, 900)], 2000).is_some());
        assert!(now(&rings, ME, &[], 2000).is_none(), "gave up, or has not come yet");
        assert!(now(&rings, ME, &[there(ANNA, 1500)], 2000).is_none(), "came back without calling");
        assert!(now(&rings, ME, &[there(ANNA, 900)], 61_000).is_none(), "too late");
        assert!(now(&rings, ANNA, &[there(ANNA, 900)], 2000).is_none(), "my own");
    }

    #[test]
    fn stops_when_answered_or_declined_anywhere() {
        let mut rings = anna_calls();
        assert!(now(&rings, ME, &[there(ANNA, 900), there(ME, 1500)], 2000).is_none());
        rings.declined.push(("@other:x".into(), "$1".into()));
        assert!(now(&rings, ME, &[there(ANNA, 900)], 2000).is_some(), "somebody else declined");
        rings.declined.push((ME.into(), "$1".into()));
        assert!(now(&rings, ME, &[there(ANNA, 900)], 2000).is_none());
    }

    #[test]
    fn knows_which_calls_were_answered() {
        let rings = anna_calls();
        let count = |there: &[Present], here| answered(&rings, ME, there, here).count();
        assert_eq!(count(&[there(ANNA, 900)], false), 0);
        assert_eq!(count(&[there(ANNA, 900), there(ME, 1500)], false), 1, "on another device");
        assert_eq!(count(&[there(ANNA, 900), there(ME, 500)], false), 0, "of the call before");
        assert_eq!(count(&[there(ANNA, 900)], true), 1, "here");
    }

    #[test]
    fn who_left_is_not_there() {
        let is = |slot: &str, said: &str| {
            let content = json!({ "slot_id": slot, "member": { "id": "1", "membership": said } });
            is_there(wire_event_type("m.rtc.member"), &content)
        };
        assert!(is(SLOT, "join"));
        assert!(!is(SLOT, "leave"));
        assert!(!is("m.game#x", "join"));
        assert!(!is_there(invite_type(), &json!({ "slot_id": SLOT })));
    }

    #[test]
    fn reads_only_what_is_a_call_for_us() {
        let read = |content: Value| call(&content, ME, "$1".into(), ANNA.into(), None, 0);
        assert_eq!(read(json!({ "msc4354_sticky_key": SLOT })), None, "taken back");
        assert_eq!(read(json!({ "slot_id": "m.game#x", "lifetime": 1 })), None);
        let others =
            json!({ "slot_id": SLOT, "lifetime": 1, "m.mentions": { "user_ids": [ANNA] } });
        assert!(!read(others).unwrap().for_us);
        let forever = json!({ "slot_id": SLOT, "lifetime": 1_000_000_000, "m.mentions": { "user_ids": [ME] } });
        let forever = read(forever).unwrap();
        assert!(forever.for_us);
        assert_eq!(forever.lasts, LONGEST);
    }
}
