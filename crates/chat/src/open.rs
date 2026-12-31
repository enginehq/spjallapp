//! The chat that is open: its lines, who is in it and who is writing.

use crate::account::House;
use crate::lines::{Made, Maker};
use crate::list;
use crate::people::ADMIN;
use anyhow::{Context, Result, ensure};
use futures_util::{StreamExt, pin_mut};
use matrix_sdk::event_cache::PaginationStatus;
use matrix_sdk::room::RoomMember;
use matrix_sdk::ruma::api::client::receipt::create_receipt::v3::ReceiptType;
use matrix_sdk::ruma::events::StateEventType;
use matrix_sdk::ruma::events::room::member::{MembershipState, SyncRoomMemberEvent};
use matrix_sdk::ruma::events::room::power_levels::UserPowerLevel;
use matrix_sdk::ruma::{EventId, OwnedEventId, OwnedUserId, RoomId, UserId};
use matrix_sdk::{Room, RoomMemberships, RoomState};
use matrix_sdk_base::crypto::IdentityState;
use matrix_sdk_base::crypto::types::events::UtdCause;
use matrix_sdk_ui::eyeball_im::Vector;
use matrix_sdk_ui::timeline::{
    EncryptedMessage, EventTimelineItem, RoomExt, Timeline, TimelineDetails, TimelineItem,
    TimelineReadReceiptTracking,
};
use spjallapp_model::{ChatId, Kind, LineId, May, Member, Older, OpenChat, Person, Trust, What};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinSet;

/// How many messages are loaded at a time.
const PAGE: u16 = 40;
/// How many pinned messages are shown: the last ones.
const PINS: usize = 50;

pub struct Open {
    work: Arc<Work>,
    /// Ends the work for this chat when another one is opened.
    _running: JoinSet<()>,
}

impl Drop for Open {
    fn drop(&mut self) {
        // Work that is still at it must not bring the chat back.
        self.work.shown.lock().unwrap().stage = Stage::Closed;
        self.work.house.desk.change(|view| view.open = None);
    }
}

/// A chat that was open when somebody asked for something. It happens there, whatever is open by the
/// time it is done.
#[derive(Clone)]
pub struct Here(Arc<Work>);

impl Here {
    pub fn house(&self) -> &Arc<House> {
        &self.0.house
    }

    pub fn room(&self) -> &Room {
        &self.0.room
    }

    pub fn timeline(&self) -> &Timeline {
        &self.0.timeline
    }

    pub fn me(&self) -> &UserId {
        self.0.room.own_user_id()
    }

    /// Whether the first message is loaded.
    pub fn is_whole(&self) -> bool {
        self.0.shown.lock().unwrap().chat.older == Older::Beginning
    }

    pub fn members(&self) -> Vec<Member> {
        self.0.shown.lock().unwrap().chat.members.clone()
    }

    /// Says which message is to be shown as soon as it has a line.
    pub fn show(&self, message: OwnedEventId) {
        *self.0.wanted.lock().unwrap() = Some(message);
        self.0.new_wanted.notify_one();
    }

    /// How many lines there are, and whether this message has one of them. The timeline itself may
    /// know more than it has given out.
    pub fn has(&self, message: &EventId) -> (usize, bool) {
        let items = self.0.items.lock().unwrap();
        let is = |item: &Arc<TimelineItem>| {
            item.as_event().and_then(EventTimelineItem::event_id) == Some(message)
        };
        (items.len(), items.iter().rev().any(is))
    }

    /// The message on a line, or the one with this name.
    pub async fn find(&self, line: &LineId) -> Result<EventTimelineItem> {
        const GONE: &str = "that message is not there any more";
        let Some(name) = named(line) else {
            let items = self.0.items.lock().unwrap();
            let found = items.iter().find(|item| item.unique_id().0 == *line.0);
            return found.and_then(|item| item.as_event().cloned()).context(GONE);
        };
        let mut all = false;
        loop {
            if let Some(event) = self.timeline().item_by_event_id(&name).await {
                return Ok(event);
            }
            // It may be further back than what is loaded since the chat was opened.
            ensure!(!all, GONE);
            all = self.timeline().paginate_backwards(PAGE).await?;
        }
    }

    /// After the app was closed the server may first give what is here already. Nobody asks for
    /// that again, so this goes on until there is something else.
    pub async fn older(&self) -> Result<()> {
        let before = self.timeline().items().await.len();
        for _ in 0..5 {
            let all = self.timeline().paginate_backwards(PAGE).await?;
            if all || self.timeline().items().await.len() > before {
                break;
            }
        }
        Ok(())
    }

    /// Everything up to this line has been on the screen.
    pub async fn seen(&self, line: &LineId) -> Result<()> {
        let event = {
            let items = self.0.items.lock().unwrap();
            let is = |item: &Arc<TimelineItem>| item.unique_id().0 == *line.0;
            // The line may have gone since. Whoever looks says so again then.
            let Some(at) = items.iter().position(is) else { return Ok(()) };
            // Also what comes after it and is no message.
            let said = |item: &Arc<TimelineItem>| {
                item.as_event().is_some_and(|event| event.content().as_msglike().is_some())
            };
            let seen = items.iter().enumerate().take_while(|(i, item)| *i <= at || !said(item));
            seen.filter_map(|(_, item)| Some(item.as_event()?.event_id()?.to_owned())).last()
        };
        // Not `mark_as_read`: that would take one that comes at this moment for seen.
        if let Some(event) = event {
            // My other devices and the server hear of it all the same.
            let kind = match self.house().quiet.load(Ordering::Relaxed) {
                true => ReceiptType::ReadPrivate,
                false => ReceiptType::Read,
            };
            self.timeline().send_single_receipt(kind, event).await?;
        }
        Ok(())
    }

    /// Makes every line again.
    pub fn look_again(&self) {
        self.0.new_people.notify_one();
    }

    /// Somebody has received more than before.
    pub fn received(&self) {
        self.0.new_received.notify_one();
    }

    pub async fn typing(&self, typing: bool) -> Result<()> {
        // Nobody needs to hear that this did not work.
        if let Err(error) = self.room().typing_notice(typing).await {
            log::debug!("typing: {error}");
        }
        Ok(())
    }
}

/// A message can be asked for by its line or by what the server calls it.
pub fn named(line: &LineId) -> Option<OwnedEventId> {
    line.lasts().then(|| EventId::parse(&*line.0).ok()).flatten()
}

/// What the work for an open chat shares.
struct Work {
    house: Arc<House>,
    room: Room,
    timeline: Arc<Timeline>,
    /// What I had read when it was opened.
    read: Option<OwnedEventId>,
    items: Mutex<Vector<Arc<TimelineItem>>>,
    shown: Mutex<Shown>,
    people: Mutex<HashMap<OwnedUserId, Person>>,
    changed: Mutex<HashSet<OwnedUserId>>,
    /// Who came and went since the chat was opened. The SDK can put an older
    /// list of members over this.
    moves: Mutex<HashMap<OwnedUserId, MembershipState>>,
    /// The names or pictures of people are not what they were, so every line
    /// has to be made again.
    new_people: Notify,
    new_received: Notify,
    /// The message that somebody wants to see.
    wanted: Mutex<Option<OwnedEventId>>,
    new_wanted: Notify,
    /// There is a locked message that was not there before.
    new_locked: Notify,
    /// There may be more to show than is there.
    emptied: Notify,
    showing: tokio::sync::Mutex<()>,
    /// What is pinned, and what is in it as far as that is known.
    pins: Mutex<Vec<OwnedEventId>>,
}

/// Others than me, each once.
#[derive(Default)]
struct Others {
    known: HashSet<OwnedUserId>,
    all: Arc<Vec<Person>>,
}

impl Others {
    fn add(&mut self, id: &UserId, maker: &Maker) {
        if id != maker.me && !self.known.contains(id) {
            self.known.insert(id.to_owned());
            Arc::make_mut(&mut self.all).push(maker.person(id));
        }
    }
}

/// The chat as it is in the view.
struct Shown {
    chat: Arc<OpenChat>,
    stage: Stage,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// Too little is known yet.
    Hidden,
    Open,
    Closed,
}

impl House {
    /// Nothing when somebody has gone elsewhere since `turn`.
    pub async fn open_chat(self: &Arc<Self>, id: &ChatId, turn: u64) -> Result<Option<Here>> {
        let room_id = RoomId::parse(&*id.0)?;
        let room = self.client.get_room(&room_id).context("no such chat")?;
        {
            let mut open = self.open.lock().await;
            if !self.went.is(turn) {
                return Ok(None);
            }
            if let Some(open) = &*open
                && open.work.room.room_id() == room_id
            {
                return Ok(Some(Here(open.work.clone())));
            }
            self.leave_open(&mut open);
            *self.near.lock().unwrap() = Some(room_id.clone());
            self.sync.room_list_service().set_room_subscriptions(&[&room_id]).await;
        }
        let timeline = Arc::new(
            room.timeline_builder()
                // Otherwise the lines of every chat would have the same numbers.
                .with_internal_id_prefix(format!("{turn}-"))
                .track_read_marker_and_receipts(TimelineReadReceiptTracking::MessageLikeEvents)
                .build()
                .await?,
        );
        let me = room.own_user_id();
        let read = match timeline.latest_user_read_receipt_timeline_event_id(me).await {
            Some(read) => Some(read),
            // Further back than what is loaded.
            None => timeline.latest_user_read_receipt(me).await.map(|(read, _)| read),
        };
        let draft = room.load_composer_draft(None).await.unwrap_or_else(|error| {
            log::warn!("what was being written: {error}");
            None
        });
        let shared = Arc::new(Work {
            house: self.clone(),
            shown: Mutex::new(Shown {
                chat: Arc::new(OpenChat {
                    id: id.clone(),
                    name: "".into(),
                    picture: None,
                    about: "".into(),
                    pins: Arc::default(),
                    kind: Kind::Group,
                    encrypted: false,
                    members: vec![],
                    lines: Arc::default(),
                    older: Older::default(),
                    unread: None,
                    reached: None,
                    typing: vec![],
                    call: None,
                    may: May::default(),
                    draft: draft.map(|draft| draft.plain_text.into()).unwrap_or_default(),
                }),
                stage: Stage::Hidden,
            }),
            room,
            timeline,
            read,
            items: Mutex::default(),
            people: Mutex::default(),
            changed: Mutex::default(),
            moves: Mutex::default(),
            new_people: Notify::new(),
            new_received: Notify::new(),
            wanted: Mutex::default(),
            new_wanted: Notify::new(),
            new_locked: Notify::new(),
            emptied: Notify::new(),
            showing: tokio::sync::Mutex::default(),
            pins: Mutex::default(),
        });
        // Whoever is known already, so that the first lines have names.
        shared.look_at_people(false).await;
        let mut open = self.open.lock().await;
        if !self.went.is(turn) {
            return Ok(None);
        }
        let mut running = JoinSet::new();
        running.spawn(shared.clone().watch_lines());
        running.spawn(shared.clone().watch_past());
        running.spawn(shared.clone().watch_emptied());
        running.spawn(shared.clone().watch_people());
        running.spawn(shared.clone().watch_identities());
        running.spawn(shared.clone().watch_typing());
        running.spawn(shared.clone().watch_locked());
        *open = Some(Open { work: shared.clone(), _running: running });
        drop(open);
        // Last: whoever sees it may ask for something right away.
        shared.show().await;
        Ok(Some(Here(shared)))
    }

    /// Closes this chat, if it is the open one.
    pub async fn close_if(&self, id: &RoomId) {
        let is_open = {
            let open = self.open.lock().await;
            open.as_ref().is_some_and(|open| open.work.room.room_id() == id)
        };
        if is_open {
            self.close_chat().await;
        }
    }

    pub async fn close_chat(&self) {
        self.leave_open(&mut *self.open.lock().await);
    }

    fn leave_open(&self, open: &mut Option<Open>) {
        if let Some(open) = open.take() {
            *self.before.lock().unwrap() = Some(Here(open.work.clone()));
        }
    }

    /// This chat, if it is the open one or was until just now: whoever asks may not have seen yet
    /// that another one is open.
    pub async fn here_in(&self, id: &ChatId) -> Result<Here> {
        let is = |here: &Here| *here.room().room_id() == *id.0;
        if let Ok(here) = self.here().await
            && is(&here)
        {
            return Ok(here);
        }
        let before = self.before.lock().unwrap().clone();
        before.filter(is).context("that chat is not open any more")
    }

    /// The open chat, without keeping it from being closed.
    pub async fn here(&self) -> Result<Here> {
        let open = self.open.lock().await;
        let open = open.as_ref().context("no chat is open")?;
        Ok(Here(open.work.clone()))
    }
}

/// Whether anything is there that the server has. What is only on its way stays when the SDK forgets
/// the rest.
fn is_there(items: &matrix_sdk_ui::eyeball_im::Vector<Arc<TimelineItem>>) -> bool {
    items.iter().any(|item| item.as_event().is_some_and(|event| event.event_id().is_some()))
}

impl Work {
    /// Puts the chat in the view, or renews all of it but the lines.
    async fn show(self: &Arc<Self>) {
        // One at a time: the one that looked first must not write last.
        let _turn = self.showing.lock().await;
        let room = &self.room;
        let members = room.members_no_sync(RoomMemberships::empty()).await.unwrap_or_default();
        let name = list::name(room).await.0;
        let picture = list::picture(&self.house, room).await;
        let kind = list::kind(room).await;
        let encrypted =
            room.latest_encryption_state().await.is_ok_and(|state| state.is_encrypted());
        let members = self.members(&members).await;
        let may = may(room).await;
        let about = room.topic().unwrap_or_default();
        self.look_at_pins(false);
        {
            let mut shown = self.shown.lock().unwrap();
            if shown.stage == Stage::Hidden {
                shown.stage = Stage::Open;
            }
        }
        self.change(|open| {
            open.name = name;
            open.picture = picture;
            open.about = about.as_str().into();
            open.kind = kind;
            open.encrypted = encrypted;
            open.members = members;
            open.may = may;
        });
    }

    /// Finds out what the pinned messages say, when others are pinned than before or one was changed.
    fn look_at_pins(self: &Arc<Self>, changed: bool) {
        let pins = self.room.pinned_event_ids().unwrap_or_default();
        {
            let mut known = self.pins.lock().unwrap();
            if !changed && *known == pins {
                return;
            }
            known.clone_from(&pins);
        }
        self.new_people.notify_one();
        let work = self.clone();
        self.house.run(async move {
            let mut hits = Vec::with_capacity(pins.len());
            for message in pins.iter().rev().take(PINS) {
                hits.extend(work.house.look_up(work.room.room_id(), message).await);
            }
            if *work.pins.lock().unwrap() == pins {
                work.change(|open| open.pins = Arc::new(hits));
            }
        });
    }

    async fn members(&self, members: &[RoomMember]) -> Vec<Member> {
        let encryption = self.house.client.encryption();
        let changed = self.changed.lock().unwrap().clone();
        let moves = self.moves.lock().unwrap().clone();
        let levels = self.room.power_levels().await.ok();
        let me = self.room.own_user_id();
        let is_admin = |member: &RoomMember| match member.power_level() {
            UserPowerLevel::Infinite => true,
            UserPowerLevel::Int(level) => i64::from(level) >= i64::from(ADMIN),
            _ => false,
        };
        let others = members.iter().any(|member| {
            member.user_id() != me
                && *member.membership() == MembershipState::Join
                && is_admin(member)
        });
        let mut all = Vec::with_capacity(members.len());
        for member in members {
            let invited = match moves.get(member.user_id()).unwrap_or(member.membership()) {
                MembershipState::Join => false,
                MembershipState::Invite => true,
                _ => continue,
            };
            let identity = encryption.get_user_identity(member.user_id()).await;
            let trust = match identity {
                _ if changed.contains(member.user_id()) => Trust::Changed,
                Ok(Some(who)) if who.has_verification_violation() => Trust::Changed,
                Ok(Some(who)) if who.is_verified() => Trust::Checked,
                _ => Trust::Unchecked,
            };
            all.push(Member {
                person: self.person(member),
                invited,
                admin: is_admin(member),
                // Somebody has to be left who can.
                may_admin: (member.user_id() != me || others && is_admin(member))
                    && levels.as_ref().is_some_and(|levels| {
                        levels.user_can_change_user_power_level(me, member.user_id())
                    }),
                trust,
            });
        }
        all.sort_by_cached_key(|member| (member.invited, member.person.name.to_lowercase()));
        all
    }

    fn person(&self, member: &RoomMember) -> Person {
        Person {
            id: member.user_id().as_str().into(),
            name: member.name().into(),
            picture: member.avatar_url().map(|uri| self.house.files.plain(uri.to_owned())),
        }
    }

    /// Learns who is and was here. `fresh` asks the server when it has not
    /// been asked yet.
    async fn look_at_people(&self, fresh: bool) {
        let members = if fresh {
            self.room.members(RoomMemberships::empty()).await
        } else {
            self.room.members_no_sync(RoomMemberships::empty()).await
        };
        let members = match members {
            Ok(members) => members,
            Err(error) => return log::warn!("the members of a chat: {error}"),
        };
        let people = members
            .iter()
            .map(|member| (member.user_id().to_owned(), self.person(member)))
            .collect();
        let mut known = self.people.lock().unwrap();
        if *known != people {
            *known = people;
            drop(known);
            self.new_people.notify_one();
        }
    }

    async fn watch_lines(self: Arc<Self>) {
        let (items, changes) = self.timeline.subscribe().await;
        *self.items.lock().unwrap() = items;
        // Lines that did not change are not made again.
        let mut made = HashMap::new();
        let mut asked = HashSet::new();
        let mut locked = HashSet::new();
        self.make_lines(&mut made, &mut asked);
        self.new_locked.notify_one();
        pin_mut!(changes);
        loop {
            tokio::select! {
                changes = changes.next() => {
                    let Some(changes) = changes else { return };
                    if changes.iter().any(|change| self.is_of_pinned(change)) {
                        self.look_at_pins(true);
                    }
                    let mut items = self.items.lock().unwrap();
                    let before = is_there(&items);
                    for change in changes {
                        change.apply(&mut items);
                    }
                    // The SDK forgets every chat when somebody is blocked, or no longer.
                    if before && !is_there(&items) {
                        self.emptied.notify_one();
                    }
                }
                () = self.new_people.notified() => made.clear(),
                () = self.new_wanted.notified() => {}
                () = self.new_received.notified() => {}
            }
            self.make_lines(&mut made, &mut asked);
            let now = self.locked();
            if !now.is_subset(&locked) {
                self.new_locked.notify_one();
            }
            locked = now;
        }
    }

    fn is_of_pinned(
        &self,
        change: &matrix_sdk_ui::eyeball_im::VectorDiff<Arc<TimelineItem>>,
    ) -> bool {
        let matrix_sdk_ui::eyeball_im::VectorDiff::Set { value, .. } = change else { return false };
        let id = value.as_event().and_then(|event| event.event_id());
        id.is_some_and(|id| self.pins.lock().unwrap().iter().any(|pin| pin == id))
    }

    fn make_lines(
        self: &Arc<Self>,
        made: &mut HashMap<usize, Option<Made>>,
        asked: &mut HashSet<OwnedEventId>,
    ) {
        let items = self.items.lock().unwrap().clone();
        let people = self.people.lock().unwrap().clone();
        let me = self.room.own_user_id();
        let quiet = self.house.quiet.load(Ordering::Relaxed);
        let calls = self.house.calls.lock().unwrap().get(self.room.room_id()).cloned();
        let calls = calls.unwrap_or_default().into_iter().map(|call| (call.event.clone(), call));
        let stars = self.house.stars.lock().unwrap().clone();
        let pins = self.pins.lock().unwrap().clone();
        let maker = Maker {
            files: &self.house.files,
            me,
            people: &people,
            quiet,
            calls: &calls.collect(),
            starred: &|message| stars.has(self.room.room_id(), message),
            pinned: &pins,
        };
        let lines: HashMap<OwnedEventId, LineId> = items
            .iter()
            .filter_map(|item| {
                let event = item.as_event()?.event_id()?.to_owned();
                Some((event, LineId::from(item.unique_id().0.as_str())))
            })
            .collect();
        let mut kept = HashMap::with_capacity(items.len());
        for item in &items {
            let key = Arc::as_ptr(item).addr();
            let mut line = made.remove(&key).unwrap_or_else(|| maker.line(item));
            if let Some(line) = &mut line {
                if let What::Message(message) = &mut line.row.what
                    && let Some(quoted) = &line.answers
                {
                    let at = lines.get(quoted);
                    if message.reply.as_ref().is_some_and(|it| it.line.as_ref() != at)
                        && let Some(reply) = &mut Arc::make_mut(message).reply
                    {
                        reply.line = at.cloned();
                    }
                    self.fetch_quoted(item, asked);
                }
            }
            kept.insert(key, line);
        }
        // From the newest on: whoever has read that has read what came before it, and so has whoever
        // wrote it. Also where a line is that is not shown. It is the same with what was received.
        let heard = self.house.received.lock().unwrap().get(self.room.room_id()).cloned();
        let heard = heard.unwrap_or_default();
        let (mut read, mut received) = (Others::default(), Others::default());
        for item in items.iter().rev() {
            let Some(event) = item.as_event() else { continue };
            let from = event.sender();
            if !quiet {
                for id in event.read_receipts().keys().map(|id| &**id).chain([from]) {
                    read.add(id, &maker);
                    received.add(id, &maker);
                }
            }
            received.add(from, &maker);
            let at = event.timestamp().get().into();
            for (id, _) in heard.iter().filter(|(_, until)| **until >= at) {
                received.add(id, &maker);
            }
            if let Some(Some(line)) = kept.get_mut(&Arc::as_ptr(item).addr())
                && let What::Message(message) = &mut line.row.what
                && message.mine
                && (message.read != read.all || message.received != received.all)
            {
                let message = Arc::make_mut(message);
                (message.read, message.received) = (read.all.clone(), received.all.clone());
            }
        }
        let shown = |item: &Arc<TimelineItem>| kept.get(&Arc::as_ptr(item).addr())?.as_ref();
        let rows = items.iter().filter_map(|item| Some(shown(item)?.row.clone())).collect();
        let is_read = |item: &Arc<TimelineItem>| {
            let event = item.as_event().and_then(EventTimelineItem::event_id);
            event.is_some() && event == self.read.as_deref()
        };
        let unread = items.iter().position(is_read).and_then(|read| {
            items.iter().skip(read + 1).filter_map(shown).find_map(|line| match &line.row.what {
                What::Message(message) if !message.mine => Some(line.row.id.clone()),
                _ => None,
            })
        });
        *made = kept;
        let wanted = self.wanted.lock().unwrap().clone();
        let reached = wanted
            .and_then(|message| Some((message.as_str().into(), lines.get(&message)?.clone())));
        self.change(|open| {
            open.lines = Arc::new(rows);
            open.unread = unread;
            open.reached = reached;
        });
    }

    /// Gets the message that `item` answers, if it is not known. Once: a
    /// message that cannot be had would be asked for again and again.
    fn fetch_quoted(self: &Arc<Self>, item: &TimelineItem, asked: &mut HashSet<OwnedEventId>) {
        let Some(event) = item.as_event() else { return };
        let (Some(id), Some(reply)) = (event.event_id(), event.content().in_reply_to()) else {
            return;
        };
        if matches!(reply.event, TimelineDetails::Unavailable) && asked.insert(id.to_owned()) {
            let (work, id) = (self.clone(), id.to_owned());
            self.house.run(async move {
                if let Err(error) = work.timeline.fetch_details_for_event(&id).await {
                    log::debug!("a quoted message: {error}");
                }
            });
        }
    }

    /// Changes what is shown of this chat, and shows it. Until the first
    /// [`Work::show`] it is only noted.
    fn change(&self, change: impl FnOnce(&mut OpenChat)) {
        let mut shown = self.shown.lock().unwrap();
        change(Arc::make_mut(&mut shown.chat));
        if shown.stage == Stage::Open {
            self.house.desk.change(|view| view.open = Some(shown.chat.clone()));
        }
    }

    /// Gets the last lines of the chat. More than once if it was emptied meanwhile.
    async fn fill(&self) {
        for _ in 0..5 {
            match self.timeline.paginate_backwards(PAGE).await {
                Ok(true) => return,
                Ok(false) => {}
                Err(error) => log::debug!("the past of a chat: {error}"),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            if is_there(&self.items.lock().unwrap()) {
                return;
            }
        }
    }

    /// One at a time, and once more for what happens meanwhile.
    async fn watch_emptied(self: Arc<Self>) {
        loop {
            self.emptied.notified().await;
            self.fill().await;
        }
    }

    async fn watch_past(self: Arc<Self>) {
        let Some((mut now, changes)) = self.timeline.live_back_pagination_status().await else {
            return;
        };
        pin_mut!(changes);
        // What came with the sync may be only a line or two.
        if self.items.lock().unwrap().len() < usize::from(PAGE) {
            self.emptied.notify_one();
        }
        loop {
            let older = match now {
                PaginationStatus::Paginating => Older::Loading,
                PaginationStatus::Idle { hit_timeline_start: true } => Older::Beginning,
                PaginationStatus::Idle { .. } => Older::More,
            };
            self.change(|open| open.older = older);
            match changes.next().await {
                Some(next) => now = next,
                None => return,
            }
        }
    }

    async fn watch_people(self: Arc<Self>) {
        // Before looking, so that nothing is missed in between.
        let mut info = self.room.subscribe_info();
        // Somebody who joins does not always change the chat itself.
        let moved = Arc::new(Notify::new());
        let _moves = self.house.client.event_handler_drop_guard({
            let moved = moved.clone();
            let work = Arc::downgrade(&self);
            self.room.add_event_handler(async move |event: SyncRoomMemberEvent| {
                if let Some(work) = work.upgrade() {
                    work.moves
                        .lock()
                        .unwrap()
                        .insert(event.state_key().clone(), event.membership().clone());
                    moved.notify_one();
                }
            })
        });
        self.look_at_people(true).await;
        self.show().await;
        loop {
            tokio::select! {
                change = info.next() => if change.is_none() { return },
                () = moved.notified() => {}
            }
            if self.room.state() == RoomState::Left || self.room.state() == RoomState::Banned {
                // Somebody took me out of it.
                let house = self.house.clone();
                let gone = self.room.room_id().to_owned();
                self.house.run(async move { house.close_if(&gone).await });
                return;
            }
            self.look_at_people(false).await;
            self.show().await;
        }
    }

    async fn watch_identities(self: Arc<Self>) {
        let changes = match self.room.subscribe_to_identity_status_changes().await {
            Ok(changes) => changes,
            Err(error) => return log::warn!("the identities in a chat: {error}"),
        };
        pin_mut!(changes);
        while let Some(changes) = changes.next().await {
            {
                let mut changed = self.changed.lock().unwrap();
                for change in changes {
                    match change.changed_to {
                        IdentityState::PinViolation | IdentityState::VerificationViolation => {
                            changed.insert(change.user_id);
                        }
                        IdentityState::Verified | IdentityState::Pinned => {
                            changed.remove(&change.user_id);
                        }
                    }
                }
            }
            self.show().await;
        }
    }

    /// A key can come before it is known whose device sent it, or that its
    /// owner has confirmed it. The message is then not believed, and stays
    /// locked although nothing is missing. This asks again.
    async fn watch_locked(self: Arc<Self>) {
        loop {
            self.new_locked.notified().await;
            for wait in [1, 4, 15, 60] {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                let locked = self.locked();
                if locked.is_empty() {
                    break;
                }
                let encryption = self.house.client.encryption();
                for sender in self.doubted() {
                    if let Err(error) = encryption.request_user_identity(&sender).await {
                        log::debug!("the devices of a sender: {error}");
                    }
                }
                self.timeline.retry_decryption(locked).await;
            }
        }
    }

    /// Whose messages are locked because of the device they came from.
    fn doubted(&self) -> HashSet<OwnedUserId> {
        let items = self.items.lock().unwrap();
        let senders = items.iter().filter_map(|item| {
            let event = item.as_event()?;
            let cause = event.content().as_unable_to_decrypt()?.utd_cause()?;
            matches!(cause, UtdCause::UnknownDevice | UtdCause::UnsignedDevice)
                .then(|| event.sender().to_owned())
        });
        senders.collect()
    }

    /// The keys that locked messages need.
    fn locked(&self) -> HashSet<String> {
        let items = self.items.lock().unwrap();
        let sessions = items.iter().filter_map(|item| {
            match item.as_event()?.content().as_unable_to_decrypt()? {
                EncryptedMessage::MegolmV1AesSha2 { session_id, .. } => Some(session_id.clone()),
                _ => None,
            }
        });
        sessions.collect()
    }

    async fn watch_typing(self: Arc<Self>) {
        let (_guard, mut typing) = self.room.subscribe_to_typing_notifications();
        loop {
            let who = match typing.recv().await {
                Ok(who) => who,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            let names = {
                let people = self.people.lock().unwrap();
                who.iter()
                    .map(|id| {
                        people
                            .get(id)
                            .map_or_else(|| id.localpart().into(), |person| person.name.clone())
                    })
                    .collect()
            };
            self.change(|open| open.typing = names);
        }
    }
}

async fn may(room: &Room) -> May {
    let Ok(levels) = room.power_levels().await else {
        return May::default();
    };
    let me = room.own_user_id();
    May {
        invite: levels.user_can_invite(me),
        remove: levels.user_can_kick(me),
        rename: levels.user_can_send_state(me, StateEventType::RoomName),
        picture: levels.user_can_send_state(me, StateEventType::RoomAvatar),
        describe: levels.user_can_send_state(me, StateEventType::RoomTopic),
        pin: levels.user_can_send_state(me, StateEventType::RoomPinnedEvents),
    }
}
