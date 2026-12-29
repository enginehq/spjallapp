//! What the call server is asked over the web: by everybody who joins, over a web socket that stays
//! open, and by the chat server and the one for call links, who make rooms and put people out.

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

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
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::Shared;
use crate::limits::{self, MESSAGE, NAME, Pace};
use crate::net::PeerId;
use crate::peer::{Messages, Signal};
use crate::proto::{self, JoinRequest, Request, SignalRequest, WrappedJoinRequest};
use crate::room::{self, Ask, Join, Order, Refused, RoomHandle};
use crate::token::{self, Claims};

/// A client says something every five seconds.
const QUIET: Duration = Duration::from_secs(20);
/// How much a client may say at once, and how often from then on. Somebody who looks at another page
/// of a large call says something about everybody on it.
const SAYS: (u32, Duration) = (300, Duration::from_millis(50));
/// Of that, offers. They are much more work.
const OFFERS: (u32, Duration) = (20, Duration::from_millis(500));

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
    if shared.is_put_out(&claims) {
        return Err(put_out());
    }
    if shared.auto_create && shared.room(room).is_none() {
        create(shared, &Managed { name: room.clone(), ..Managed::default() });
    }
    match shared.room(room) {
        Some(room) => Ok((claims, room)),
        None => Err(no(StatusCode::NOT_FOUND, "requested room does not exist")),
    }
}

fn put_out() -> No {
    no(StatusCode::UNAUTHORIZED, "invalid token: revoked")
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
    let request = asked.join_request.as_deref().and_then(unwrap).filter(|request| {
        let tracks = &request.add_track_requests;
        tracks.len() <= limits::TRACKS_EACH && tracks.iter().all(limits::track_fits)
    });
    let request = request.ok_or_else(|| no(StatusCode::BAD_REQUEST, "invalid join request"))?;
    let id = NEXT.fetch_add(1, Relaxed);
    let (signal, messages) = Signal::new(id);
    let (done, joined) = oneshot::channel();
    let join = Join { claims, request, signal, done };
    let gone = || no(StatusCode::NOT_FOUND, "requested room does not exist");
    room.ask.send(Ask::Join(Box::new(join))).await.map_err(|_| gone())?;
    let peer = match joined.await.map_err(|_| gone())? {
        Ok(peer) => peer,
        Err(Refused::Full) => {
            return Err(no(StatusCode::FORBIDDEN, "room has exceeded its max participants"));
        }
        Err(Refused::PutOut) => return Err(put_out()),
    };
    Ok(upgrade
        .max_message_size(MESSAGE)
        .max_frame_size(MESSAGE)
        .on_failed_upgrade({
            let room = room.clone();
            move |_| {
                let hung = async move { room.ask.send(Ask::Hung { peer, signal: id }).await };
                tokio::spawn(hung);
            }
        })
        .on_upgrade(async move |socket| {
            talk(socket, messages, &room, peer, id).await;
            let _ = room.ask.send(Ask::Hung { peer, signal: id }).await;
        }))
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
            let sent = tokio::time::timeout(QUIET, to.send(Message::Binary(message.into())));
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
        while let Ok(Some(Ok(message))) = tokio::time::timeout(QUIET, from.next()).await {
            let data = match message {
                Message::Binary(data) => data,
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => return,
            };
            let mut wait = says.wait(Instant::now());
            // What it does not know is of a newer client, and nothing it needs an answer to.
            let request = SignalRequest::decode(data).ok().and_then(|said| said.message);
            if let Some(Request::Offer(_)) = request {
                wait = wait.max(offers.wait(Instant::now()));
            }
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            let Some(request) = request else { continue };
            if !limits::fits(&request) {
                log::warn!("somebody asks for more than any client of ours");
                return;
            }
            // Everybody waits here for their turn, with one question each.
            if room.ask.send(Ask::Signal { peer, signal, request }).await.is_err() {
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

fn unwrap(text: &str) -> Option<JoinRequest> {
    const EITHER: GeneralPurposeConfig =
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent);
    let wrapped = GeneralPurpose::new(&URL_SAFE, EITHER).decode(text).ok()?;
    let wrapped = WrappedJoinRequest::decode(wrapped.as_slice()).ok()?;
    if wrapped.compression == 0 {
        return JoinRequest::decode(wrapped.join_request.as_slice()).ok();
    }
    let mut whole = Vec::new();
    // A few letters can become very many.
    let packed = flate2::read::GzDecoder::new(wrapped.join_request.as_slice());
    packed.take(MESSAGE as u64 + 1).read_to_end(&mut whole).ok()?;
    if whole.len() > MESSAGE {
        return None;
    }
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
            match people.iter().find(|one| one.identity == ask.identity) {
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
