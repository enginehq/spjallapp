//! What the call server is asked over the web: by everybody who joins, over a web socket that stays
//! open, and by the chat server and the one for call links, who make rooms and put people out.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::alphabet::URL_SAFE;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use prost::Message as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::Shared;
use crate::net::PeerId;
use crate::peer::Signal;
use crate::proto::{self, JoinRequest, SignalRequest, WrappedJoinRequest};
use crate::room::{self, Ask, Join, Refused, RoomHandle};
use crate::token::{self, Claims};

/// An offer of many videos has some hundred thousand letters.
const MESSAGE: usize = 1 << 20;
/// Messages that wait for somebody whose line is slow.
const WAITING: usize = 512;
/// A client says something every five seconds.
const QUIET: Duration = Duration::from_secs(20);
const NAME: usize = 256;

pub fn router(shared: Arc<Shared>) -> Router {
    Router::new()
        .route("/", get(async || "OK"))
        .route("/rtc/v1", get(join))
        .route("/rtc/v1/validate", get(validate))
        // Where a client asks that finds nothing at the other place: it hears the same.
        .route("/rtc", get(validate))
        .route("/rtc/validate", get(validate))
        .route("/twirp/livekit.RoomService/{what}", post(manage))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(shared)
}

type No = (StatusCode, String);

fn no(status: StatusCode, why: &str) -> No {
    (status, why.into())
}

#[derive(Deserialize)]
struct Asked {
    access_token: Option<String>,
    join_request: Option<String>,
}

/// Who somebody is, and that they may be in a room that is there.
fn allowed(
    shared: &Arc<Shared>,
    headers: &HeaderMap,
    asked: &Asked,
) -> Result<(Claims, RoomHandle), No> {
    let claims = claims(shared, headers, asked.access_token.as_deref())?;
    let room = &claims.video.room;
    if !claims.video.room_join || room.is_empty() || claims.sub.is_empty() {
        return Err(no(StatusCode::UNAUTHORIZED, "permissions denied"));
    }
    if room.len() > NAME || claims.sub.len() > NAME {
        return Err(no(StatusCode::BAD_REQUEST, "a name is too long"));
    }
    let since = shared.put_out.lock().unwrap().get(&(room.clone(), claims.sub.clone())).copied();
    if since.is_some_and(|since| claims.since().is_none_or(|given| given < since)) {
        return Err(no(StatusCode::UNAUTHORIZED, "invalid token: revoked"));
    }
    if shared.auto_create && shared.room(room).is_none() {
        create(shared, &Managed { name: room.clone(), ..Managed::default() });
    }
    match shared.room(room) {
        Some(room) => Ok((claims, room)),
        None => Err(no(StatusCode::NOT_FOUND, "requested room does not exist")),
    }
}

fn claims(shared: &Shared, headers: &HeaderMap, token: Option<&str>) -> Result<Claims, No> {
    let header = headers.get("authorization").and_then(|value| value.to_str().ok());
    let token = header.and_then(|value| value.strip_prefix("Bearer ")).or(token);
    let token =
        token.ok_or_else(|| no(StatusCode::UNAUTHORIZED, "no permissions to access the room"))?;
    shared.key.read(token).map_err(|error| {
        no(StatusCode::UNAUTHORIZED, &format!("invalid authorization token: {error}"))
    })
}

async fn validate(
    State(shared): State<Arc<Shared>>,
    Query(asked): Query<Asked>,
    headers: HeaderMap,
) -> Result<&'static str, No> {
    allowed(&shared, &headers, &asked).map(|_| "success")
}

async fn join(
    State(shared): State<Arc<Shared>>,
    Query(asked): Query<Asked>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, No> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let (claims, room) = allowed(&shared, &headers, &asked)?;
    let request = asked.join_request.as_deref().and_then(unwrap);
    let request = request.ok_or_else(|| no(StatusCode::BAD_REQUEST, "invalid join request"))?;
    let (to, messages) = mpsc::channel(WAITING);
    let id = NEXT.fetch_add(1, Relaxed);
    let (done, joined) = oneshot::channel();
    let join = Join { claims, request, signal: Signal { id, to }, done };
    let gone = || no(StatusCode::NOT_FOUND, "requested room does not exist");
    room.ask.send(Ask::Join(Box::new(join))).map_err(|_| gone())?;
    let peer = match joined.await.map_err(|_| gone())? {
        Ok(peer) => peer,
        Err(Refused::Full) => {
            return Err(no(StatusCode::FORBIDDEN, "room has exceeded its max participants"));
        }
    };
    Ok(upgrade
        .max_message_size(MESSAGE)
        .max_frame_size(MESSAGE)
        .on_failed_upgrade({
            let room = room.clone();
            move |_| {
                let _ = room.ask.send(Ask::Hung { peer, signal: id });
            }
        })
        .on_upgrade(async move |socket| {
            talk(socket, messages, &room, peer, id).await;
            let _ = room.ask.send(Ask::Hung { peer, signal: id });
        }))
}

async fn talk(
    mut socket: WebSocket,
    mut messages: mpsc::Receiver<Vec<u8>>,
    room: &RoomHandle,
    peer: PeerId,
    signal: u64,
) {
    loop {
        tokio::select! {
            biased;
            message = messages.recv() => {
                // Nobody has anything more to say to them.
                let Some(message) = message else { break };
                let sent = tokio::time::timeout(QUIET, socket.send(Message::Binary(message.into())));
                if !matches!(sent.await, Ok(Ok(()))) {
                    return;
                }
            }
            message = tokio::time::timeout(QUIET, socket.recv()) => {
                let data = match message {
                    Ok(Some(Ok(Message::Binary(data)))) => data,
                    Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                    _ => break,
                };
                // What it does not know is of a newer client, and nothing it needs an answer to.
                if let Ok(SignalRequest { message: Some(request) }) = SignalRequest::decode(data)
                    && room.ask.send(Ask::Signal { peer, signal, request }).is_err()
                {
                    break;
                }
            }
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), socket.send(Message::Close(None))).await;
}

fn unwrap(text: &str) -> Option<JoinRequest> {
    const EITHER: GeneralPurposeConfig =
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent);
    let wrapped = GeneralPurpose::new(&URL_SAFE, EITHER).decode(text).ok()?;
    let wrapped = WrappedJoinRequest::decode(wrapped.as_slice()).ok()?;
    if wrapped.compression == 0 {
        return JoinRequest::decode(wrapped.join_request.as_slice()).ok();
    }
    let mut whole = Vec::new();
    let mut packed =
        flate2::read::GzDecoder::new(wrapped.join_request.as_slice()).take(MESSAGE as u64);
    packed.read_to_end(&mut whole).ok()?;
    JoinRequest::decode(whole.as_slice()).ok()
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
    let claims = match claims(&shared, &headers, None) {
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
            Json(create(&shared, &ask)).into_response()
        }
        "DeleteRoom" => {
            let room = shared.rooms.lock().unwrap().remove(&ask.room);
            let Some(room) = room else { return no_room() };
            let (done, closed) = oneshot::channel();
            let _ = room.ask.send(Ask::Close(done));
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
            let _ = room.ask.send(Ask::People(done));
            let Ok(people) = people.await else { return no_room() };
            if what == "ListParticipants" {
                let all: Vec<_> = people.iter().map(said).collect();
                return Json(json!({ "participants": all })).into_response();
            }
            match people.iter().find(|one| one.identity == ask.identity) {
                Some(one) => Json(said(one)).into_response(),
                None => nobody(),
            }
        }
    }
}

fn create(shared: &Arc<Shared>, ask: &Managed) -> Value {
    let mut rooms = shared.rooms.lock().unwrap();
    let there = rooms.get(&ask.name).filter(|room| !room.ask.is_closed()).cloned();
    let room = match there {
        Some(room) => {
            if ask.max_participants > 0 {
                let _ = room.ask.send(Ask::Most(ask.max_participants));
            }
            room
        }
        None => {
            let room = room::open(&ask.name, ask.max_participants, shared);
            rooms.insert(ask.name.clone(), room.clone());
            room
        }
    };
    json!({
        "sid": room.sid,
        "name": ask.name,
        "max_participants": ask.max_participants,
        "creation_time": room.created.to_string(),
    })
}

async fn remove(shared: &Shared, ask: &Managed) -> bool {
    let now = token::now();
    let since = if ask.revoke_token_ts > 0 { ask.revoke_token_ts } else { now };
    {
        let mut put_out = shared.put_out.lock().unwrap();
        // No permission is good for longer than that.
        put_out.retain(|_, since| now.saturating_sub(*since) < 2 * 60 * 60);
        put_out.insert((ask.room.clone(), ask.identity.clone()), since);
    }
    let Some(room) = shared.room(&ask.room) else { return false };
    let (done, removed) = oneshot::channel();
    let _ = room.ask.send(Ask::Remove { who: ask.identity.clone(), done });
    removed.await.unwrap_or(false)
}

fn said(one: &proto::ParticipantInfo) -> Value {
    let state = proto::State::try_from(one.state).unwrap_or(proto::State::Joined);
    json!({
        "sid": one.sid,
        "identity": one.identity,
        "name": one.name,
        "state": state.name(),
        "joined_at": one.joined_at.to_string(),
    })
}
