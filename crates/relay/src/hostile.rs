//! People who were let in, but whose client is not one of ours.

use std::io::Write;
use std::time::{Duration, Instant};

use base64::prelude::{BASE64_URL_SAFE, Engine};
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use str0m::media::{Direction, MediaKind};
use tokio_tungstenite::tungstenite::Message as Said;

use crate::proto::*;
use crate::token::{self, Claims, Key};
use crate::{Reached, Relay, Settings, limits, permission};

const KEY: &str = "key";
const SECRET: &str = "a secret for tests that is long enough";

type Stream = tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>;
struct Line(tokio_tungstenite::WebSocketStream<Stream>);

async fn relay() -> Relay {
    let settings = Settings {
        listen: "127.0.0.1:0".parse().unwrap(),
        media: vec!["127.0.0.1:0".parse().unwrap()],
        addresses: vec![Reached::Ip("127.0.0.1".parse().unwrap())],
        media_tcp: None,
        media_tcp_elsewhere: false,
        api_key: KEY.into(),
        api_secret: SECRET.into(),
        tell: None,
        auto_create: true,
        before_first: 300,
        after_last: 120,
    };
    Relay::start(settings).await.unwrap()
}

/// `Err` is the status that they get instead.
async fn join_with(relay: &Relay, token: &str, request: JoinRequest) -> Result<Line, u16> {
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    packed.write_all(&request.encode_to_vec()).unwrap();
    let wrapped = WrappedJoinRequest { compression: 1, join_request: packed.finish().unwrap() };
    let wrapped = BASE64_URL_SAFE.encode(wrapped.encode_to_vec());
    let at = relay.address;
    let url = format!("ws://{at}/rtc/v1?access_token={token}&join_request={wrapped}");
    match tokio_tungstenite::connect_async(url).await {
        Ok((line, _)) => Ok(Line(line)),
        Err(tokio_tungstenite::tungstenite::Error::Http(answer)) => Err(answer.status().as_u16()),
        Err(error) => panic!("{error}"),
    }
}

async fn join(relay: &Relay, who: &str) -> Line {
    let connection_settings = Some(ConnectionSettings { auto_subscribe: true });
    let request = JoinRequest { connection_settings, ..JoinRequest::default() };
    let token = permission(KEY, SECRET, "room", who).unwrap();
    join_with(relay, &token, request).await.map_err(|status| format!("{status}")).unwrap()
}

impl Line {
    async fn say(&mut self, request: Request) {
        let message = SignalRequest { message: Some(request) }.encode_to_vec();
        // The other side may have had enough by now.
        let _ = self.0.send(Said::Binary(message.into())).await;
    }

    /// The first thing they hear that `find` is happy with, or `None` when the line ends before.
    async fn hear<T>(&mut self, mut find: impl FnMut(Response) -> Option<T>) -> Option<T> {
        let found = async {
            while let Some(Ok(message)) = self.0.next().await {
                let Said::Binary(data) = message else { continue };
                let message = SignalResponse::decode(data).ok().and_then(|said| said.message);
                if let Some(found) = message.and_then(&mut find) {
                    return Some(found);
                }
            }
            None
        };
        tokio::time::timeout(Duration::from_secs(20), found).await.expect("nothing was said")
    }

    /// Whether the room still answers them, and how soon.
    async fn ping(&mut self) -> Option<Duration> {
        let start = Instant::now();
        self.say(Request::Ping(7)).await;
        self.hear(|said| matches!(said, Response::Pong(7)).then(|| start.elapsed())).await
    }
}

fn offer(sends: Option<&str>) -> Request {
    let mut rtc = str0m::Rtc::builder().build(Instant::now());
    let mut change = rtc.sdp_api();
    let direction = if sends.is_some() { Direction::SendOnly } else { Direction::RecvOnly };
    let track = sends.map(str::to_owned);
    change.add_media(MediaKind::Audio, direction, track.as_ref().map(|_| "s".into()), track, None);
    let sdp = change.apply().unwrap().0.to_sdp_string();
    Request::Offer(SessionDescription { kind: "offer".into(), sdp, ..Default::default() })
}

fn voice(cid: &str) -> AddTrackRequest {
    AddTrackRequest { cid: cid.into(), kind: AUDIO, source: 2, ..Default::default() }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_asks_for_too_much_has_to_go() {
    let relay = relay().await;
    let mut good = join(&relay, "good").await;
    let sections = |many| "m=audio 9 X 1\r\na=recvonly\r\n".repeat(many);
    let offer = |sdp| Request::Offer(SessionDescription { sdp, ..Default::default() });
    let many = |many| vec![String::from("TR_x"); many];
    let codec = WantedCodec { codec: "x".repeat(500_000), cid: String::new() };
    let too_much = [
        offer(sections(limits::SECTIONS + 1)),
        offer("a=ssrc:1 cname:x\r\n".repeat(40_000)),
        Request::AddTrack(AddTrackRequest { name: "x".repeat(900_000), ..voice("c") }),
        Request::AddTrack(AddTrackRequest { simulcast_codecs: vec![codec], ..voice("c") }),
        Request::AddTrack(AddTrackRequest { layers: vec![Default::default(); 99], ..voice("c") }),
        Request::Subscription(UpdateSubscription {
            track_sids: many(60_000),
            ..Default::default()
        }),
        Request::TrackSetting(UpdateTrackSettings {
            track_sids: many(60_000),
            ..Default::default()
        }),
    ];
    for (index, request) in too_much.into_iter().enumerate() {
        let mut bad = join(&relay, "bad").await;
        bad.say(request).await;
        assert_eq!(bad.ping().await, None, "{index}");
        assert!(good.ping().await.unwrap() < Duration::from_secs(1), "{index}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_small_question_does_not_become_a_large_one() {
    let relay = relay().await;
    let token = permission(KEY, SECRET, "room", "bad").unwrap();
    let tracks = JoinRequest {
        add_track_requests: vec![AddTrackRequest::default(); limits::TRACKS_EACH + 1],
        ..JoinRequest::default()
    };
    assert_eq!(join_with(&relay, &token, tracks).await.err(), Some(400));
    let sdp = "m=audio 9 X 1\r\n".repeat(200_000);
    let publisher_offer = Some(SessionDescription { sdp, ..Default::default() });
    let long = JoinRequest { publisher_offer, ..JoinRequest::default() };
    assert_eq!(join_with(&relay, &token, long).await.err(), Some(400));
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_held_up_by_somebody_who_never_stops_asking() {
    let relay = relay().await;
    let mut good = join(&relay, "good").await;
    let mut bad = join(&relay, "bad").await;
    let flood = tokio::spawn(async move {
        let track_sids = vec!["TR_000000000".to_owned(); 700];
        let ask = UpdateSubscription { track_sids, subscribe: true, ..Default::default() };
        for _ in 0..20_000 {
            bad.say(Request::Subscription(ask.clone())).await;
        }
    });
    for _ in 0..10 {
        assert!(good.ping().await.unwrap() < Duration::from_millis(500));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!flood.is_finished(), "they wait until it is their turn");
    flood.abort();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_cannot_change_what_others_are_told() {
    let relay = relay().await;
    let mut bad = join(&relay, "bad").await;
    let stream = "s\r\na=candidate:1 1 udp 2130706431 198.51.100.66 4444 typ host".to_owned();
    bad.say(Request::AddTrack(AddTrackRequest { stream, ..voice("mine") })).await;
    bad.say(offer(Some("mine"))).await;
    bad.hear(|said| matches!(said, Response::Answer(_)).then_some(())).await.unwrap();
    let mut good = join(&relay, "good").await;
    good.say(offer(None)).await;
    let answer = |said| if let Response::Answer(answer) = said { Some(answer.sdp) } else { None };
    let sdp = good.hear(answer).await.unwrap();
    assert!(sdp.contains("msid:PA_") && !sdp.contains("198.51.100.66"), "{sdp}");
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_was_put_out_stays_out() {
    let relay = relay().await;
    let mut line = join(&relay, "somebody").await;
    let token = |said| if let Response::RefreshToken(token) = said { Some(token) } else { None };
    let fresh = line.hear(token).await.unwrap();
    let key = Key::new(KEY, SECRET).unwrap();
    let video = token::Grant { room: "room".into(), room_admin: true, ..Default::default() };
    let admin = key.sign(&Claims { video, ..Claims::default() }, 60);
    // What the chat server says is from a moment before the last permission was given.
    let since = key.read(&fresh).unwrap().since().unwrap() - 1;
    let url = format!("http://{}/twirp/livekit.RoomService/RemoveParticipant", relay.address);
    let body = format!(r#"{{"room":"room","identity":"somebody","revoke_token_ts":{since}}}"#);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let put_out = client.post(url).bearer_auth(admin).header("content-type", "application/json");
    assert!(put_out.body(body).send().await.unwrap().status().is_success());
    assert_eq!(line.ping().await, None);
    assert_eq!(join_with(&relay, &fresh, JoinRequest::default()).await.err(), Some(401));
    // Until they are let in again.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(join(&relay, "somebody").await.ping().await.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_room_is_full_at_some_point() {
    let relay = relay().await;
    let mut all = Vec::new();
    for who in 0..limits::PEOPLE {
        all.push(join(&relay, &who.to_string()).await);
    }
    let token = permission(KEY, SECRET, "room", "another").unwrap();
    assert_eq!(join_with(&relay, &token, JoinRequest::default()).await.err(), Some(403));
}
