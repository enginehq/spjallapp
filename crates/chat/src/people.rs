//! Finding people, and who is in which chat.

use crate::account::House;
use crate::list;
use anyhow::{Context, Result};
use matrix_sdk::Room;
use matrix_sdk::notification_settings::{IsEncrypted, IsOneToOne, RoomNotificationMode};
use matrix_sdk::ruma::api::client::room::Visibility;
use matrix_sdk::ruma::api::client::room::create_room::v3::{Request, RoomPreset};
use matrix_sdk::ruma::events::InitialStateEvent;
use matrix_sdk::ruma::events::room::encryption::RoomEncryptionEventContent;
use matrix_sdk::ruma::events::room::history_visibility::{
    HistoryVisibility, RoomHistoryVisibilityEventContent,
};
use matrix_sdk::ruma::{OwnedUserId, RoomId, UserId};
use spjalla_model::{ChatId, Found, Kind, Person, PersonId, Stage};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

impl House {
    fn room(&self, id: &ChatId) -> Result<Room> {
        self.client
            .get_room(&RoomId::parse(&*id.0)?)
            .context("no such chat")
    }

    async fn open_room(&self) -> Result<Room> {
        Ok(self.timeline().await?.room().clone())
    }

    pub async fn find_people(&self, words: String) -> Result<()> {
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
            view.found = Arc::new(Found {
                words: words.into(),
                people,
            });
        });
        Ok(())
    }

    /// "@anna:example.org", or "anna" on my own server.
    fn whole_id(&self, typed: &str) -> Option<OwnedUserId> {
        if typed.starts_with('@') && typed.contains(':') {
            return UserId::parse(typed).ok();
        }
        let server = self.client.user_id()?.server_name();
        UserId::parse(format!(
            "@{}:{server}",
            typed.trim_start_matches('@').to_lowercase()
        ))
        .ok()
    }

    pub async fn start_private(self: &Arc<Self>, who: &PersonId) -> Result<()> {
        let who = UserId::parse(&*who.0)?;
        let room = match self.client.get_dm_room(&who) {
            Some(room) => room,
            None => {
                let room = self.client.create_dm(&who).await?;
                settle(&room, |room| room.direct_targets_length() > 0).await;
                room
            }
        };
        self.open_chat(&room.room_id().as_str().into()).await
    }

    pub async fn start_group(self: &Arc<Self>, name: String, who: Vec<PersonId>) -> Result<()> {
        let mut request = Request::new();
        request.name = Some(name.trim().to_owned()).filter(|name| !name.is_empty());
        request.preset = Some(RoomPreset::PrivateChat);
        request.visibility = Visibility::Private;
        request.invite = who
            .iter()
            .map(|id| UserId::parse(&*id.0))
            .collect::<Result<_, _>>()?;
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
        ];
        let named = request.name.is_some();
        let room = self.client.create_room(request).await?;
        settle(&room, |room| !named || room.name().is_some()).await;
        self.open_chat(&room.room_id().as_str().into()).await
    }

    pub async fn accept(self: &Arc<Self>, id: &ChatId) -> Result<()> {
        // The SDK also notes that it is a private chat, if it was asked as one.
        self.room(id)?.join().await?;
        self.open_chat(id).await
    }

    pub async fn leave(&self, id: &ChatId) -> Result<()> {
        let room = self.room(id)?;
        self.close_if(room.room_id()).await;
        room.leave().await?;
        // What was said in it goes from this device too.
        if let Err(error) = room.forget().await {
            log::warn!("forgetting a chat: {error}");
        }
        Ok(())
    }

    pub async fn mute(&self, id: &ChatId, mute: bool) -> Result<()> {
        let room = self.room(id)?;
        let settings = self.client.notification_settings().await;
        if mute {
            settings
                .set_room_notification_mode(room.room_id(), RoomNotificationMode::Mute)
                .await?;
        } else {
            let private = list::kind(&room).await == Kind::Private;
            settings
                .unmute_room(
                    room.room_id(),
                    IsEncrypted::from(room.latest_encryption_state().await?.is_encrypted()),
                    IsOneToOne::from(private),
                )
                .await?;
        }
        Ok(())
    }

    pub async fn invite(&self, who: &PersonId) -> Result<()> {
        let room = self.open_room().await?;
        room.invite_user_by_id(&UserId::parse(&*who.0)?).await?;
        Ok(())
    }

    pub async fn remove(&self, who: &PersonId) -> Result<()> {
        let room = self.open_room().await?;
        room.kick_user(&UserId::parse(&*who.0)?, None).await?;
        Ok(())
    }

    pub async fn rename(&self, name: String) -> Result<()> {
        self.open_room()
            .await?
            .set_name(name.trim().to_owned())
            .await?;
        Ok(())
    }

    pub async fn call_me(&self, name: String) -> Result<()> {
        let name = name.trim();
        self.client
            .account()
            .set_display_name(Some(name).filter(|name| !name.is_empty()))
            .await?;
        self.show_me().await
    }

    pub async fn my_picture(&self, path: PathBuf) -> Result<()> {
        let bytes = tokio::fs::read(&path)
            .await
            .with_context(|| format!("{} could not be read", path.display()))?;
        let kind = mime_guess::from_path(&path).first_or_octet_stream();
        let bytes = crate::jpeg::without_whereabouts(bytes);
        self.client.account().upload_avatar(&kind, bytes).await?;
        self.show_me().await
    }

    /// Me, from the view.
    pub fn me(&self) -> Option<Person> {
        match &self.desk.view.lock().unwrap().stage {
            Stage::Ready { me, .. } => Some(me.clone()),
            _ => None,
        }
    }
}

/// The server tells what a new chat is like a moment after it has made it.
/// Until then it would look like an empty group.
async fn settle(room: &Room, has: impl Fn(&Room) -> bool) {
    let mut info = room.subscribe_info();
    let told = async { while !has(room) && info.next().await.is_some() {} };
    let _ = tokio::time::timeout(Duration::from_secs(5), told).await;
}
