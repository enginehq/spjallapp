//! Calls by link, through real servers on this machine: between two apps, and between the app and a
//! real browser.

mod browser;
mod together;

use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use base64::prelude::{BASE64_STANDARD, Engine};
use browser::{Browser, Page};
use futures_util::StreamExt;
use livekit::prelude::*;
use livekit::webrtc::prelude::{
    I420Buffer, VideoBuffer, VideoFrame, VideoResolution, VideoRotation,
};
use livekit::webrtc::video_source::RtcVideoSource;
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use matrix_sdk::reqwest;
use serde_json::{Value, json};
use spjallapp_meet::call::VideoKind;
use spjallapp_meet::call::test_screen::Screen;
use spjallapp_meet::link::*;
use spjallapp_meet::*;
use together::{
    Alone, Person, Stubborn, arrives, connects_anew, is_negative, is_off, is_sharp, is_silent,
    listen, loudness, servers, tone,
};
use tokio::runtime::Handle;
use tokio::sync::Notify;

const PATIENCE: Duration = Duration::from_secs(40);

/// Somebody in the call of a link, with the app.
struct Guest {
    name: &'static str,
    call: LinkCall,
    news: Arc<Notify>,
}

impl Guest {
    fn new(name: &'static str, link: &CallLink, muted: bool, camera: bool) -> Self {
        Self::with(name, link, muted, camera, Arc::new(MadeUp::default()))
    }

    fn with(
        name: &'static str,
        link: &CallLink,
        muted: bool,
        camera: bool,
        media: Arc<dyn Media>,
    ) -> Self {
        let news = Arc::new(Notify::new());
        let wake = news.clone();
        let options = LinkOptions {
            name: name.into(),
            muted,
            camera,
            media,
            wake: Box::new(move || wake.notify_one()),
        };
        Self { name, call: LinkCall::join(&Handle::current(), link.clone(), options), news }
    }

    async fn sees<T>(&self, what: &str, mut look: impl FnMut(&LinkView) -> Option<T>) -> T {
        let found = async {
            loop {
                if let Some(found) = look(&self.call.view()) {
                    return found;
                }
                self.news.notified().await;
            }
        };
        match tokio::time::timeout(PATIENCE, found).await {
            Ok(found) => found,
            Err(_) => panic!("{} waited in vain for {what}: {:#?}", self.name, self.call.view()),
        }
    }

    /// Somebody by the name they gave.
    async fn finds<T>(&self, who: &str, what: &str, look: impl Fn(&Somebody) -> Option<T>) -> T {
        self.sees(&format!("{what} of {who}"), |view| {
            let current = view.current.as_ref()?;
            let named =
                |them: &&Somebody| view.names.get(&them.person).is_some_and(|n| &**n == who);
            look(current.people.iter().find(named)?)
        })
        .await
    }

    async fn video(&self, who: &str, kind: VideoKind) -> Video {
        self.finds(who, "the picture", |them| {
            if kind == VideoKind::Camera { them.camera.clone() } else { them.screen.clone() }
        })
        .await
    }

    async fn is_alone(&self) {
        self.sees("to be alone", |view| (view.current.as_ref()?.people.len() == 1).then_some(()))
            .await;
    }

    async fn ended(&self) -> LinkWhy {
        self.sees("the end", |view| view.current.is_none().then(|| view.ended.clone())?).await
    }

    /// What really comes out of `who`'s microphone, for three seconds.
    async fn listens(&self, who: &str) -> Vec<f32> {
        self.finds(who, "the voice", |them| (!them.muted && them.link == Link::Ok).then_some(()))
            .await;
        let voice = voice(self.call.call().unwrap().room(), who).expect("a track with the voice");
        let sound = listen(voice.rtc_track(), Duration::from_secs(3)).await;
        assert!(sound.len() > 2 * 48_000, "only {} samples of {who} came", sound.len());
        sound
    }

    /// The connection, once there is one.
    async fn line(&self) -> Arc<spjallapp_meet::call::Call> {
        self.sees("the call", |_| self.call.call()).await
    }

    /// Waits until the tone of `who` comes out here. After a new connection it is another track.
    async fn hears(&self, who: &str) {
        let line = self.line().await;
        let heard = async {
            loop {
                let voice = voice(line.room(), who);
                let Some(voice) = voice else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                let sound = listen(voice.rtc_track(), Duration::from_millis(700)).await;
                if loudness(&sound) > 0.05 && tone(&sound) > 0.9 {
                    return;
                }
            }
        };
        let in_time = tokio::time::timeout(PATIENCE, heard).await.is_ok();
        assert!(in_time, "{} does not hear {who}", self.name);
    }

    /// Nothing comes out of the microphone of `who`, whatever is said of it.
    async fn hears_nothing(&self, who: &str) {
        let voice = voice(self.call.call().unwrap().room(), who).expect("a track with the voice");
        is_silent(&voice.rtc_track()).await;
    }

    /// What they are told of their own microphone.
    async fn is_muted(&self, muted: bool) {
        let what = if muted { "the microphone off" } else { "the microphone on" };
        self.sees(what, |view| (view.current.as_ref()?.muted == muted).then_some(())).await;
    }
}

fn voice(room: &Room, who: &str) -> Option<RemoteAudioTrack> {
    let person = room.remote_participants().into_values().find(|person| person.name() == who)?;
    person.track_publications().into_values().find_map(|one| match one.track() {
        Some(RemoteTrack::Audio(track)) => Some(track),
        _ => None,
    })
}

/// The tone of `MadeUp`.
const TONE: f32 = 400.0;

/// The servers, an account and a link it made.
async fn anna_makes_a_link() -> Option<(Alone, Person, Links, CallLink)> {
    let servers = servers()?;
    let anna = Person::new("anna", &servers).await;
    let client = anna.chat.client().borrow().clone().unwrap();
    let links = Links::new(client, Some(&servers.links)).unwrap();
    let (link, until) = links.make(A_DAY).await.expect("a link");
    let left = until - spjallapp_meet::call::now_us() / 1000;
    assert!((86_000_000..=86_400_000).contains(&left), "{left}");
    Some((servers, anna, links, link))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_apps() {
    let Some((mut servers, _anna, links, link)) = anna_makes_a_link().await else { return };
    // Bjorn got it in a letter.
    let sent = CallLink::read(&link.address()).unwrap();
    let anna = Guest::new("Anna", &link, false, true);
    let bjorn = Guest::new("Björn", &sent, false, false);
    let (hers, his) = tokio::join!(anna.listens("Björn"), bjorn.listens("Anna"));
    assert!(tone(&hers) > 0.9 && tone(&his) > 0.9);
    is_sharp("Björn", &bjorn.video("Anna", VideoKind::Camera).await).await;
    assert_eq!(anna.call.view().current.unwrap().chat, link.chat());

    bjorn.call.ask(CallAsk::Share(true));
    is_sharp("Anna", &anna.video("Björn", VideoKind::Screen).await).await;
    bjorn.call.ask(CallAsk::Mute(true));
    anna.finds("Björn", "the silence", |them| them.muted.then_some(())).await;
    anna.call.ask(CallAsk::Camera(false));
    bjorn.finds("Anna", "no camera", |them| them.camera.is_none().then_some(())).await;
    bjorn.call.ask(CallAsk::Mute(false));
    assert!(tone(&anna.listens("Björn").await) > 0.9);

    // The call goes on without the server for links, which knows them all when it comes back.
    servers.stop_links();
    assert!(matches!(links.end(&link).await, Err(LinkWhy::Failed(_))));
    assert!(tone(&anna.listens("Björn").await) > 0.9);
    servers.start_links().unwrap();

    bjorn.call.stop().await;
    anna.is_alone().await;
    let bjorn = Guest::new("Björn", &link, true, false);
    anna.finds("Björn", "being back", |_| Some(())).await;

    links.end(&link).await.unwrap();
    let ended = tokio::join!(anna.ended(), bjorn.ended());
    assert_eq!(ended, (LinkWhy::Over, LinkWhy::Over));
    assert_eq!(Guest::new("Dora", &link, false, false).ended().await, LinkWhy::Over);
    assert_eq!(links.end(&link).await, Err(LinkWhy::Over));
}

/// A link that runs out ends its call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_runs_out() {
    let Some((_servers, _anna, links, _)) = anna_makes_a_link().await else { return };
    let (link, until) = links.make(Duration::from_secs(12)).await.unwrap();
    let anna = Guest::new("Anna", &link, false, false);
    anna.sees("when it ends", |view| (view.until == Some(until)).then_some(())).await;
    assert_eq!(anna.ended().await, LinkWhy::Over);
    let late = (spjallapp_meet::call::now_us() / 1000) as i64 - until as i64;
    assert!((0..8000).contains(&late), "{late} ms");
}

/// Somebody who got a permission and does not encrypt, as an app would be that wants to be heard
/// by those who think that nobody else can be in the call.
async fn plain(
    link: &CallLink,
    servers: &Alone,
) -> (Room, tokio::sync::mpsc::UnboundedReceiver<RoomEvent>) {
    let id = link.address();
    let id = id.split("/call/").nth(1).unwrap().split('#').next().unwrap();
    let got = reqwest::Client::new()
        .post(format!("{}/call/api/join", servers.links))
        .header("content-type", "application/json")
        .body(json!({ "id": id, "name": "Loki" }).to_string())
        .send()
        .await
        .unwrap();
    let got: Value = serde_json::from_slice(&got.bytes().await.unwrap()).unwrap();
    let token = got["token"].as_str().unwrap();
    let (room, events) =
        Room::connect(&servers.calls, token, RoomOptions::default()).await.unwrap();
    let sound = MadeUp::default().sound().unwrap();
    let source = |source| livekit::options::TrackPublishOptions { source, ..Default::default() };
    let voice = LocalAudioTrack::create_audio_track("microphone", sound.source.clone());
    let me = room.local_participant();
    me.publish_track(LocalTrack::Audio(voice), source(TrackSource::Microphone)).await.unwrap();
    let pictures = NativeVideoSource::new(VideoResolution { width: 640, height: 360 }, false);
    let source_of = RtcVideoSource::Native(pictures.clone());
    let picture = LocalVideoTrack::create_video_track("camera", source_of);
    tokio::spawn(async move {
        for i in 0u32.. {
            let mut buffer = I420Buffer::new(640, 360);
            buffer.data_mut().0.fill(i as u8);
            pictures.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buffer));
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    });
    me.publish_track(LocalTrack::Video(picture), source(TrackSource::Camera)).await.unwrap();
    // It is sent for as long as the test takes.
    std::mem::forget(sound);
    // More than was given is refused. The server says nothing about data: see who gets it.
    let data = DataPacket { payload: b"hello".to_vec(), reliable: true, ..Default::default() };
    me.publish_data(data).await.expect("data on its way to the server");
    let second =
        LocalAudioTrack::create_audio_track("else", MadeUp::default().sound().unwrap().source);
    let other = me.publish_track(LocalTrack::Audio(second), source(TrackSource::ScreenshareAudio));
    let other = tokio::time::timeout(PATIENCE, other).await.expect("an answer from the server");
    let no = other.expect_err("it may send something it was not given").to_string();
    println!("a second sound: {no}");
    assert!(no.contains("NOT_ALLOWED"), "{no}");
    (room, events)
}

/// How many pictures of `who` come out that `show` what was sent, and how much comes in. The first
/// bytes of a VP8 picture are not encrypted, so now and then a decoder takes the rest for a picture
/// too, and makes noise of it.
async fn watch_plain(
    room: &Room,
    who: &str,
    wait: Duration,
    shows: impl Fn(&I420Buffer) -> bool,
) -> (usize, u64) {
    let track = room
        .remote_participants()
        .into_values()
        .find(|person| person.name() == who)
        .and_then(|person| {
            person.track_publications().into_values().find_map(|one| match one.track() {
                Some(RemoteTrack::Video(track)) => Some(track),
                _ => None,
            })
        })
        .expect("a track with the picture");
    let mut frames = NativeVideoStream::new(track.rtc_track());
    let mut seen = 0;
    let _ = tokio::time::timeout(wait, async {
        while let Some(frame) = frames.next().await {
            seen += usize::from(shows(&frame.buffer.to_i420()));
        }
    })
    .await;
    (seen, received(track.get_stats().await.unwrap()))
}

fn received(stats: Vec<livekit::webrtc::stats::RtcStats>) -> u64 {
    let bytes = stats.into_iter().map(|one| match one {
        livekit::webrtc::stats::RtcStats::InboundRtp(r) => r.inbound.bytes_received,
        _ => 0,
    });
    bytes.sum()
}

/// How like the page of `MadeUp` a picture of any size is, wherever that page had scrolled to: 1 is
/// the same, and 0 has nothing in common.
fn likeness(picture: &I420Buffer) -> f64 {
    static PAGES: OnceLock<Vec<Vec<f64>>> = OnceLock::new();
    let pages = PAGES.get_or_init(|| {
        let sent = Screen::new(1280, 720);
        // It stands still in the first half of every 240, and in the other half it scrolls by half
        // a field from one of these to the next.
        let scrolling = (0..960).step_by(2).filter(|id| id % 240 >= 120);
        scrolling.map(|id| fields(sent.frame(id).0, 1280, 1280)).collect()
    });
    let width = picture.width() as usize;
    assert_eq!(picture.height() as usize * 16, width * 9);
    let seen = fields(picture.data().0, picture.strides().0 as usize, width);
    let like = |page: &Vec<f64>| page.iter().zip(&seen).map(|(a, b)| a * b).sum::<f64>();
    pages.iter().map(like).fold(0.0, f64::max)
}

/// The mean of each small field, so that the size of the picture does not matter, and all of them
/// so that two pictures times each other give how like they are.
fn fields(luma: &[u8], stride: usize, width: usize) -> Vec<f64> {
    let side = 16 * width / 1280;
    let mut fields = Vec::new();
    for y in 0..720 / 16 {
        for x in 0..1280 / 16 {
            let rows = (0..side).map(|dy| &luma[(y * side + dy) * stride + x * side..][..side]);
            fields.push(rows.flatten().map(|b| f64::from(*b)).sum::<f64>());
        }
    }
    let mean = fields.iter().sum::<f64>() / fields.len() as f64;
    fields.iter_mut().for_each(|field| *field -= mean);
    let size = fields.iter().map(|field| field * field).sum::<f64>().sqrt().max(1e-9);
    fields.iter_mut().for_each(|field| *field /= size);
    fields
}

/// Whether most of it is the plain ground that a browser's made-up camera has.
fn is_browsers(picture: &I420Buffer) -> bool {
    let luma = picture.data().0;
    luma.iter().filter(|b| **b < 6).count() * 2 > luma.len()
}

/// The id is right and the secret is not, as for somebody who runs the server.
fn guess(link: &CallLink) -> CallLink {
    let address = link.address();
    let id = address.split('#').next().unwrap();
    CallLink::read(&format!("{id}#{}", "A".repeat(43))).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_secret_nothing_is_heard_or_seen() {
    let Some((servers, _anna, _links, link)) = anna_makes_a_link().await else { return };
    let anna = Guest::new("Anna", &link, false, true);
    let guesser = Guest::new("Guesser", &guess(&link), false, true);
    let mut news = anna.line().await.room().subscribe();
    let (loki, _events) = plain(&link, &servers).await;

    guesser
        .finds("Anna", "the lock", |them| (them.link == Link::WaitingForKey).then_some(()))
        .await;
    anna.finds("Guesser", "the lock", |them| (them.link == Link::WaitingForKey).then_some(()))
        .await;
    anna.finds("Loki", "being there", |them| (them.camera.is_none() && them.muted).then_some(()))
        .await;

    // With the link it is what Anna sends.
    let bjorn = Guest::new("Björn", &link, true, false);
    let like = likeness(&next(&bjorn.video("Anna", VideoKind::Camera).await).await);
    println!("with the key: {like:.2} like what was sent");
    assert!(like > 0.7);
    // Without it everything arrives as well, and nothing comes out of it.
    let shows = |picture: &I420Buffer| {
        let like = likeness(picture);
        println!("a picture came out without a key: {like:.2} like what was sent");
        like > 0.5
    };
    let (seen, bytes) = watch_plain(&loki, "Anna", Duration::from_secs(6), shows).await;
    println!("without a key: {bytes} bytes came and {seen} pictures");
    assert!(bytes > 50_000, "nothing came, so this says nothing");
    assert_eq!(seen, 0);
    let heard = voice(&loki, "Anna").expect("a track with the voice");
    let before = received(heard.get_stats().await.unwrap());
    let sound = listen(heard.rtc_track(), Duration::from_secs(3)).await;
    let bytes = received(heard.get_stats().await.unwrap()) - before;
    println!("without a key: {bytes} bytes of sound came, and {} samples", sound.len());
    assert!(bytes > 3_000, "nothing came, so this says nothing");
    assert!(tone(&sound) < 0.2, "the voice can be heard");
    let (seen, bytes) =
        watch_plain(guesser.call.call().unwrap().room(), "Anna", Duration::from_secs(6), shows)
            .await;
    assert!(bytes > 50_000 && seen == 0, "{bytes} {seen}");
    // And the other way around, although all of Loki's could be played as it is.
    let view = anna.call.view();
    let others = view.current.as_ref().unwrap().people.iter();
    for person in others.filter(|them| view.names[&them.person].as_ref() != "Björn" && !them.mine)
    {
        assert!(person.camera.is_none() && !person.speaking, "{person:?}");
    }
    // By now what Loki sent beside that would have come.
    while let Ok(event) = news.try_recv() {
        assert!(!matches!(event, RoomEvent::DataReceived { .. }), "{event:?}");
    }
}

/// When the connection has to be made from scratch, LiveKit sends everything anew.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_microphone_obeys_after_a_new_connection() {
    let Some((_servers, _anna, _links, link)) = anna_makes_a_link().await else { return };
    let anna = Guest::new("Anna", &link, false, true);
    let bjorn = Guest::new("Björn", &link, true, false);
    bjorn.hears("Anna").await;
    let line = anna.line().await;
    let mute = |off| anna.call.ask(CallAsk::Mute(off));

    println!("off afterwards");
    connects_anew(&line, || {}).await;
    bjorn.hears("Anna").await;
    mute(true);
    bjorn.hears_nothing("Anna").await;
    mute(false);
    bjorn.hears("Anna").await;

    println!("off before");
    mute(true);
    anna.is_muted(true).await;
    connects_anew(&line, || {}).await;
    let hears = bjorn.line().await;
    is_silent(&arrives(&hears, &line).await).await;
    assert!(is_off(&line), "it is on, and the window says it is off");
    mute(false);
    bjorn.hears("Anna").await;

    println!("off in between");
    connects_anew(&line, || mute(true)).await;
    anna.is_muted(true).await;
    is_silent(&arrives(&hears, &line).await).await;
    assert!(is_off(&line), "it is on, and the window says it is off");
    mute(false);
    bjorn.hears("Anna").await;

    println!("the camera");
    is_sharp("Björn", &bjorn.video("Anna", VideoKind::Camera).await).await;
    connects_anew(&line, || anna.call.ask(CallAsk::Camera(false))).await;
    bjorn.finds("Anna", "no camera", |them| them.camera.is_none().then_some(())).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(line.local().track_publications().len(), 1, "only the microphone");
    anna.call.ask(CallAsk::Camera(true));
    is_sharp("Björn", &bjorn.video("Anna", VideoKind::Camera).await).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_microphone_that_works_later() {
    let Some((_servers, _anna, _links, link)) = anna_makes_a_link().await else { return };
    let media = Arc::new(Stubborn::default());
    media.fails.store(2, Ordering::SeqCst);
    let anna = Guest::new("Anna", &link, true, false);
    let bjorn = Guest::with("Björn", &link, false, false, media.clone());
    let trouble = |view: &LinkView| view.current.as_ref()?.trouble.clone();
    for left in [1, 0] {
        // Or it would be the trouble of the time before.
        while media.fails.load(Ordering::SeqCst) > left {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        bjorn.sees("what is wrong", trouble).await;
        bjorn.is_muted(true).await;
        anna.finds("Björn", "the silence", |them| them.muted.then_some(())).await;
        bjorn.call.ask(CallAsk::Dismiss);
        bjorn.call.ask(CallAsk::Mute(false));
    }
    bjorn.is_muted(false).await;
    assert_eq!(trouble(&bjorn.call.view()), None);
    anna.hears("Björn").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_camera_in_the_middle_of_a_call() {
    let Some((_servers, _anna, _links, link)) = anna_makes_a_link().await else { return };
    let media = Arc::new(MadeUp::default());
    let anna = Guest::with("Anna", &link, true, true, media.clone());
    let bjorn = Guest::new("Björn", &link, true, false);
    let old = bjorn.video("Anna", VideoKind::Camera).await;
    is_negative("Björn", &old, false).await;
    media
        .choose(Chosen { camera: Some(media.found().cameras[1].id.clone()), ..Default::default() });
    anna.call.ask(CallAsk::OtherCamera);
    let new = |them: &Somebody| them.camera.clone().filter(|video| video.id != old.id);
    let new = bjorn.finds("Anna", "the other camera", new).await;
    is_negative("Björn", &new, true).await;
}

/// Stands between somebody and the call's server, and notes in which order they ask for tracks.
/// The first of what they ask is kept from the server: LiveKit 1.14.1 now and then stops listening
/// to somebody who changes their mind some hundred times in half a second.
async fn listens_in(calls: &str, kept: usize) -> (String, Arc<std::sync::Mutex<Vec<bool>>>) {
    use livekit_protocol::{SignalRequest, signal_request};
    use prost::Message as _;
    use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
    let place = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("ws://{}", place.local_addr().unwrap());
    let (calls, asked) = (calls.to_owned(), Arc::new(std::sync::Mutex::new(Vec::new())));
    let noted = asked.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = place.accept().await {
            let mut on = None;
            #[allow(clippy::result_large_err)]
            let look = |request: &Request, answer: Response| -> Result<Response, ErrorResponse> {
                let mut next = format!("{calls}{}", request.uri()).into_client_request().unwrap();
                if let Some(who) = request.headers().get("authorization") {
                    next.headers_mut().insert("authorization", who.clone());
                }
                on = Some(next);
                Ok(answer)
            };
            let Ok(here) = tokio_tungstenite::accept_hdr_async(stream, look).await else {
                continue;
            };
            let (there, _) = tokio_tungstenite::connect_async(on.unwrap()).await.unwrap();
            let ((to_here, from_here), (to_there, from_there)) = (here.split(), there.split());
            let noted = noted.clone();
            let from_here = from_here.filter(move |message| {
                let mut pass = true;
                if let Ok(Message::Binary(bytes)) = message {
                    let request = SignalRequest::decode(&**bytes).unwrap();
                    if let Some(signal_request::Message::Subscription(what)) = request.message {
                        let mut noted = noted.lock().unwrap();
                        noted.push(what.subscribe);
                        pass = noted.len() > kept;
                    }
                }
                std::future::ready(pass)
            });
            tokio::spawn(from_here.forward(to_there));
            tokio::spawn(from_there.forward(to_here));
        }
    });
    (address, asked)
}

/// A track that does not come is given up and asked for anew. The other way around the last word
/// would be that it is not wanted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_said_of_a_track_is_said_in_order() {
    let Some((mut servers, _anna, _links, link)) = anna_makes_a_link().await else { return };
    let (loki, _events) = plain(&link, &servers).await;
    let token = {
        // Another place in the same call.
        let id = link.address();
        let id = id.split("/call/").nth(1).unwrap().split('#').next().unwrap().to_owned();
        let got = reqwest::Client::new()
            .post(format!("{}/call/api/join", servers.links))
            .header("content-type", "application/json")
            .body(json!({ "id": id, "name": "Dora" }).to_string())
            .send();
        let got: Value =
            serde_json::from_slice(&got.await.unwrap().bytes().await.unwrap()).unwrap();
        got["token"].as_str().unwrap().to_owned()
    };
    servers.stop_links();
    // Two tracks, off and on. Of the last round the server hears.
    const ROUNDS: usize = 200;
    let (address, asked) = listens_in(&servers.calls, (ROUNDS - 1) * 4).await;
    let mut options = RoomOptions::default();
    options.auto_subscribe = false;
    let (room, _news) = Room::connect(&address, &token, options).await.unwrap();
    let there = room.remote_participants();
    let theirs = there.get(&loki.local_participant().identity()).expect("Loki");
    let both = async {
        while theirs.track_publications().len() < 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(PATIENCE, both).await.expect("the tracks of Loki");
    let tracks: Vec<_> = theirs.track_publications().into_values().collect();
    let mut said = Vec::new();
    for _ in 0..ROUNDS {
        for wanted in [false, true] {
            // One after the other, as one person is told of both.
            for track in &tracks {
                track.set_subscribed(wanted);
                said.push(wanted);
            }
        }
    }
    let all = async {
        while asked.lock().unwrap().len() < said.len() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(PATIENCE, all).await.expect("everything to be said");
    assert!(*asked.lock().unwrap() == said, "it was said in another order");
    // And then both come.
    let come = async {
        while !tracks.iter().all(|track| track.track().is_some()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(PATIENCE, come).await.expect("the tracks");
}

/// What a browser says of the first voice that is played: how loud it is, and which tone.
const HEARD: &str = r#"(async () => {
    const element = document.querySelector("audio");
    if (!element?.srcObject) return null;
    const context = new AudioContext();
    await context.resume();
    const analyser = context.createAnalyser();
    analyser.fftSize = 8192;
    context.createMediaStreamSource(element.srcObject).connect(analyser);
    await new Promise((done) => setTimeout(done, 700));
    const levels = new Float32Array(analyser.frequencyBinCount);
    analyser.getFloatFrequencyData(levels);
    const top = levels.indexOf(Math.max(...levels));
    const found = { tone: (top * context.sampleRate) / analyser.fftSize, level: levels[top] };
    await context.close();
    return found.level > -60 ? found : null;
})()"#;

/// The brightness of what a video shows, at its own size.
const SEEN: &str = r#"((selector) => {
    const video = document.querySelector(selector);
    if (!video || video.hidden || video.readyState < 2 || video.videoWidth !== 1280) return null;
    const canvas = new OffscreenCanvas(1280, 720);
    const context = canvas.getContext("2d");
    context.drawImage(video, 0, 0);
    const { data } = context.getImageData(0, 0, 1280, 720);
    let text = "";
    for (let i = 0; i < data.length; i += 4) {
        // Back to the brightness of the picture as it was sent.
        const bright = 0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2];
        text += String.fromCharCode(Math.round(16 + (bright * 219) / 255));
    }
    return btoa(text);
})"#;

/// How like what the app sent the picture in the browser is, in decibels. The browser does not say
/// which picture it is, so it is compared with all that it could be.
async fn sharp_in(page: &mut Page, selector: &str) -> f64 {
    let made = Screen::new(1280, 720);
    let mut best = 0f64;
    for _ in 0..5 {
        let shown = page.until("a picture", &format!("{SEEN}({selector:?})")).await;
        let luma = BASE64_STANDARD.decode(shown.as_str().unwrap()).unwrap();
        for id in 0..1200 {
            best = best.max(made.sharpness(id, &luma, 1280, false));
        }
        if best > 25.0 {
            break;
        }
    }
    best
}

/// The colours in the middle of the left and the right half of the next picture.
async fn halves(video: &Video) -> [(u8, u8, u8); 2] {
    let picture = next(video).await;
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let (luma, u, v) = picture.data();
    let (sl, su, sv) = picture.strides();
    [w / 4, w * 3 / 4].map(|x| {
        let y = h / 2;
        let half = |stride: u32| y / 2 * stride as usize + x / 2;
        (luma[y * sl as usize + x], u[half(su)], v[half(sv)])
    })
}

async fn next(video: &Video) -> I420Buffer {
    let mut frames = NativeVideoStream::new(video.track.clone());
    let next = async {
        // The first ones may be small.
        for _ in 0..20 {
            frames.next().await.expect("a picture");
        }
        frames.next().await.expect("a picture").buffer.to_i420()
    };
    tokio::time::timeout(PATIENCE, next).await.expect("pictures")
}

/// Instead of the browser's own choice of screens: a picture of our own, red and blue, that moves.
/// The screen of this machine is never looked at.
const SCREEN: &str = r##"if (navigator.mediaDevices) navigator.mediaDevices.getDisplayMedia = async () => {
    const canvas = document.createElement("canvas");
    [canvas.width, canvas.height] = [1280, 720];
    const context = canvas.getContext("2d");
    let i = 0;
    setInterval(() => {
        context.fillStyle = "#f00";
        context.fillRect(0, 0, 640, 720);
        context.fillStyle = "#00f";
        context.fillRect(640, 0, 640, 720);
        context.fillStyle = "#fff";
        context.fillRect((i++ * 8) % 1280, 20, 60, 60);
    }, 50);
    return canvas.captureStream(20);
};"##;

/// Joins with nothing but the keyboard.
async fn joins(page: &mut Page, link: &CallLink, name: &str) {
    page.open(&link.address()).await;
    page.until("the field for the name", "document.activeElement?.id === 'name'").await;
    page.write(name).await;
    page.enter().await;
    page.until("the call", "document.querySelector('main').className === 'call'").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_app_and_a_browser() {
    let Some((servers, _anna, links, link)) = anna_makes_a_link().await else { return };
    let Some(browser) = Browser::start().await else { return };
    let mut page = browser.page().await;
    page.tell("Page.addScriptToEvaluateOnNewDocument", json!({ "source": SCREEN })).await;
    page.looks(1280, 800, "en-GB", "light").await;
    let anna = Guest::new("Anna", &link, false, true);

    page.open(&link.address()).await;
    page.until("the field for the name", "document.activeElement?.id === 'name'").await;
    page.write("Dóra Einarsdóttir").await;
    page.picture("lobby-light").await;
    page.press("Turn microphone on").await;
    page.press("Turn camera on").await;
    page.until("the own picture", "document.querySelector('video').videoWidth > 0").await;
    page.picture("lobby-camera-light").await;
    page.press("Join").await;
    page.until("the call", "document.querySelector('main').className === 'call'").await;

    // The browser hears and sees the app.
    let heard = page.until("the voice of Anna", HEARD).await;
    println!("the browser hears {heard}");
    assert!((heard["tone"].as_f64().unwrap() - f64::from(TONE)).abs() < 12.0, "{heard}");
    let theirs = "[aria-label^='Anna'] video";
    page.until(
        "the camera of Anna",
        &format!("document.querySelector(\"{theirs}\")?.videoWidth > 0"),
    )
    .await;
    anna.call.ask(CallAsk::Share(true));
    let sharp = sharp_in(&mut page, ".tile.screen video").await;
    println!("the browser sees a shared screen at {sharp:.1} dB");
    assert!(sharp > 25.0);
    page.picture("call-light").await;

    // The app hears and sees the browser. The browser's own made-up sound is a beep each second,
    // and its picture is green.
    let sound = anna.listens("Dóra Einarsdóttir").await;
    println!("the app hears the browser at {:.4}", loudness(&sound));
    assert!(loudness(&sound) > 0.003);
    let camera = anna.video("Dóra Einarsdóttir", VideoKind::Camera).await;
    let [(luma, u, v), _] = halves(&camera).await;
    println!("the app sees the camera of the browser: {luma} {u} {v}");
    assert!(u < 110 && v < 110, "not green: {luma} {u} {v}");
    assert!(is_browsers(&next(&camera).await));
    page.press("Share screen").await;
    let screen = anna.video("Dóra Einarsdóttir", VideoKind::Screen).await;
    let [left, right] = halves(&screen).await;
    page.picture("sharing-light").await;
    println!("the app sees the screen of the browser: {left:?} and {right:?}");
    assert!(left.2 > 200 && right.1 > 200, "{left:?} {right:?}");

    page.press("Stop sharing").await;
    page.press("Turn microphone off").await;
    page.press("Turn camera off").await;
    anna.finds("Dóra Einarsdóttir", "the silence", |them| {
        (them.muted && them.camera.is_none() && them.screen.is_none()).then_some(())
    })
    .await;
    page.press("Turn microphone on").await;
    assert!(loudness(&anna.listens("Dóra Einarsdóttir").await) > 0.003);

    // Nothing went anywhere else, and the secret went nowhere.
    let (_, secret) =
        link.address().split_once('#').map(|(a, b)| (a.to_owned(), b.to_owned())).unwrap();
    for address in &page.asked {
        assert!(
            address.starts_with(&servers.links)
                || address.starts_with(&servers.calls)
                || address == "about:blank",
            "{address}"
        );
        assert!(!address.contains(&secret), "{address}");
    }
    let kept = page
        .run("JSON.stringify([localStorage.length, sessionStorage.length, document.cookie])")
        .await;
    assert_eq!(kept, "[0,0,\"\"]");
    assert_eq!(page.complaints, Vec::<String>::new());

    links.end(&link).await.unwrap();
    page.until("the end", "document.querySelector('h1').textContent === 'This link is over'").await;
    page.picture("over-light").await;
    assert_eq!(anna.ended().await, LinkWhy::Over);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_browser_among_strangers() {
    let Some((servers, _anna, _links, link)) = anna_makes_a_link().await else { return };
    let Some(browser) = Browser::start().await else { return };
    let (mut dora, mut einar) = (browser.page().await, browser.page().await);
    dora.looks(390, 780, "is-IS,is;q=0.9", "dark").await;
    einar.looks(1100, 760, "is", "dark").await;

    // A link that lost its end, and one that never was.
    dora.open(link.address().split('#').next().unwrap()).await;
    dora.until(
        "the reason",
        "document.querySelector('h1').textContent === 'Hlekkurinn er ekki heill'",
    )
    .await;
    let place = link.address().split("/call/").next().unwrap().to_owned();
    let never = format!("{place}/call/{}#{}", "A".repeat(22), "A".repeat(43));
    dora.open(&never).await;
    dora.until(
        "the reason",
        "document.querySelector('h1').textContent === 'Þessi hlekkur gildir ekki lengur'",
    )
    .await;
    dora.picture("over-phone-dark-is").await;

    // Nothing is sent before it is asked for.
    joins(&mut dora, &link, "Dóra").await;
    dora.until(
        "being alone",
        "document.querySelector('.note').textContent === 'Enginn annar er kominn'",
    )
    .await;
    joins(&mut einar, &link, "Einar").await;
    for page in [&mut dora, &mut einar] {
        page.press("Kveikja á myndavél").await;
        page.press("Kveikja á hljóðnema").await;
    }
    // Two browsers see each other.
    dora.until("Einar", "document.querySelector('[aria-label=\"Einar\"] video')?.videoWidth > 0")
        .await;
    einar
        .until("Dora", "document.querySelector('[aria-label=\"Dóra\"] video')?.videoWidth > 0")
        .await;

    let guesser = Guest::new("Guesser", &guess(&link), false, true);
    let (loki, _events) = plain(&link, &servers).await;
    let locked = |who: &str| {
        format!(
            "document.querySelector('[aria-label*=\"{who}\"][aria-label*=\"Ekki hægt að lesa\"]')"
        )
    };
    for who in ["Loki", "Guesser"] {
        dora.until("the lock", &format!("!!{}", locked(who))).await;
    }
    // Long enough to be looked at again.
    tokio::time::sleep(Duration::from_secs(5)).await;
    for who in ["Loki", "Guesser"] {
        let width = dora.run(&format!("{}?.querySelector('video').videoWidth", locked(who))).await;
        assert_eq!(width, 0, "{who} is not locked, or something is seen");
    }
    guesser.call.stop().await;
    // One voice is played, and it is Einar's.
    dora.until(
        "one voice",
        "[...document.querySelectorAll('audio')].filter((one) => one.srcObject).length === 1",
    )
    .await;
    // They get what the browsers send, and can make nothing of it.
    let (seen, bytes) = watch_plain(&loki, "Einar", Duration::from_secs(5), is_browsers).await;
    println!("without a key: {bytes} bytes came and {seen} pictures");
    assert!(bytes > 50_000 && seen == 0, "{bytes} {seen}");

    let anna = Guest::new("Anna", &link, false, true);
    anna.call.ask(CallAsk::Share(true));
    einar.until("the screen", "document.querySelector('.tile.screen video')?.videoWidth > 0").await;
    dora.until("the screen", "document.querySelector('.tile.screen video')?.videoWidth > 0").await;
    einar.picture("call-dark-is").await;
    dora.picture("call-phone-dark-is").await;

    dora.press("Leggja á").await;
    dora.until("the end", "document.querySelector('h1').textContent === 'Þú fórst úr símtalinu'")
        .await;
    anna.sees("Dora to be gone", |view| (view.current.as_ref()?.people.len() == 3).then_some(()))
        .await;
    // Whoever is left gets the room, although they stand in the same order.
    let width =
        "document.querySelector('[aria-label=\"Einar\"], [aria-label^=\"Þú\"]').offsetWidth";
    let beside = einar.run(width).await.as_f64().unwrap();
    anna.call.ask(CallAsk::Share(false));
    einar.until("more room", &format!("{width} > {} * 1.3", beside)).await;

    dora.press("Koma aftur").await;
    dora.until("the lobby", "document.activeElement?.id === 'name'").await;
    dora.picture("lobby-phone-dark-is").await;
}

/// The part of the page that encrypts is a program of its own, and can fail on its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_browser_that_cannot_encrypt_does_not_stay() {
    let Some((_servers, _anna, _links, link)) = anna_makes_a_link().await else { return };
    let Some(browser) = Browser::start().await else { return };
    let mut page = browser.page().await;
    page.looks(1100, 760, "en-GB", "light").await;
    let keep = "const Made = Worker; window.Worker = class extends Made { \
        constructor(file, how) { super(window.missing ?? file, how); window.made = this; } };";
    page.tell("Page.addScriptToEvaluateOnNewDocument", json!({ "source": keep })).await;
    let says = |what: &str| format!("document.querySelector('h1').textContent === '{what}'");

    // It does not begin.
    page.open(&link.address()).await;
    page.until("the field for the name", "document.activeElement?.id === 'name'").await;
    page.write("Dóra").await;
    page.press("Turn camera on").await;
    page.until("the own picture", "document.querySelector('video').videoWidth > 0").await;
    page.run("window.camera = document.querySelector('video').srcObject.getTracks()[0]; 0").await;
    page.run("window.missing = '/call/page/missing.js'").await;
    page.press("Join").await;
    page.until("the reason", &says("Joining did not work")).await;
    assert_eq!(page.run("camera.readyState").await, "ended", "the camera is still on");

    // It stops in the middle of the call.
    let anna = Guest::new("Anna", &link, false, true);
    joins(&mut page, &link, "Dóra").await;
    page.until("Anna", "document.querySelector(\"[aria-label^='Anna'] video\")?.videoWidth > 0")
        .await;
    page.press("Turn camera on").await;
    anna.video("Dóra", VideoKind::Camera).await;
    page.run("window.camera = document.querySelector('.mine video').srcObject.getTracks()[0]; 0")
        .await;
    page.run("made.dispatchEvent(new ErrorEvent('error')); 0").await;
    page.until("the reason", &says("The call stopped")).await;
    assert_eq!(page.run("camera.readyState").await, "ended", "the camera is still on");
    anna.is_alone().await;
    page.press("Join again").await;
    page.until("the lobby", "document.activeElement?.id === 'name'").await;
}

/// The devices of somebody in a browser: one that goes away, one that cannot be sent, and one that
/// is only allowed when the call is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_device_stays_on_in_a_browser() {
    let Some((_servers, _anna, _links, link)) = anna_makes_a_link().await else { return };
    let Some(browser) = Browser::start().await else { return };
    let mut page = browser.page().await;
    page.looks(1100, 760, "en-GB", "light").await;
    // Notes everything that is opened, and opens it when `may` allows it.
    let note = "window.opened = []; window.may = Promise.resolve(); \
        const all = navigator.mediaDevices; \
        if (all) { const get = all.getUserMedia.bind(all); all.getUserMedia = async (what) => { \
            await window.may; const got = await get(what); opened.push(...got.getTracks()); return got; } }";
    page.tell("Page.addScriptToEvaluateOnNewDocument", json!({ "source": note })).await;
    let live = "opened.filter((one) => one.readyState === 'live').length";

    page.open(&link.address()).await;
    page.until("the field for the name", "document.activeElement?.id === 'name'").await;
    page.press("Turn camera on").await;
    page.until("the own picture", "document.querySelector('video').videoWidth > 0").await;
    page.run("opened[0].stop(); opened[0].dispatchEvent(new Event('ended')); 0").await;
    page.press("Turn camera on").await;
    page.press("Turn microphone on").await;
    page.until("both", &format!("{live} === 2")).await;
    page.until(
        "the microphone",
        "!!document.querySelector('[aria-label=\"Turn microphone off\"]')",
    )
    .await;

    // The call has them now, and the first press after joining opens no second one.
    page.write("Dóra").await;
    page.press("Join").await;
    page.until("the call", "document.querySelector('main').className === 'call'").await;
    page.until(
        "the camera to be sent",
        "!!document.querySelector('[aria-label=\"Turn camera off\"]')",
    )
    .await;
    page.until(
        "the microphone to be sent",
        "!!document.querySelector('[aria-label=\"Turn microphone off\"]')",
    )
    .await;
    assert_eq!(page.run(live).await, 2);
    page.press("Leave call").await;
    page.until("the end", "document.querySelector('h1').textContent === 'You left the call'").await;
    assert_eq!(page.run(live).await, 0, "something is still on");

    // Allowed only after leaving.
    page.press("Join again").await;
    page.until("the lobby", "document.activeElement?.id === 'name'").await;
    page.write("Dóra").await;
    page.press("Join").await;
    page.until("the call", "document.querySelector('main').className === 'call'").await;
    page.run("window.may = new Promise((yes) => (window.allow = yes)); 0").await;
    page.press("Turn camera on").await;
    page.press("Leave call").await;
    page.until("the end", "document.querySelector('h1').textContent === 'You left the call'").await;
    let before = page.run("opened.length").await;
    page.run("allow(); 0").await;
    page.until("the camera", &format!("opened.length > {before}")).await;
    page.until("it to be off", &format!("{live} === 0")).await;
}
