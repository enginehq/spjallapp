//! Finding people, and who is in which chat.

use crate::account::House;
use crate::list;
use crate::open::Here;
use crate::words;
use anyhow::{Context, Result, ensure};
use matrix_sdk::ruma::api::client::membership::leave_room;
use matrix_sdk::ruma::api::client::room::Visibility;
use matrix_sdk::ruma::api::client::room::create_room::v3::{Request, RoomPreset};
use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::ruma::events::room::encryption::RoomEncryptionEventContent;
use matrix_sdk::ruma::events::room::history_visibility::{
    HistoryVisibility, RoomHistoryVisibilityEventContent,
};
use matrix_sdk::ruma::events::room::member::MembershipState;
use matrix_sdk::ruma::events::{AnyInitialStateEvent, InitialStateEvent};
use matrix_sdk::ruma::serde::Raw;
use matrix_sdk::ruma::{Int, OwnedUserId, RoomId, UserId};
use matrix_sdk::{Room, RoomMemberships, RoomState};
use spjallapp_model::{ChatId, Found, Kind, Person, PersonId, Stage};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast::error::RecvError;

/// Looks up the devices of people the first time they are seen in a chat. The SDK notes that it does
/// not know them, but asks only when the other half of its sync comes round, up to half a minute
/// later, and until then neither their messages nor their calls are believed.
pub async fn get_to_know(house: Arc<House>) {
    let mut updates = house.client.subscribe_to_all_room_updates();
    let encryption = house.client.encryption();
    let mut known = HashSet::<OwnedUserId>::new();
    // Those who have no identity yet, or could not be asked for: when to ask for them again, and how
    // long to wait after that.
    let mut again = HashMap::<OwnedUserId, (Instant, Duration)>::new();
    const FIRST: Duration = Duration::from_secs(20);
    const LONGEST: Duration = Duration::from_secs(20 * 60);
    loop {
        let next = again.values().map(|(at, _)| *at).min();
        let mut all = true;
        let rooms = tokio::select! {
            update = updates.recv() => match update {
                Ok(update) => {
                    all = false;
                    let joined = update.joined.into_keys();
                    joined.filter_map(|id| house.client.get_room(&id)).collect()
                }
                // Nobody knows which chats were missed.
                Err(RecvError::Lagged(_)) => house.client.joined_rooms(),
                Err(RecvError::Closed) => return,
            },
            () = until(next) => house.client.joined_rooms(),
        };
        let start = Instant::now();
        for room in rooms {
            if !room.encryption_state().is_encrypted() {
                continue;
            }
            for person in people_in(&room).await {
                let before = again.get(&person).copied();
                if known.contains(&person) || before.is_some_and(|(at, _)| at > Instant::now()) {
                    continue;
                }
                let look = async {
                    match encryption.get_user_identity(&person).await {
                        Ok(None) => encryption.request_user_identity(&person).await,
                        found => found.map_err(Into::into),
                    }
                };
                // The SDK would try for long when the server is away, and everybody else would wait.
                match tokio::time::timeout(Duration::from_secs(10), look).await {
                    Ok(Ok(Some(_))) => {
                        again.remove(&person);
                        known.insert(person);
                    }
                    answer => {
                        log::debug!("the devices of {person}: {answer:?}");
                        let wait = match (answer, before) {
                            // Some never make an identity.
                            (Ok(Ok(None)), Some((_, wait))) => (wait * 2).min(LONGEST),
                            _ => FIRST,
                        };
                        again.insert(person, (Instant::now() + wait, wait));
                    }
                }
            }
        }
        if all {
            // Whoever is in no chat any more was not come across, and is still due.
            again.retain(|_, (at, _)| *at > start);
        }
    }
}

async fn people_in(room: &Room) -> Vec<OwnedUserId> {
    let members = room.members_no_sync(RoomMemberships::ACTIVE).await;
    let members = members.unwrap_or_default();
    members.iter().map(|member| member.user_id().to_owned()).collect()
}

/// Never, when there is no time.
async fn until(time: Option<Instant>) {
    match time {
        Some(time) => tokio::time::sleep_until(time.into()).await,
        None => std::future::pending().await,
    }
}

impl House {
    fn room(&self, id: &ChatId) -> Result<Room> {
        self.client.get_room(&RoomId::parse(&*id.0)?).context("no such chat")
    }

    pub async fn find_people(&self, words: String, turn: u64) -> Result<()> {
        let wanted = words.trim();
        let mut people = Vec::new();
        if !wanted.is_empty() {
            let me = self.client.user_id();
            for user in self.client.search_users(wanted, 20).await?.results {
                if Some(&*user.user_id) != me {
                    people.push(Person {
                        id: user.user_id.as_str().into(),
                        name: user
                            .display_name
                            .map_or_else(|| user.user_id.localpart().into(), Into::into),
                        picture: user.avatar_url.map(|uri| self.files.plain(uri)),
                    });
                }
            }
            // The server's directory may leave people out, but whoever has
            // the whole id knows whom they mean.
            if let Some(id) = self.whole_id(wanted)
                && Some(&*id) != me
                && !people.iter().any(|person| *person.id.0 == *id.as_str())
                && let Ok(profile) = self.client.account().fetch_user_profile_of(&id).await
            {
                use matrix_sdk::ruma::profile::DisplayName;
                people.insert(
                    0,
                    Person {
                        id: id.as_str().into(),
                        name: profile
                            .get_static::<DisplayName>()
                            .ok()
                            .flatten()
                            .map_or_else(|| id.localpart().into(), Into::into),
                        picture: None,
                    },
                );
            }
        }
        self.desk.change(|view| {
            // Somebody else may be looked for by now.
            if self.people.is(turn) {
                view.found = Arc::new(Found { words: words.into(), people });
            }
        });
        Ok(())
    }

    /// "@anna:example.org", or "anna" on my own server.
    fn whole_id(&self, typed: &str) -> Option<OwnedUserId> {
        if typed.starts_with('@') && typed.contains(':') {
            return UserId::parse(typed).ok();
        }
        let server = self.client.user_id()?.server_name();
        UserId::parse(format!("@{}:{server}", typed.trim_start_matches('@').to_lowercase())).ok()
    }

    /// The private chat with somebody, as long as it is one: more people may have been added to it,
    /// or they may have left it.
    async fn private_with(&self, who: &UserId) -> Option<Room> {
        for room in self.client.get_dm_rooms(who) {
            let there = match room.get_member(who).await {
                Ok(Some(member)) => {
                    matches!(member.membership(), MembershipState::Join | MembershipState::Invite)
                }
                Ok(None) => false,
                // The server is away: better the old one than another one.
                Err(_) => true,
            };
            if there && list::kind(&room).await == Kind::Private {
                return Some(room);
            }
        }
        None
    }

    /// They may have asked me already.
    async fn asked_by(&self, who: &UserId) -> Option<Room> {
        for room in self.client.invited_rooms() {
            let by = room.invite_details().await.ok().and_then(|it| it.inviter);
            if by.is_some_and(|by| by.user_id() == who) && list::kind(&room).await == Kind::Private
            {
                return Some(room);
            }
        }
        None
    }

    pub async fn start_private(self: &Arc<Self>, who: &PersonId, turn: u64) -> Result<()> {
        let who = UserId::parse(&*who.0)?;
        if let Some(room) = self.asked_by(&who).await {
            return self.accept(&room.room_id().as_str().into(), turn).await;
        }
        let room = match self.private_with(&who).await {
            Some(room) => room,
            None => {
                let room = self.client.create_dm(&who).await?;
                settle(&room, |room| room.direct_targets_length() > 0).await;
                room
            }
        };
        self.open_chat(&room.room_id().as_str().into(), turn).await?;
        Ok(())
    }

    pub async fn start_group(
        self: &Arc<Self>,
        name: String,
        who: Vec<PersonId>,
        turn: u64,
    ) -> Result<()> {
        let mut request = Request::new();
        request.name = Some(name.trim().to_owned()).filter(|name| !name.is_empty());
        request.preset = Some(RoomPreset::PrivateChat);
        request.visibility = Visibility::Private;
        request.invite = who.iter().map(|id| UserId::parse(&*id.0)).collect::<Result<_, _>>()?;
        request.initial_state = vec![
            InitialStateEvent::with_empty_state_key(
                RoomEncryptionEventContent::with_recommended_defaults(),
            )
            .to_raw_any(),
            // Whoever is added later does not get what was said before: they
            // could not read it anyway, only see that it was there.
            InitialStateEvent::with_empty_state_key(RoomHistoryVisibilityEventContent::new(
                HistoryVisibility::Invited,
            ))
            .to_raw_any(),
            calls(),
        ];
        let named = request.name.is_some();
        let room = self.client.create_room(request).await?;
        settle(&room, |room| !named || room.name().is_some()).await;
        self.open_chat(&room.room_id().as_str().into(), turn).await?;
        Ok(())
    }

    pub async fn accept(self: &Arc<Self>, id: &ChatId, turn: u64) -> Result<()> {
        let room = self.room(id)?;
        // The chat shows a moment before the SDK has stored who asked us and
        // how, and until then it would pass for a group.
        for _ in 0..100 {
            let me = room.get_member_no_sync(room.own_user_id()).await;
            if !matches!(me, Ok(None)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let private = room.is_direct().await?;
        room.join().await?;
        if private {
            // The SDK notes that too, but not when it hears of the joining from the sync first.
            if !room.is_direct().await? {
                room.set_is_direct(true).await?;
            }
            settle(&room, |room| room.direct_targets_length() > 0).await;
        }
        self.open_chat(id, turn).await?;
        Ok(())
    }

    /// With the chat in `leaving`.
    pub async fn leave(&self, id: &ChatId) -> Result<()> {
        let left = async {
            let room = self.room(id)?;
            if room.state() == RoomState::Invited {
                return go(&room).await;
            }
            // It goes with the chat, and could never be sent after that. Asked in this order, because
            // what is on its way may come back.
            let sent = self.all_sent(Some(room.room_id())).await && !self.has_unsent(id);
            ensure!(sent, "{}", words::not_all_sent());
            self.close_if(room.room_id()).await;
            go(&room).await
        };
        let left = left.await;
        self.leaving.lock().unwrap().remove(id);
        left
    }

    /// What was said in chats that I am no longer in goes from this device too. Not at once: a chat
    /// that the SDK has forgotten cannot be opened any more by a client that has looked into it, and
    /// somebody may be invited again a minute later. The server has to know, but it may be away.
    pub async fn forget_left(&self) {
        let forget = async {
            for room in self.left() {
                let gone = async {
                    self.rescue(&room).await?;
                    anyhow::Ok(room.forget().await?)
                };
                if let Err(error) = gone.await {
                    log::warn!("forgetting a chat: {error:#}");
                }
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), forget).await;
    }

    /// The chats that I am no longer in and that are still here.
    pub fn left(&self) -> impl Iterator<Item = Room> {
        let rooms = self.client.rooms().into_iter();
        rooms.filter(|room| matches!(room.state(), RoomState::Left | RoomState::Banned))
    }

    pub async fn call_me(&self, name: String) -> Result<()> {
        let name = name.trim();
        self.client.account().set_display_name(Some(name).filter(|name| !name.is_empty())).await?;
        self.show_me().await
    }

    pub async fn my_picture(&self, path: PathBuf) -> Result<()> {
        let (kind, bytes) = picture(&path).await?;
        self.client.account().upload_avatar(&kind, bytes).await?;
        self.show_me().await
    }

    pub async fn somebody(&self, chat: &ChatId, who: &PersonId) -> Person {
        let look = async {
            let room = self.client.get_room(&RoomId::parse(&*chat.0).ok()?)?;
            let id = UserId::parse(&*who.0).ok()?;
            let member = room.get_member(&id).await.ok()??;
            Some(Person {
                id: who.clone(),
                name: member.name().into(),
                picture: member.avatar_url().map(|uri| self.files.plain(uri.to_owned())),
            })
        };
        look.await.unwrap_or_else(|| unknown(who))
    }

    /// Me, from the view.
    pub fn me(&self) -> Option<Person> {
        match &self.desk.view.lock().unwrap().stage {
            Stage::Ready { me, .. } => Some(me.clone()),
            _ => None,
        }
    }
}

impl Here {
    pub async fn invite(&self, who: &PersonId) -> Result<()> {
        self.room().invite_user_by_id(&UserId::parse(&*who.0)?).await?;
        Ok(())
    }

    pub async fn remove(&self, who: &PersonId) -> Result<()> {
        self.room().kick_user(&UserId::parse(&*who.0)?, None).await?;
        Ok(())
    }

    pub async fn rename(&self, name: String) -> Result<()> {
        self.room().set_name(name.trim().to_owned()).await?;
        Ok(())
    }

    pub async fn describe(&self, about: &str) -> Result<()> {
        self.room().set_room_topic(about.trim()).await?;
        Ok(())
    }

    /// As the ones of people, it is not encrypted: whoever is invited sees it before they are in the
    /// chat.
    pub async fn picture(&self, path: PathBuf) -> Result<()> {
        let (kind, bytes) = picture(&path).await?;
        self.room().upload_avatar(&kind, bytes, None).await?;
        Ok(())
    }

    pub async fn admin(&self, who: &PersonId, on: bool) -> Result<()> {
        let who = UserId::parse(&*who.0)?;
        let level = match on {
            true => Int::from(ADMIN),
            false => self.room().power_levels().await?.users_default,
        };
        self.room().update_power_levels(vec![(&who, level)]).await?;
        Ok(())
    }
}

/// From where on somebody may do everything in a chat.
pub const ADMIN: i32 = 100;

async fn picture(path: &Path) -> Result<(mime_guess::Mime, Vec<u8>)> {
    let bytes = tokio::fs::read(path)
        .await
        .with_context(|| format!("{} could not be read", path.display()))?;
    let kind = mime_guess::from_path(path).first_or_octet_stream();
    Ok((kind, crate::jpeg::without_whereabouts(bytes)))
}

/// Somebody of whom only the id is known: `@anna:example.org` is "anna".
pub fn unknown(who: &PersonId) -> Person {
    let name = who.0.trim_start_matches('@');
    Person { id: who.clone(), name: name.split(':').next().unwrap_or(name).into(), picture: None }
}

/// Leaves a chat or declines an invitation. Not with [`Room::leave`], which forgets an invitation at
/// once, see [`House::forget_left`], and also leaves the chats that were before this one, whatever is
/// still to be sent there.
async fn go(room: &Room) -> Result<()> {
    let was = room.state();
    let request = leave_room::v3::Request::new(room.room_id().to_owned());
    match room.client().send(request).await {
        // It was withdrawn before, or somebody removed me.
        Err(error) if error.client_api_error_kind() == Some(&ErrorKind::Forbidden) => {}
        sent => {
            sent?;
        }
    }
    // The list has it until the sync says that it is over.
    settle(room, |room| room.state() != was).await;
    Ok(())
}

/// The server tells what a new chat is like a moment after it has made it.
/// Until then it would look like an empty group.
async fn settle(room: &Room, has: impl Fn(&Room) -> bool) {
    let mut info = room.subscribe_info();
    let told = async { while !has(room) && info.next().await.is_some() {} };
    let _ = tokio::time::timeout(Duration::from_secs(5), told).await;
}

/// Makes the chat ready for calls. Later only an admin can do that, and nobody else could begin the
/// first one.
fn calls() -> Raw<AnyInitialStateEvent> {
    let event = serde_json::json!({
        "type": "org.matrix.msc4143.rtc.slot",
        "state_key": "m.call#room",
        "content": {
            "status": "open",
            "application": { "type": "m.call" },
            "encryption": { "type": "m.per_member" },
        },
    });
    Raw::new(&event).expect("it is JSON").cast_unchecked()
}
