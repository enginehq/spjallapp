//! The calls there were. Who called, who came and who declined is in the messages of a chat, which are
//! encrypted and which this device keeps, so all of my devices know of the same calls and nothing has
//! to be written down for it.

use crate::account::House;
use crate::words;
use anyhow::Result;
use matrix_sdk::Room;
use matrix_sdk::deserialized_responses::TimelineEvent;
use matrix_sdk::ruma::{
    MilliSecondsSinceUnixEpoch, OwnedEventId, OwnedRoomId, OwnedUserId, RoomId, UserId,
};
use serde_json::Value;
use spjallapp_model::{ChatId, Millis, Past, PastCall, Went};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

const CALLED: &str = "org.matrix.msc4075.rtc.notification";
const THERE: &str = "org.matrix.msc4143.rtc.member";
const DECLINED: &str = "org.matrix.msc4310.rtc.decline";
/// The one call a chat has, see `spjallapp-meet`.
const SLOT: &str = "m.call#room";
/// How long it rings at most.
const RINGS: Millis = 120_000;
/// Whoever is in a call says so again before this is over. Whoever does not is no longer there, also if
/// they never said that they left.
const STAYS: Millis = 3_600_000;
/// Joining and calling are said by two messages, one right after the other.
const NEAR: Millis = 10_000;
/// How many are listed.
const MOST: usize = 300;
/// Until when I have looked at the list, on this disk.
const SEEN: &str = "calls.seen";

pub type Calls = HashMap<OwnedRoomId, Vec<PastCall>>;

/// One thing that was said about a call.
#[derive(Clone, Debug)]
struct Told {
    event: OwnedEventId,
    from: OwnedUserId,
    at: Millis,
    what: What,
}

#[derive(Clone, Debug)]
enum What {
    Calls { for_me: bool, lasts: Millis },
    There { which: String, joined: bool },
    Declined { call: String },
}

fn now() -> Millis {
    MilliSecondsSinceUnixEpoch::now().get().into()
}

fn read(event: &TimelineEvent, me: &UserId) -> Option<Told> {
    // Anybody, the server too, can say what is not encrypted.
    event.encryption_info()?;
    let raw = event.raw();
    let field = |name| raw.get_field::<Value>(name).ok().flatten();
    let kind: String = raw.get_field("type").ok()??;
    let content = field("content")?;
    let what = match &*kind {
        CALLED => {
            // One that was taken back has nothing but its key.
            if content["slot_id"] != SLOT {
                return None;
            }
            let mentions = &content["m.mentions"];
            let named = mentions["user_ids"]
                .as_array()
                .is_some_and(|who| who.iter().any(|id| *id == *me.as_str()));
            What::Calls {
                for_me: mentions["room"] == true || named,
                lasts: content["lifetime"].as_u64()?.min(RINGS),
            }
        }
        THERE => {
            if content["slot_id"] != SLOT {
                return None;
            }
            What::There {
                which: content["member"]["id"].as_str()?.to_owned(),
                joined: content["member"]["membership"] == "join",
            }
        }
        DECLINED => {
            What::Declined { call: content["m.relates_to"]["event_id"].as_str()?.to_owned() }
        }
        _ => return None,
    };
    Some(Told {
        event: event.event_id()?.to_owned(),
        from: raw.get_field("sender").ok()??,
        at: raw.get_field("origin_server_ts").ok()??,
        what,
    })
}

/// How long somebody was in the call, once.
#[derive(Debug)]
struct Stay {
    who: OwnedUserId,
    from: Millis,
    to: Millis,
    /// They have not left.
    open: bool,
    /// Until when that is believed.
    believed: Millis,
}

fn stays(all: &[Told], now: Millis) -> Vec<Stay> {
    let mut stays = Vec::<Stay>::new();
    let mut at = HashMap::<(&UserId, &str), usize>::new();
    for told in all {
        let What::There { which, joined } = &told.what else { continue };
        let key = (&*told.from, &**which);
        match (at.get(&key).copied(), joined) {
            (Some(stay), joined) if stays[stay].open => {
                stays[stay].to = told.at;
                stays[stay].open = *joined;
            }
            (_, true) => {
                at.insert(key, stays.len());
                stays.push(Stay {
                    who: told.from.clone(),
                    from: told.at,
                    to: told.at,
                    open: true,
                    believed: 0,
                });
            }
            _ => {}
        }
    }
    for stay in stays.iter_mut().filter(|stay| stay.open) {
        stay.believed = stay.to + STAYS;
        stay.open = now < stay.believed;
        if stay.open {
            stay.to = now;
        }
    }
    stays
}

/// How long all of these are, without counting anything twice.
fn length(spans: &mut [(Millis, Millis)]) -> Millis {
    spans.sort_unstable();
    let (mut all, mut upto) = (0, 0);
    for (from, to) in spans {
        all += to.saturating_sub(upto.max(*from));
        upto = upto.max(*to);
    }
    all
}

/// What became of every call, oldest first. With when to look again, if one may still end otherwise.
fn went(mut all: Vec<Told>, me: &UserId, now: Millis) -> (Vec<(Told, Went)>, Option<Millis>) {
    all.sort_by_key(|told| told.at);
    let stays = stays(&all, now);
    let declined: HashSet<_> = all
        .iter()
        .filter(|told| told.from == me)
        .filter_map(|told| match &told.what {
            What::Declined { call } => Some(call.as_str()),
            _ => None,
        })
        .collect();
    let mut again = None;
    let mut calls = Vec::new();
    for told in &all {
        let What::Calls { for_me, lasts } = told.what else { continue };
        let mine = told.from == me;
        let during = |stay: &&Stay| stay.from <= told.at + NEAR && stay.to + NEAR >= told.at;
        // Whoever calls again right away was there shortly before as well.
        let away =
            |stay: &&Stay| stay.from.saturating_sub(told.at).max(told.at.saturating_sub(stay.to));
        let caller = stays.iter().filter(during).filter(|stay| stay.who == told.from);
        let caller = caller.min_by_key(away);
        let rings_until = told.at + lasts;
        // It is over when everybody who met there has left.
        let mut over = caller.map_or(rings_until, |stay| stay.to);
        let mut open = caller.is_some_and(|stay| stay.open);
        for stay in &stays {
            if stay.from <= over && stay.to >= told.at {
                over = over.max(stay.to);
                open |= stay.open;
            }
        }
        let met = |stay: &&Stay| stay.from <= over && stay.to >= told.at;
        let i_was = stays.iter().filter(met).filter(|stay| stay.who == me);
        let they_were = || stays.iter().filter(met).filter(|stay| stay.who != me);
        let mut together: Vec<_> = i_was
            .flat_map(|i| they_were().map(move |they| (i.from.max(they.from), i.to.min(they.to))))
            .map(|(from, to)| (from.max(told.at), to))
            .filter(|(from, to)| from <= to)
            .collect();
        let talked = (!together.is_empty()).then(|| length(&mut together));
        let waits = now < rings_until && caller.is_none_or(|stay| stay.open);
        let how = match talked {
            Some(length) => Went::Talked((!open).then_some(length)),
            None if mine && waits => Went::Rings,
            None if mine => Went::Unanswered,
            None if declined.contains(told.event.as_str()) => Went::Declined,
            None if !for_me => Went::Others,
            None if waits => Went::Rings,
            None => Went::Missed,
        };
        let ends = match how {
            Went::Rings => Some(rings_until),
            // Somebody may have gone without a word.
            Went::Talked(None) => {
                stays.iter().filter(|stay| stay.open).map(|stay| stay.believed).min()
            }
            _ => None,
        };
        again = again.into_iter().chain(ends).min();
        calls.push((told.clone(), how));
    }
    (calls, again)
}

/// Keeps the list as it is now, for as long as the house stands.
pub async fn watch(house: Arc<House>) {
    let Some(cache) = house.client.event_cache() else { return };
    let mut news = cache.subscribe_to_room_generic_updates();
    // Before the first one comes, or it would be no news either.
    if let Err(error) = house.calls_seen_until().await {
        log::warn!("which calls were seen: {error:#}");
    }
    let mut stale: HashSet<_> =
        house.client.joined_rooms().iter().map(|room| room.room_id().to_owned()).collect();
    let mut again = HashMap::<OwnedRoomId, Millis>::new();
    loop {
        for id in stale.drain() {
            match house.look_for_calls(&id).await {
                Ok(Some(at)) => drop(again.insert(id, at)),
                Ok(None) => drop(again.remove(&id)),
                Err(error) => log::warn!("the calls in a chat: {error:#}"),
            }
        }
        let next = again.values().min().map(|at| at.saturating_sub(now()) + 500);
        tokio::select! {
            new = news.recv() => match new {
                Ok(new) => drop(stale.insert(new.room_id)),
                Err(RecvError::Lagged(_)) => {
                    stale.extend(house.client.joined_rooms().iter().map(|room| room.room_id().to_owned()));
                }
                Err(RecvError::Closed) => return,
            },
            () = tokio::time::sleep(Duration::from_millis(next.unwrap_or_default())), if next.is_some() => {
                let now = now();
                stale.extend(again.iter().filter(|(_, at)| **at <= now).map(|(id, _)| id.clone()));
            }
        }
        // They come in bursts.
        tokio::time::sleep(Duration::from_millis(100)).await;
        while let Ok(new) = news.try_recv() {
            stale.insert(new.room_id);
        }
    }
}

impl House {
    /// With when to look again.
    async fn look_for_calls(&self, id: &RoomId) -> Result<Option<Millis>> {
        let me = self.client.user_id().map(ToOwned::to_owned);
        let (Some(room), Some(me)) = (self.client.get_room(id), me) else { return Ok(None) };
        let mut all = Vec::new();
        for kind in [CALLED, THERE, DECLINED] {
            let events = self.kept_events(id, kind).await?;
            all.extend(events.iter().filter_map(|event| read(event, &me)));
            if kind == CALLED && all.is_empty() {
                break;
            }
        }
        let (went, again) = went(all, &me, now());
        let mut calls = Vec::with_capacity(went.len());
        for (told, how) in went {
            calls.push(PastCall {
                chat: ChatId::from(id.as_str()),
                event: told.event.as_str().into(),
                from: crate::search::name(&room, &told.from).await,
                mine: told.from == me,
                at: told.at,
                how,
            });
        }
        let changed = {
            let mut kept = self.calls.lock().unwrap();
            let changed = kept.get(id).map_or(!calls.is_empty(), |before| *before != calls);
            if changed {
                kept.insert(id.to_owned(), calls);
            }
            changed
        };
        if changed {
            self.show_calls().await;
            self.new_calls.notify_one();
            if let Ok(here) = self.here().await
                && here.room().room_id() == id
            {
                here.look_again();
            }
        }
        Ok(again)
    }

    /// What this device keeps of a chat, of one kind.
    pub async fn kept_events(&self, id: &RoomId, kind: &str) -> Result<Vec<TimelineEvent>> {
        let store = self.client.event_cache_store().lock().await?;
        let store = match &store {
            matrix_sdk_base::event_cache::store::EventCacheStoreLockState::Clean(store)
            | matrix_sdk_base::event_cache::store::EventCacheStoreLockState::Dirty(store) => store,
        };
        Ok(store.get_room_events(id, Some(kind), None).await?)
    }

    /// Until when I have looked at the list. Calls that were missed before this device was mine are no
    /// news.
    async fn calls_seen_until(&self) -> Result<Millis> {
        if let Some(seen) = self.get::<Millis>(SEEN).await? {
            return Ok(seen);
        }
        let now = now();
        self.put(SEEN, &now).await?;
        Ok(now)
    }

    async fn show_calls(&self) {
        let seen = match self.calls_seen_until().await {
            Ok(seen) => seen,
            Err(error) => return log::warn!("which calls were seen: {error:#}"),
        };
        let there = |id: &OwnedRoomId| {
            self.client
                .get_room(id)
                .is_some_and(|room| room.state() == matrix_sdk::RoomState::Joined)
        };
        let mut calls: Vec<_> = {
            let mut kept = self.calls.lock().unwrap();
            kept.retain(|id, _| there(id));
            kept.values().flatten().cloned().collect()
        };
        calls.sort_by_key(|call| std::cmp::Reverse(call.at));
        calls.truncate(MOST);
        let missed =
            calls.iter().filter(|call| call.how == Went::Missed && call.at > seen).count() as u32;
        self.desk.change(|view| view.calls = Arc::new(Past { calls, missed }));
    }

    pub async fn calls_seen(&self) -> Result<()> {
        // By the clock of the server, which may be ahead of ours.
        let newest = self.desk.view.lock().unwrap().calls.calls.first().map(|call| call.at);
        self.put(SEEN, &newest.unwrap_or_default().max(now())).await?;
        self.show_calls().await;
        Ok(())
    }

    /// The newest call in a chat, for the list of chats.
    pub fn last_call(&self, room: &Room) -> Option<PastCall> {
        self.calls.lock().unwrap().get(room.room_id())?.last().cloned()
    }
}

/// One line about it, for the list of chats.
pub fn in_short(call: &PastCall) -> Arc<str> {
    words::call(call.how, call.mine)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "@me:x";
    const ANNA: &str = "@anna:x";
    const BJORN: &str = "@bjorn:x";

    fn told(from: &str, at: Millis, what: What) -> Told {
        let event = OwnedEventId::try_from(format!("${from}{at}").replace([':', '@'], "")).unwrap();
        Told { event, from: from.try_into().unwrap(), at, what }
    }

    fn calls(from: &str, at: Millis) -> Told {
        told(from, at, What::Calls { for_me: true, lasts: 30_000 })
    }

    fn there(from: &str, at: Millis, joined: bool) -> Told {
        told(from, at, What::There { which: from.into(), joined })
    }

    fn one(all: Vec<Told>, now: Millis) -> Went {
        let (calls, again) = went(all, ME.try_into().unwrap(), now);
        assert_eq!(calls.len(), 1);
        assert_eq!(again.is_some(), matches!(calls[0].1, Went::Rings | Went::Talked(None)));
        calls[0].1
    }

    #[test]
    fn a_call_that_nobody_took_was_missed() {
        let all = vec![there(ANNA, 900, true), calls(ANNA, 1000), there(ANNA, 20_000, false)];
        assert_eq!(one(all[..2].to_vec(), 5_000), Went::Rings);
        assert_eq!(one(all[..2].to_vec(), 40_000), Went::Missed, "she still waits");
        assert_eq!(one(all, 21_000), Went::Missed, "she gave up");
        assert_eq!(one(vec![calls(ANNA, 1000)], 40_000), Went::Missed, "nothing else is known");
    }

    #[test]
    fn a_call_says_how_long_it_was() {
        let mut all = vec![there(ANNA, 900, true), calls(ANNA, 1000), there(ME, 6_000, true)];
        assert_eq!(one(all.clone(), 9_000), Went::Talked(None));
        all.extend([there(ANNA, 66_000, false), there(ME, 67_000, false)]);
        assert_eq!(one(all, 90_000), Went::Talked(Some(60_000)));
    }

    #[test]
    fn whoever_calls_again_right_away_is_there_again() {
        let all = vec![
            there(ANNA, 900, true),
            calls(ANNA, 1000),
            there(ANNA, 20_000, false),
            told(ANNA, 24_000, What::There { which: "again".into(), joined: true }),
            calls(ANNA, 24_100),
        ];
        let (calls, again) = went(all, ME.try_into().unwrap(), 25_000);
        assert_eq!([calls[0].1, calls[1].1], [Went::Missed, Went::Rings]);
        assert_eq!(again, Some(54_100));
    }

    #[test]
    fn being_away_in_between_is_no_part_of_a_call() {
        let mut all = vec![there(ANNA, 900, true), calls(ANNA, 1000)];
        for (at, joined) in [(5_000, true), (10_000, false), (25_000, true), (30_000, false)] {
            all.push(told(ME, at, What::There { which: at.div_ceil(20_000).to_string(), joined }));
        }
        all.push(there(ANNA, 40_000, false));
        assert_eq!(one(all, 90_000), Went::Talked(Some(10_000)));
    }

    #[test]
    fn whoever_never_said_that_they_left_is_gone_after_an_hour() {
        let all = vec![
            there(ANNA, 900, true),
            calls(ANNA, 1000),
            there(ME, 6_000, true),
            there(ME, 1_806_000, true),
            there(ANNA, 1_801_000, true),
        ];
        assert_eq!(one(all.clone(), 2_000_000), Went::Talked(None));
        assert_eq!(one(all, 9_000_000), Went::Talked(Some(1_795_000)));
    }

    #[test]
    fn my_own_calls_and_those_i_did_not_want() {
        let mine = vec![there(ME, 900, true), calls(ME, 1000), there(ME, 40_000, false)];
        assert_eq!(one(mine[..2].to_vec(), 5_000), Went::Rings);
        assert_eq!(one(mine, 50_000), Went::Unanswered);
        let call = calls(ANNA, 1000);
        let no = told(ME, 2000, What::Declined { call: call.event.to_string() });
        assert_eq!(one(vec![there(ANNA, 900, true), call, no], 5_000), Went::Declined);
    }

    #[test]
    fn in_a_group_others_may_talk_without_me() {
        let mut all = vec![there(ANNA, 900, true), calls(ANNA, 1000), there(BJORN, 3_000, true)];
        all.extend([there(ANNA, 9_000, false), there(BJORN, 90_000, false)]);
        assert_eq!(one(all.clone(), 100_000), Went::Missed);
        // I came when she had left, and he was still there.
        all.extend([there(ME, 50_000, true), there(ME, 95_000, false)]);
        assert_eq!(one(all, 100_000), Went::Talked(Some(40_000)));
        let others = told(ANNA, 1000, What::Calls { for_me: false, lasts: 30_000 });
        assert_eq!(one(vec![others], 5_000), Went::Others);
    }

    #[test]
    fn one_call_after_another() {
        let all = vec![
            there(ANNA, 900, true),
            calls(ANNA, 1000),
            there(ANNA, 20_000, false),
            there(ANNA, 60_000, true),
            calls(ANNA, 60_100),
            there(ME, 65_000, true),
            there(ME, 70_000, false),
            there(ANNA, 71_000, false),
        ];
        let (calls, _) = went(all, ME.try_into().unwrap(), 100_000);
        let calls: Vec<_> = calls.into_iter().map(|(_, how)| how).collect();
        assert_eq!(calls, [Went::Missed, Went::Talked(Some(5_000))]);
    }
}
