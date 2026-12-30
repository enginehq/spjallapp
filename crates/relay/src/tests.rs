//! What the server says to clients that do as they should, and to people who were let in but whose
//! client is not one of ours.

use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{from_str, to_string};
use spjallapp_wire::{Ask, Kind, Offer, PATH, Person, Sends, Tell, Why};
use str0m::Rtc;
use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::media::{Direction, MediaKind, Mid};
use tokio_tungstenite::tungstenite::Message as Said;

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

async fn line(relay: &Relay) -> Line {
    let url = format!("ws://{}{PATH}", relay.address);
    Line(tokio_tungstenite::connect_async(url).await.unwrap().0)
}

async fn join_with(relay: &Relay, token: &str, session: Option<String>) -> Line {
    let mut line = line(relay).await;
    line.say(&Ask::Join { token: token.into(), can: vec!["vp8".into()], session }).await;
    line
}

fn token(who: &str) -> String {
    permission(KEY, SECRET, "room", who).unwrap()
}

async fn join(relay: &Relay, who: &str) -> Line {
    let mut line = join_with(relay, &token(who), None).await;
    let (_, back) = line.session().await.unwrap();
    assert!(!back);
    line
}

impl Line {
    async fn say(&mut self, ask: &Ask) {
        self.say_text(to_string(ask).unwrap()).await;
    }

    async fn say_text(&mut self, text: String) {
        // The other side may have had enough by now.
        let _ = self.0.send(Said::Text(text.into())).await;
    }

    /// The first thing they hear that `find` is happy with, or `None` when the line ends before.
    async fn hear<T>(&mut self, mut find: impl FnMut(Tell) -> Option<T>) -> Option<T> {
        let found = async {
            while let Some(Ok(message)) = self.0.next().await {
                let Said::Text(text) = message else { continue };
                if let Some(found) = find(from_str(&text).unwrap()) {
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
        self.say(&Ask::Ping).await;
        self.hear(|said| matches!(said, Tell::Pong).then(|| start.elapsed())).await
    }

    async fn over(&mut self) -> Option<Why> {
        self.hear(|said| if let Tell::Over { why } = said { Some(why) } else { None }).await
    }

    async fn session(&mut self) -> Option<(String, bool)> {
        self.hear(|said| match said {
            Tell::Welcome { session, back, .. } => Some((session, back)),
            _ => None,
        })
        .await
    }

    /// The others, once it is as `find` wants it.
    async fn people(&mut self, find: impl Fn(&[Person]) -> bool) -> Vec<Person> {
        let found = self.hear(|said| match said {
            Tell::People { people } if find(&people) => Some(people),
            _ => None,
        });
        found.await.unwrap()
    }
}

/// A client that sends and gets nothing by itself.
struct Client {
    rtc: Rtc,
    line: Line,
    number: u32,
    sends: Vec<(String, Sends)>,
    receives: Vec<Mid>,
    /// What the last answer did not take.
    refused: Vec<String>,
    pending: Option<SdpPendingOffer>,
}

impl Client {
    fn new(line: Line) -> Self {
        let rtc = Rtc::builder().build(Instant::now());
        let (sends, receives, refused) = (Vec::new(), Vec::new(), Vec::new());
        Self { rtc, line, number: 0, sends, receives, refused, pending: None }
    }

    /// Offers one more section, which is for sending when there is something to send, and tells what
    /// it is called and what comes in which.
    async fn offer(&mut self, sends: Option<Sends>, gets: &[(&str, u64)]) -> (String, Vec<String>) {
        let mut change = self.rtc.sdp_api();
        for mid in &self.receives {
            // It takes an answer that nothing comes for its own wish.
            change.set_direction(*mid, Direction::RecvOnly);
        }
        let direction = if sends.is_some() { Direction::SendOnly } else { Direction::RecvOnly };
        let mid = change.add_media(MediaKind::Audio, direction, None, None, None);
        let (sdp, pending) = change.apply().unwrap();
        if sends.is_none() {
            self.receives.push(mid);
        }
        let mid = mid.to_string();
        self.sends.extend(sends.map(|sends| (mid.clone(), sends)));
        self.pending = Some(pending);
        self.number += 1;
        let offer = Offer {
            number: self.number,
            sdp: sdp.to_sdp_string(),
            sends: self.sends.iter().cloned().collect(),
            gets: gets.iter().map(|(mid, number)| ((*mid).to_owned(), *number)).collect(),
        };
        self.line.say(&Ask::Offer(offer)).await;
        let answer = self.line.hear(|said| match said {
            Tell::Answer { number, sdp, gets, refused } => Some((number, sdp, gets, refused)),
            _ => None,
        });
        let (number, sdp, gets, refused) = answer.await.expect("there is an answer");
        assert_eq!(number, self.number);
        self.refused = refused;
        for section in sdp.split("m=").skip(1) {
            let mid = section.lines().find_map(|line| line.strip_prefix("a=mid:")).unwrap();
            assert_eq!(section.contains("a=ssrc:"), gets.iter().any(|one| one == mid), "{sdp}");
        }
        let answer = SdpAnswer::from_sdp_string(&sdp).unwrap();
        self.rtc.sdp_api().accept_answer(self.pending.take().unwrap(), answer).unwrap();
        (mid, gets)
    }
}

fn voice() -> Sends {
    Sends { kind: Kind::Microphone, muted: false, sizes: Vec::new() }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_section_gets_something_else_when_it_was_empty_once() {
    let relay = relay().await;
    let mut one = Client::new(join(&relay, "one").await);
    let mut other = Client::new(join(&relay, "other").await);
    one.offer(Some(voice()), &[]).await;
    one.offer(Some(voice()), &[]).await;
    let people = other.line.people(|all| all[0].sends.len() == 2).await;
    assert_eq!((people[0].who.as_str(), &people[0].can), ("one", &vec!["vp8".to_owned()]));
    let [a, b] = [0, 1].map(|index| people[0].sends[index].number);

    let (mid, gets) = other.offer(None, &[]).await;
    assert!(gets.is_empty());
    let (free, gets) = other.offer(None, &[(&mid, a)]).await;
    assert_eq!(gets, [mid.clone()]);
    // Not in its place, as long as their client may take what comes for the first one.
    assert!(other.offer(None, &[(&mid, b)]).await.1.is_empty());
    assert_eq!(other.offer(None, &[(&mid, b), (&free, a)]).await.1, [mid.clone(), free.clone()]);
    // Neither the same thing twice, nor what there is not.
    let twice = [(mid.as_str(), b), (free.as_str(), b), ("9", a)];
    assert_eq!(other.offer(None, &twice).await.1, [mid.clone()]);
    assert!(other.offer(None, &[(&mid, 1 << 40)]).await.1.is_empty());

    one.line.say(&Ask::Mute { mid: one.sends[0].0.clone(), muted: true }).await;
    other.line.people(|all| all[0].sends[0].muted).await;
    one.sends.remove(0);
    one.offer(None, &[]).await;
    let people = other.line.people(|all| all[0].sends.len() == 1).await;
    assert_eq!(people[0].sends[0].number, b);
    one.line.say(&Ask::Leave).await;
    other.line.people(|all| all.is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_sends_or_gets_what_they_may_not() {
    let relay = relay().await;
    let video = token::Grant {
        room: "room".into(),
        room_join: true,
        can_subscribe: Some(false),
        can_publish_sources: vec!["camera".into()],
        ..Default::default()
    };
    let claims = Claims { sub: "one".into(), video, ..Claims::default() };
    let token = Key::new(KEY, SECRET).unwrap().sign(&claims, 60);
    let mut one = Client::new(join_with(&relay, &token, None).await);
    let mut other = Client::new(join(&relay, "other").await);
    other.offer(Some(voice()), &[]).await;
    assert!(other.refused.is_empty());
    let there = one.line.people(|all| all.first().is_some_and(|one| !one.sends.is_empty())).await;

    let (mid, _) = one.offer(Some(voice()), &[]).await;
    assert_eq!(one.refused, [mid]);
    let (mid, _) = one.offer(None, &[]).await;
    let (_, gets) = one.offer(None, &[(&mid, there[0].sends[0].number)]).await;
    assert!(gets.is_empty());
    // Everybody is told of them, and of nothing that they send.
    let mut third = join(&relay, "third").await;
    let there = third.people(|all| all.len() == 2).await;
    assert!(there.iter().find(|one| one.who == "one").unwrap().sends.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_comes_back_is_told_everything_again() {
    let relay = relay().await;
    let mut other = Client::new(join(&relay, "other").await);
    other.offer(Some(voice()), &[]).await;
    let mut first = join_with(&relay, &token("one"), None).await;
    let (session, _) = first.session().await.unwrap();
    let mut second = join_with(&relay, &token("one"), Some(session.clone())).await;
    assert_eq!(second.session().await, Some((session.clone(), true)));
    assert_eq!(second.people(|_| true).await[0].sends.len(), 1);
    assert_eq!(first.over().await, None, "the old line just ends");
    // Without knowing that, they are somebody new.
    let mut third = join_with(&relay, &token("one"), Some("something".into())).await;
    let (new, back) = third.session().await.unwrap();
    assert!(new != session && !back);
    assert_eq!(second.over().await, Some(Why::Elsewhere));
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_asks_for_too_much_has_to_go() {
    let relay = relay().await;
    let mut good = join(&relay, "good").await;
    let sections = |many| "m=audio 9 X 1\r\na=recvonly\r\n".repeat(many);
    let offer = |sdp| Ask::Offer(Offer { sdp, ..Offer::default() });
    let names = |many| (0..many).map(|mid: usize| mid.to_string());
    let large = Sends { sizes: vec![[1, 1]; 99], ..voice() };
    let too_much = [
        offer(sections(limits::SECTIONS + 1)),
        offer("a=ssrc:1 cname:x\r\n".repeat(40_000)),
        Ask::Offer(Offer { gets: names(60_000).map(|mid| (mid, 1)).collect(), ..Offer::default() }),
        Ask::Offer(Offer { sends: [("0".into(), large)].into(), ..Offer::default() }),
        Ask::Look { sizes: names(60_000).map(|mid| (mid, [1, 1])).collect() },
        Ask::Mute { mid: "x".repeat(900_000), muted: true },
        Ask::Join { token: token("bad"), can: Vec::new(), session: None },
    ];
    for (index, ask) in too_much.into_iter().enumerate() {
        let mut bad = join(&relay, "bad").await;
        bad.say(&ask).await;
        assert_eq!(bad.ping().await, None, "{index}");
        assert!(good.ping().await.unwrap() < Duration::from_secs(1), "{index}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_does_not_say_who_they_are_is_told_why_not() {
    let relay = relay().await;
    let many = Ask::Join { token: token("bad"), can: vec!["x".into(); 99], session: None };
    for first in ["hello".to_owned(), to_string(&Ask::Ping).unwrap(), to_string(&many).unwrap()] {
        let mut bad = line(&relay).await;
        bad.say_text(first).await;
        assert_eq!(bad.over().await, Some(Why::Nonsense));
    }
    let mut long = line(&relay).await;
    long.say_text("x".repeat(limits::MESSAGE + 1)).await;
    assert!(matches!(long.over().await, None | Some(Why::Nonsense)));
    let bad = permission(KEY, "another secret that is long enough too", "room", "x").unwrap();
    assert_eq!(join_with(&relay, &bad, None).await.over().await, Some(Why::Refused));
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_held_up_by_somebody_who_never_stops_asking() {
    let relay = relay().await;
    let mut good = join(&relay, "good").await;
    let mut bad = join(&relay, "bad").await;
    let flood = tokio::spawn(async move {
        let sizes = (0..limits::SECTIONS).map(|mid| (mid.to_string(), [1, 1])).collect();
        let ask = Ask::Look { sizes };
        for _ in 0..20_000 {
            bad.say(&ask).await;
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
async fn whoever_was_put_out_stays_out() {
    let relay = relay().await;
    let mut line = join(&relay, "somebody").await;
    let fresh = |said| if let Tell::Token { token } = said { Some(token) } else { None };
    let fresh = line.hear(fresh).await.unwrap();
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
    assert_eq!(line.over().await, Some(Why::Removed));
    assert_eq!(join_with(&relay, &fresh, None).await.over().await, Some(Why::Refused));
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
    assert_eq!(join_with(&relay, &token("another"), None).await.over().await, Some(Why::Full));
}
