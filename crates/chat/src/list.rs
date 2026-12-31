//! The list of chats.

use crate::account::House;
use crate::{lines, past, quiet, words};
use futures_util::{StreamExt, future::join_all, pin_mut};
use matrix_sdk::notification_settings::RoomNotificationMode;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::{Room, RoomDisplayName, RoomState};
use matrix_sdk_ui::eyeball_im::{Vector, VectorDiff};
use matrix_sdk_ui::room_list_service::{RoomListItem, filters};
use matrix_sdk_ui::timeline::{LatestEventValue, RoomExt};
use spjallapp_model::{Chat, Kind, Last, Millis, Person, Standing};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;

pub async fn watch(house: Arc<House>) {
    let service = house.sync.room_list_service();
    let all = match service.all_rooms().await {
        Ok(all) => all,
        Err(error) => return house.desk.trouble(error.to_string()),
    };
    let (changes, controller) = all.entries_with_dynamic_adapters(usize::MAX);
    controller.set_filter(Box::new(filters::new_filter_all(vec![
        Box::new(filters::new_filter_non_left()),
        Box::new(filters::new_filter_not(Box::new(filters::new_filter_space()))),
    ])));
    pin_mut!(changes);

    let mut rooms = Vector::<RoomListItem>::new();
    let mut made = HashMap::<OwnedRoomId, Chat>::new();
    let settings = house.client.notification_settings().await;
    let mut quiet = settings.subscribe_to_changes();
    let mut for_a_while = quiet::quiet(&house).await;
    loop {
        let mut stale = HashSet::new();
        let changes = tokio::select! {
            changes = changes.next() => match changes {
                Some(changes) => changes,
                None => return,
            },
            // One is muted or not any more: it does not say which.
            Ok(()) | Err(RecvError::Lagged(_)) = quiet.recv() => {
                stale.extend(rooms.iter().map(|room| room.room_id().to_owned()));
                for_a_while = quiet::quiet(&house).await;
                vec![]
            }
            // One is over.
            () = tokio::time::sleep(quiet::next(&for_a_while).unwrap_or_default()),
                if !for_a_while.is_empty() =>
            {
                let now = quiet::quiet(&house).await;
                let over = for_a_while.keys().filter(|id| !now.contains_key(*id));
                stale.extend(over.cloned());
                for_a_while = now;
                vec![]
            }
            () = house.new_calls.notified() => {
                stale.extend(house.calls.lock().unwrap().keys().cloned());
                vec![]
            }
        };
        for change in changes {
            match &change {
                VectorDiff::Append { values } | VectorDiff::Reset { values } => {
                    stale.extend(values.iter().map(|room| room.room_id().to_owned()));
                }
                VectorDiff::Set { value, .. }
                | VectorDiff::Insert { value, .. }
                | VectorDiff::PushFront { value }
                | VectorDiff::PushBack { value } => {
                    stale.insert(value.room_id().to_owned());
                }
                _ => {}
            }
            change.apply(&mut rooms);
        }
        let new = join_all(
            rooms
                .iter()
                .filter(|room| stale.contains(room.room_id()))
                .map(|room| chat(&house, room, for_a_while.get(room.room_id()).copied())),
        )
        .await;
        let mut joined = false;
        for (id, chat) in new {
            // One that I am only asked into has nothing to look for yet.
            let is_in = |chat: &Chat| chat.standing == Standing::In;
            let now = is_in(&chat);
            let before = made.insert(id, chat).as_ref().is_some_and(is_in);
            joined |= now && !before;
        }
        if joined {
            house.new_chat.notify_one();
            house.new_keys.notify_one();
        }
        let there: HashSet<_> = rooms.iter().map(|room| room.room_id()).collect();
        made.retain(|id, _| there.contains(&**id));
        let chats = rooms.iter().filter_map(|room| made.get(room.room_id()).cloned()).collect();
        house.desk.change(|view| view.chats = Arc::new(chats));
    }
}

async fn chat(house: &House, room: &Room, muted_until: Option<Millis>) -> (OwnedRoomId, Chat) {
    let person = |id: &matrix_sdk::ruma::UserId, name: Option<String>, picture| Person {
        id: id.as_str().into(),
        name: name.map_or_else(|| id.localpart().into(), Into::into),
        picture: Option::map(picture, |uri| house.files.plain(uri)),
    };
    let standing = if room.state() == RoomState::Invited {
        let by = room.invite_details().await.ok().map(|invite| {
            // Not every server says more of them than who it is.
            let by = invite.inviter.as_ref();
            person(
                &invite.inviter_id,
                by.and_then(|by| by.display_name()).map(Into::into),
                by.and_then(|by| by.avatar_url()).map(ToOwned::to_owned),
            )
        });
        Standing::Invited { by }
    } else {
        Standing::In
    };
    let last = match room.latest_event().await {
        LatestEventValue::Remote { timestamp, sender, is_own, profile, content } => {
            lines::summary(&content).map(|text| Last {
                at: timestamp.get().into(),
                from: Some(lines::name(&sender, &profile)),
                mine: is_own,
                text,
            })
        }
        LatestEventValue::Local { timestamp, sender, profile, content, .. } => {
            lines::summary(&content).map(|text| Last {
                at: timestamp.get().into(),
                from: Some(lines::name(&sender, &profile)),
                mine: true,
                text,
            })
        }
        LatestEventValue::None | LatestEventValue::RemoteInvite { .. } => None,
    };
    let call = house.last_call(room);
    let last = match call.filter(|call| last.as_ref().is_none_or(|last| last.at < call.at)) {
        Some(call) => Some(Last {
            at: call.at,
            text: past::in_short(&call),
            // It says so itself.
            from: None,
            mine: call.mine,
        }),
        None => last,
    };
    let name = match (&standing, name(room).await) {
        // Who else is in it is not told before I am in it.
        (Standing::Invited { by: Some(by) }, (_, true)) => by.name.clone(),
        (_, (name, _)) => name,
    };
    let kind = kind(room).await;
    let chat = Chat {
        id: room.room_id().as_str().into(),
        name,
        picture: picture(house, room).await,
        kind,
        with: (kind == Kind::Private)
            .then(|| room.direct_targets().into_iter().next())
            .flatten()
            .map(|who| who.as_str().into()),
        standing,
        // Until it is known, it is said when something is to be sent there.
        encrypted: !matches!(room.encryption_state(), matrix_sdk::EncryptionState::NotEncrypted),
        unread: room.num_unread_messages().try_into().unwrap_or(u32::MAX),
        // Everything is for me where there is nobody else, and a call is for everybody in the chat.
        named: kind == Kind::Group && room.num_unread_mentions() > 0,
        muted: muted_until.is_some()
            || room.user_defined_notification_mode().await == Some(RoomNotificationMode::Mute),
        muted_until,
        pinned: room.is_favourite(),
        archived: room.is_low_priority(),
        last,
        call: room.has_active_room_call(),
    };
    (room.room_id().to_owned(), chat)
}

/// Also whether it has none and there is nobody else in it.
pub async fn name(room: &Room) -> (Arc<str>, bool) {
    // What is worked out from the people in it is behind at first.
    if let Some(name) = room.name().filter(|name| !name.is_empty()) {
        return (name.into(), false);
    }
    let name = match room.cached_display_name() {
        Some(name) => Ok(name),
        None => room.display_name().await,
    };
    let name = match name {
        Ok(RoomDisplayName::Empty) => return (words::nobody_in_it(), true),
        // Who it was with before they left.
        Ok(RoomDisplayName::EmptyWas(name)) => name.into(),
        Ok(name) => name.to_string().into(),
        Err(_) => room.room_id().as_str().into(),
    };
    (name, false)
}

pub async fn kind(room: &Room) -> Kind {
    // One who left does not make the chat a group, and neither does being
    // alone in it before the other has answered.
    if room.is_direct().await.unwrap_or(false) && room.active_members_count() <= 2 {
        Kind::Private
    } else {
        Kind::Group
    }
}

pub async fn picture(house: &House, room: &Room) -> Option<spjallapp_model::MediaId> {
    let uri = match room.avatar_url() {
        Some(uri) => Some(uri),
        // A private chat looks like the other person.
        None if kind(room).await == Kind::Private => {
            room.heroes().await.into_iter().next()?.avatar_url
        }
        None => None,
    };
    uri.map(|uri| house.files.plain(uri))
}
