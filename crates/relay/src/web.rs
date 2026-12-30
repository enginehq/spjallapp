//! What the call server is asked over the web: by everybody who joins, over a web socket that stays
//! open, and by the chat server and the one for call links, who make rooms and put people out.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use spjallapp_wire::{Ask as Said, PATH, QUIET, Tell, Why};
use tokio::sync::oneshot;

use crate::Shared;
use crate::limits::{self, MESSAGE, NAME, Pace};
use crate::net::PeerId;
use crate::peer::{Messages, Signal};
use crate::room::{self, Ask, Join, Order, Present, RoomHandle};
use crate::token::{self, Claims};

/// Whoever says nothing for that long is gone.
const PATIENCE: Duration = Duration::from_secs(QUIET + 5);
/// How long somebody has who did not say yet who they are.
const FIRST: Duration = Duration::from_secs(10);
/// How much a client may say at once, and how often from then on. Somebody who looks at another page
/// of a large call says something about everybody on it.
const SAYS: (u32, Duration) = (300, Duration::from_millis(50));
/// Of that, offers. They are much more work.
const OFFERS: (u32, Duration) = (20, Duration::from_millis(500));

pub fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route("/", get(async || "OK"))
        .route(PATH, get(join))
        .route("/twirp/livekit.RoomService/{what}", post(manage))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(shared)
}

type No = (StatusCode, String);

fn no(status: StatusCode, why: &str) -> No {
    (status, why.into())
}

/// Who somebody is, by the header of what they ask.
fn claims(shared: &Shared, headers: &HeaderMap) -> Result<Claims, No> {
    let header = headers.get("authorization").and_then(|value| value.to_str().ok());
    let token = header
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or_else(|| no(StatusCode::UNAUTHORIZED, "there is no permission"))?;
    shared.key.read(token).map_err(|error| {
        no(StatusCode::UNAUTHORIZED, &format!("the permission is not right: {error}"))
    })
}

/// Who somebody is that joins, and that they may be in a room that is there.
fn allowed(shared: &Arc<Shared>, token: &str) -> Result<(Claims, RoomHandle), Why> {
    let claims = shared.key.read(token).map_err(|error| {
        log::debug!("somebody has no permission: {error}");
        Why::Refused
    })?;
    let room = &claims.video.room;
    let named = |name: &str| !name.is_empty() && name.len() <= NAME;
    if !claims.video.room_join || !named(room) || !named(&claims.sub) || claims.name.len() > NAME {
        return Err(Why::Refused);
    }
    if shared.is_put_out(&claims) {
        return Err(Why::Refused);
    }
    if shared.auto_create && shared.room(room).is_none() {
        create(shared, &Managed { name: room.clone(), ..Managed::default() });
    }
    let room = shared.room(room).ok_or(Why::Nowhere)?;
    Ok((claims, room))
}

/// Everybody gets this far. A page in a browser is not told why a web socket was refused, so they
/// are told in it.
async fn join(State(shared): State<Arc<Shared>>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.max_message_size(MESSAGE).max_frame_size(MESSAGE).on_upgrade(async move |mut socket| {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let signal = NEXT.fetch_add(1, Relaxed);
        let why = match let_in(&shared, &mut socket, signal).await {
            Ok((room, peer, messages)) => {
                talk(socket, messages, &room, peer, signal).await;
                let _ = room.ask.send(Ask::Hung { peer, signal }).await;
                return;
            }
            Err(why) => why,
        };
        let over = serde_json::to_string(&Tell::Over { why }).expect("it can be written");
        let goodbye = async {
            let _ = socket.send(Message::Text(over.into())).await;
            let _ = socket.send(Message::Close(None)).await;
            // Until they closed it too, or they may not get to read why.
            while let Some(Ok(_)) = socket.recv().await {}
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), goodbye).await;
    })
}

async fn let_in(
    shared: &Arc<Shared>,
    socket: &mut WebSocket,
    signal: u64,
) -> Result<(RoomHandle, PeerId, Messages), Why> {
    let first = tokio::time::timeout(FIRST, socket.recv()).await.map_err(|_| Why::Lost)?;
    let Some(Ok(Message::Text(first))) = first else { return Err(Why::Nonsense) };
    let said = serde_json::from_str(&first).ok().filter(limits::fits);
    let Some(Said::Join { token, can, session }) = said else { return Err(Why::Nonsense) };
    let (claims, room) = allowed(shared, &token)?;
    let (signal, messages) = Signal::new(signal);
    let (done, joined) = oneshot::channel();
    let join = Join { claims, can, session, signal, done };
    room.ask.send(Ask::Join(Box::new(join))).await.map_err(|_| Why::Nowhere)?;
    let peer = joined.await.map_err(|_| Why::Nowhere)??;
    Ok((room, peer, messages))
}

async fn talk(
    socket: WebSocket,
    mut messages: Messages,
    room: &RoomHandle,
    peer: PeerId,
    signal: u64,
) {
    let (mut to, mut from) = socket.split();
    let writing = async {
        while let Some(message) = messages.next().await {
            let sent = tokio::time::timeout(PATIENCE, to.send(Message::Text(message.into())));
            if !matches!(sent.await, Ok(Ok(()))) {
                return false;
            }
        }
        // Nobody has anything more to say to them.
        true
    };
    let reading = async {
        let now = Instant::now();
        let (mut says, mut offers) =
            (Pace::new(SAYS.0, SAYS.1, now), Pace::new(OFFERS.0, OFFERS.1, now));
        while let Ok(Some(Ok(message))) = tokio::time::timeout(PATIENCE, from.next()).await {
            let text = match message {
                Message::Text(text) => text,
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => return,
            };
            let mut wait = says.wait(Instant::now());
            // What it does not know is of a newer client, and nothing it needs an answer to.
            let ask = serde_json::from_str(&text).ok();
            if let Some(Said::Offer(_)) = ask {
                wait = wait.max(offers.wait(Instant::now()));
            }
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            let Some(ask) = ask else { continue };
            if !limits::fits(&ask) {
                log::warn!("somebody asks for more than any client of ours");
                return;
            }
            // Everybody waits here for their turn, with one question each.
            if room.ask.send(Ask::Signal { peer, signal, ask }).await.is_err() {
                return;
            }
        }
    };
    let there = tokio::select! {
        there = writing => there,
        () = reading => true,
    };
    if there {
        let _ = tokio::time::timeout(Duration::from_secs(2), to.send(Message::Close(None))).await;
    }
}

// For our other servers.

#[derive(Default, Deserialize)]
#[serde(default)]
struct Managed {
    name: String,
    room: String,
    identity: String,
    #[serde(alias = "maxParticipants")]
    max_participants: u32,
    #[serde(alias = "revokeTokenTs", deserialize_with = "number")]
    revoke_token_ts: u64,
}

/// In JSON, protobuf writes large numbers as text.
fn number<'de, D: serde::Deserializer<'de>>(from: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Number(u64),
        Text(String),
    }
    match Either::deserialize(from)? {
        Either::Number(number) => Ok(number),
        Either::Text(text) => text.parse().map_err(serde::de::Error::custom),
    }
}

fn failed(status: StatusCode, code: &str, why: &str) -> Response {
    (status, Json(json!({ "code": code, "msg": why }))).into_response()
}

async fn manage(
    State(shared): State<Arc<Shared>>,
    Path(what): Path<String>,
    headers: HeaderMap,
    Json(ask): Json<Managed>,
) -> Response {
    let claims = match claims(&shared, &headers) {
        Ok(claims) => claims,
        Err((status, why)) => return failed(status, "unauthenticated", &why),
    };
    let grant = &claims.video;
    let may = match what.as_str() {
        "CreateRoom" | "DeleteRoom" => grant.room_create,
        "ListParticipants" | "GetParticipant" | "RemoveParticipant" => {
            grant.room_admin && grant.room == ask.room
        }
        _ => return failed(StatusCode::NOT_FOUND, "bad_route", "nothing of that name"),
    };
    if !may {
        return failed(StatusCode::FORBIDDEN, "permission_denied", "permissions denied");
    }
    let nobody = || failed(StatusCode::NOT_FOUND, "not_found", "participant does not exist");
    let no_room = || failed(StatusCode::NOT_FOUND, "not_found", "requested room does not exist");
    match what.as_str() {
        "CreateRoom" => {
            if ask.name.is_empty() || ask.name.len() > NAME {
                return failed(StatusCode::BAD_REQUEST, "invalid_argument", "no good name");
            }
            match create(&shared, &ask) {
                Some(room) => Json(room).into_response(),
                None => {
                    failed(StatusCode::TOO_MANY_REQUESTS, "resource_exhausted", "too many rooms")
                }
            }
        }
        "DeleteRoom" => {
            let room = shared.rooms.lock().unwrap().remove(&ask.room);
            let Some(room) = room else { return no_room() };
            let (done, closed) = oneshot::channel();
            let _ = room.order.send(Order::Close(done));
            let _ = closed.await;
            Json(json!({})).into_response()
        }
        "RemoveParticipant" => {
            let there = remove(&shared, &ask).await;
            if there || ask.revoke_token_ts > 0 {
                Json(json!({})).into_response()
            } else {
                nobody()
            }
        }
        _ => {
            let Some(room) = shared.room(&ask.room) else { return no_room() };
            let (done, people) = oneshot::channel();
            let _ = room.order.send(Order::People(done));
            let Ok(people) = people.await else { return no_room() };
            if what == "ListParticipants" {
                let all: Vec<_> = people.iter().map(said).collect();
                return Json(json!({ "participants": all })).into_response();
            }
            match people.iter().find(|one| one.who == ask.identity) {
                Some(one) => Json(said(one)).into_response(),
                None => nobody(),
            }
        }
    }
}

/// Unless there are too many already.
fn create(shared: &Arc<Shared>, ask: &Managed) -> Option<Value> {
    let mut rooms = shared.rooms.lock().unwrap();
    let there = rooms.get(&ask.name).filter(|room| !room.ask.is_closed()).cloned();
    let room = match there {
        Some(room) => {
            if ask.max_participants > 0 {
                let _ = room.order.send(Order::Most(ask.max_participants));
            }
            room
        }
        None => {
            if rooms.len() >= limits::ROOMS {
                log::error!("there are {} rooms, and no more are made", rooms.len());
                return None;
            }
            let room = room::open(&ask.name, ask.max_participants, shared);
            rooms.insert(ask.name.clone(), room.clone());
            room
        }
    };
    Some(json!({
        "sid": room.sid,
        "name": ask.name,
        "max_participants": ask.max_participants,
        "creation_time": room.created.to_string(),
    }))
}

async fn remove(shared: &Shared, ask: &Managed) -> bool {
    let since = if ask.revoke_token_ts > 0 { ask.revoke_token_ts } else { token::now() };
    shared.put_out(&ask.room, &ask.identity, since);
    let Some(room) = shared.room(&ask.room) else { return false };
    let (done, removed) = oneshot::channel();
    let _ = room.order.send(Order::Remove { who: ask.identity.clone(), done });
    removed.await.unwrap_or(false)
}

fn said(one: &Present) -> Value {
    json!({
        "sid": format!("PA_{}", one.id),
        "identity": one.who,
        "name": one.name,
        "state": if one.connected { "ACTIVE" } else { "JOINED" },
        "joined_at": one.joined.to_string(),
    })
}
