//! People with an account, a device and calls. Nothing here opens a microphone, a speaker, a
//! camera or a screen: the sound and the pictures are made up.

#![allow(dead_code)]

use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use futures_util::StreamExt;
use livekit::prelude::ConnectionState;
use livekit::webrtc::audio_stream::native::NativeAudioStream;
use livekit::webrtc::audio_track::RtcAudioTrack;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use matrix_sdk::Client;
use matrix_sdk_ui::sync_service::SyncService;
use spjalla_chat::{Chat, InFile, Language};
use spjalla_meet::call::mac::Picture;
use spjalla_meet::call::test_screen::Screen;
use spjalla_meet::call::{VideoKind, Wanted};
use spjalla_meet::*;
use spjalla_model::{
    Ask, ChatId, Device, Line, NewAccount, PersonId, Stage as Signed, Standing, View,
};
use spjalla_servers::{INVITE, Servers};
use tempfile::TempDir;
use tokio::sync::{Notify, mpsc, watch};

pub const PASSWORD: &str = "a long one that nobody guesses";
/// This machine may be busy with other things.
const PATIENCE: Duration = Duration::from_secs(40);
/// As `MadeUp` makes them.
const SIZE: (usize, usize) = (1280, 720);

fn screen() -> &'static Screen {
    static SCREEN: OnceLock<Screen> = OnceLock::new();
    SCREEN.get_or_init(|| Screen::new(SIZE.0, SIZE.1))
}

/// The servers of one test, which has them and LiveKit for itself: LiveKit keeps one runtime for
/// the whole process, and with every test bringing its own the calls would wait for each other.
pub struct Alone {
    servers: Servers,
    _turn: MutexGuard<'static, ()>,
}

impl Deref for Alone {
    type Target = Servers;
    fn deref(&self) -> &Servers {
        &self.servers
    }
}

impl DerefMut for Alone {
    fn deref_mut(&mut self) -> &mut Servers {
        &mut self.servers
    }
}

pub fn servers() -> Option<Alone> {
    static TURN: Mutex<()> = Mutex::new(());
    let _ = env_logger::builder().is_test(true).try_init();
    let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    Some(Alone { servers: Servers::start().expect("servers")?, _turn: turn })
}

/// How like what was sent the next picture of `video` is, in decibels; nothing when none comes
/// for `wait`.
pub async fn sharpness(video: &Video, wait: Duration) -> Option<f64> {
    let mut frames = NativeVideoStream::new(video.track.clone());
    let next = async {
        while let Some(frame) = frames.next().await {
            let Some(id) = frame.frame_metadata.as_ref().and_then(|m| m.frame_id) else { continue };
            // The first pictures of a video are smaller, until the line is known to be good.
            if (frame.buffer.width() as usize, frame.buffer.height() as usize) != SIZE {
                continue;
            }
            if let Some(picture) = frame.buffer.as_native().and_then(Picture::of) {
                // Plain pictures, as `MadeUp` sends them, come out labelled as 0 to 255 while they
                // are still 16 to 235. So the label says nothing here.
                return picture.with_luma(|luma, stride| {
                    let as_if = |full| screen().sharpness(id, luma, stride, full);
                    as_if(false).max(as_if(true))
                });
            }
            let i420 = frame.buffer.to_i420();
            return Some(screen().sharpness(id, i420.data().0, i420.strides().0 as usize, false));
        }
        None
    };
    tokio::time::timeout(wait, next).await.ok().flatten()
}

pub async fn is_sharp(who: &str, video: &Video) {
    let mut best = 0f64;
    let seen = async {
        while best < 30.0 {
            let sharp = sharpness(video, PATIENCE).await;
            best = best.max(sharp.unwrap_or_else(|| panic!("{who} got no picture")));
        }
    };
    let in_time = tokio::time::timeout(PATIENCE, seen).await.is_ok();
    assert!(in_time, "{who} saw only a blur, of {best:.1} dB");
}

/// What comes out of somebody's microphone, for so long.
pub async fn listen(sound: RtcAudioTrack, wait: Duration) -> Vec<f32> {
    let mut frames = NativeAudioStream::new(sound, 48_000, 1);
    let mut heard = Vec::new();
    let _ = tokio::time::timeout(wait, async {
        while let Some(frame) = frames.next().await {
            heard.extend(frame.data.iter().map(|sample| f32::from(*sample) / 32768.0));
        }
    })
    .await;
    heard
}

pub fn loudness(sound: &[f32]) -> f32 {
    (sound.iter().map(|s| s * s).sum::<f32>() / sound.len().max(1) as f32).sqrt()
}

/// How much of a sound is the tone of `MadeUp`, from 0 to 1.
pub fn tone(sound: &[f32]) -> f32 {
    let step = std::f32::consts::TAU * 400.0 / 48_000.0;
    // In short pieces, so that a hiccup in between does not matter.
    let shares = sound.chunks_exact(4800).map(|piece| {
        let (mut a, mut b) = (0.0, 0.0);
        for (i, s) in piece.iter().enumerate() {
            a += s * (step * i as f32).cos();
            b += s * (step * i as f32).sin();
        }
        let all: f32 = piece.iter().map(|s| s * s).sum::<f32>().max(1e-9);
        (a * a + b * b) * 2.0 / (piece.len() as f32 * all)
    });
    shares.fold(0.0, f32::max)
}

/// `MadeUp` with whatever can go wrong.
#[derive(Default)]
pub struct Stubborn {
    /// How often the microphone does not work before it does.
    pub fails: AtomicUsize,
    /// How often there is none, before one is connected. The others can be heard all the same.
    pub missing: AtomicUsize,
    /// How many microphones are open.
    pub open: Arc<AtomicUsize>,
    /// How often the microphone was turned on or off, and with what.
    pub listens: Mutex<Vec<bool>>,
    /// How often it does not turn on when it should.
    pub deaf: AtomicUsize,
    /// Says that the microphone or the speaker stopped working.
    pub breaking: Mutex<Option<mpsc::UnboundedSender<Broken>>>,
    /// The user is asked about the camera and does not answer.
    pub asks: AtomicBool,
    /// How many cameras are waiting for that.
    pub waiting: AtomicUsize,
    /// How many cameras and screens are open, and how many have ever been.
    pub filming: Arc<AtomicUsize>,
    pub filmed: AtomicUsize,
    /// Ends the last camera or screen that was opened, as a system does it.
    pub ending: Mutex<Option<tokio::sync::oneshot::Sender<Option<anyhow::Error>>>>,
    made_up: MadeUp,
}

struct Open(Arc<AtomicUsize>, #[allow(dead_code)] Box<dyn std::any::Any + Send + Sync>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Media for Stubborn {
    fn sound(&self) -> Result<Sound> {
        let fails = self.fails.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        if fails.is_ok() {
            bail!("the microphone is not there");
        }
        let Sound { source, keep, .. } = self.made_up.sound()?;
        self.open.fetch_add(1, Ordering::SeqCst);
        let missing =
            self.missing.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        let missing = missing.is_ok().then(|| anyhow!("there is no microphone"));
        Ok(Sound { source, missing, keep: Box::new(Open(self.open.clone(), keep)) })
    }

    fn listen(&self, sound: &Sound, on: bool) -> Result<()> {
        assert!(sound.missing.is_none(), "there is none");
        self.listens.lock().unwrap().push(on);
        let deaf = |n: usize| n.checked_sub(1);
        if on && self.deaf.try_update(Ordering::SeqCst, Ordering::SeqCst, deaf).is_ok() {
            bail!("the microphone does not start");
        }
        Ok(())
    }

    fn breaks(&self) -> Option<mpsc::UnboundedReceiver<Broken>> {
        let (tell, told) = mpsc::unbounded_channel();
        self.breaking.lock().unwrap().replace(tell);
        Some(told)
    }

    fn video_while(&self, kind: VideoKind, wanted: &Wanted) -> Result<Captured> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        while self.asks.load(Ordering::SeqCst) && wanted.is() {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        wanted.check()?;
        self.video(kind)
    }

    fn video(&self, kind: VideoKind) -> Result<Captured> {
        let Captured { feed, keep, .. } = self.made_up.video(kind)?;
        self.filming.fetch_add(1, Ordering::SeqCst);
        self.filmed.fetch_add(1, Ordering::SeqCst);
        let (end, ended) = tokio::sync::oneshot::channel();
        self.ending.lock().unwrap().replace(end);
        let keep = Box::new(Open(self.filming.clone(), keep));
        Ok(Captured { feed, ended: Some(ended), keep })
    }

    fn found(&self) -> Found {
        self.made_up.found()
    }

    fn choose(&self, chosen: Chosen) {
        self.made_up.choose(chosen);
    }
}

/// Has a call make its connection from scratch, and waits until it has. `meanwhile` is done when
/// the old one has just gone.
pub async fn connects_anew(call: &spjalla_meet::call::Call, meanwhile: impl FnOnce()) {
    use livekit::SimulateScenario::FullReconnect;
    let sent = || -> std::collections::HashSet<_> {
        call.local().track_publications().into_keys().collect()
    };
    let before = sent();
    assert!(!before.is_empty());
    call.room().simulate_scenario(FullReconnect).await.unwrap();
    let is = async |state: ConnectionState| {
        while call.room().connection_state() != state {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let done = async {
        is(ConnectionState::Reconnecting).await;
        meanwhile();
        is(ConnectionState::Connected).await;
    };
    tokio::time::timeout(PATIENCE, done).await.expect("a new connection");
    assert!(before.is_disjoint(&sent()), "it was not made from scratch");
    // Everything is sent again, or a test that nothing comes of it says nothing. A camera that was
    // turned off in between need not be.
    let again = async {
        while !sent().iter().any(|sid| is_microphone(call, sid)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(PATIENCE, again).await.expect("the microphone to be sent again");
}

fn is_microphone(call: &spjalla_meet::call::Call, sid: &livekit::prelude::TrackSid) -> bool {
    let sent = call.local().get_track_publication(sid);
    sent.is_some_and(|one| one.source() == livekit::prelude::TrackSource::Microphone)
}

/// How many cameras and screens are sent. LiveKit has the same again after a new connection.
pub fn videos(call: &spjalla_meet::call::Call) -> usize {
    let sent = call.local().track_publications().into_values();
    sent.filter(|one| one.source() != livekit::prelude::TrackSource::Microphone).count()
}

/// The microphone of `ours` as it comes to `theirs`, on or off. After a new connection it is another
/// one, and this is never the one before.
pub async fn arrives(
    theirs: &spjalla_meet::call::Call,
    ours: &spjalla_meet::call::Call,
) -> RtcAudioTrack {
    let find = || {
        let sent = ours.local().track_publications().into_keys();
        let sid = sent.into_iter().find(|sid| is_microphone(ours, sid))?;
        let there = theirs.room().remote_participants();
        let publication = there.get(&ours.local().identity())?.get_track_publication(&sid)?;
        match publication.track()? {
            livekit::prelude::RemoteTrack::Audio(track) => Some(track.rtc_track()),
            livekit::prelude::RemoteTrack::Video(_) => None,
        }
    };
    let found = async {
        loop {
            if let Some(found) = find() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(PATIENCE, found).await.expect("the microphone to arrive")
}

/// Waits until nothing comes out of a microphone, and sees that it stays so.
pub async fn is_silent(voice: &RtcAudioTrack) {
    // What was on its way.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let sound = listen(voice.clone(), Duration::from_secs(2)).await;
    // Without a single sample it would only say that nobody listened.
    assert!(sound.len() > 48_000, "only {} samples came", sound.len());
    let loud = loudness(&sound);
    assert!(loud < 0.001, "something is still heard, {loud:.4} loud");
}

/// The call's server of this test answers nobody while it is paused.
pub fn pause_calls(paused: bool) {
    let signal = if paused { "-STOP" } else { "-CONT" };
    let ours = std::process::id().to_string();
    let done =
        std::process::Command::new("pkill").args([signal, "-P", &ours, "livekit-server"]).status();
    assert!(done.unwrap().success(), "there is no server to pause");
}

/// The microphone that is sent is switched off, whatever is said of it.
pub fn is_off(call: &spjalla_meet::call::Call) -> bool {
    use livekit::prelude::{LocalTrack, TrackSource};
    let sent = call.local().track_publications().into_values();
    let mut voices = sent.filter(|one| one.source() == TrackSource::Microphone).peekable();
    assert!(voices.peek().is_some(), "no microphone is sent, so this says nothing");
    voices.all(|one| {
        let off = matches!(one.track(), Some(LocalTrack::Audio(track)) if !track.is_enabled());
        off && one.is_muted()
    })
}

/// Waits for the made-up camera that shows negatives, or for the other one.
pub async fn is_negative(who: &str, video: &Video, negative: bool) {
    let mut frames = NativeVideoStream::new(video.track.clone());
    let mut seen = (0.0, 0.0);
    let found = async {
        while let Some(frame) = frames.next().await {
            let Some(id) = frame.frame_metadata.as_ref().and_then(|m| m.frame_id) else { continue };
            if (frame.buffer.width() as usize, frame.buffer.height() as usize) != SIZE {
                continue;
            }
            // Labelled wrong or not: see `sharpness`.
            let look = |luma: &[u8], stride: usize| {
                let turned: Vec<u8> = luma.iter().map(|y| 251u8.saturating_sub(*y)).collect();
                let as_if = |luma: &[u8], full| screen().sharpness(id, luma, stride, full);
                (as_if(luma, false), as_if(&turned, false))
            };
            seen = match frame.buffer.as_native().and_then(Picture::of) {
                Some(picture) => picture.with_luma(look).unwrap_or(seen),
                None => {
                    let i420 = frame.buffer.to_i420();
                    look(i420.data().0, i420.strides().0 as usize)
                }
            };
            if if negative { seen.1 > 25.0 } else { seen.0 > 25.0 } {
                return;
            }
        }
    };
    let in_time = tokio::time::timeout(PATIENCE, found).await.is_ok();
    assert!(
        in_time,
        "{who} sees {:.1} dB of the camera and {:.1} dB of its negative",
        seen.0, seen.1
    );
}

/// Keys that change fast, and people who are missed soon.
fn options(wake: impl Fn() + Send + Sync + 'static) -> Options {
    let mut options = Options::new(Arc::new(MadeUp::default()), wake);
    options.keys.delay_before_use_ms = 1000;
    options.keys.key_rotation_grace_period_ms = 1000;
    options.gone_after = Duration::from_secs(6);
    options
}

pub struct Person {
    pub name: &'static str,
    pub chat: Chat,
    pub meet: Meet,
    news: Arc<Notify>,
    calls: Arc<Notify>,
    _home: TempDir,
}

impl Person {
    pub async fn new(name: &'static str, servers: &Servers) -> Self {
        Self::with(name, servers, |_| {}).await
    }

    pub async fn with(
        name: &'static str,
        servers: &Servers,
        change: impl FnOnce(&mut Options),
    ) -> Self {
        let person = Self::nobody(name, change);
        person.chat.ask(Ask::SignUp(NewAccount {
            server: servers.chat.clone(),
            name: name.into(),
            password: PASSWORD.into(),
            invite: INVITE.into(),
        }));
        person.online().await;
        person
            .until("a trusted device", |view| (view.safety.device == Device::Trusted).then_some(()))
            .await;
        person
    }

    /// Another device of somebody, that nobody has signed.
    pub async fn unsigned(name: &'static str, servers: &Servers) -> Self {
        let person = Self::nobody(name, |_| {});
        person.chat.ask(Ask::SignIn {
            server: servers.chat.clone(),
            name: name.into(),
            password: PASSWORD.into(),
        });
        person.online().await;
        person
    }

    fn nobody(name: &'static str, change: impl FnOnce(&mut Options)) -> Self {
        let home = tempfile::tempdir().unwrap();
        let (news, calls) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let runtime = tokio::runtime::Handle::current();
        let wake = news.clone();
        let chat = Chat::start(
            &runtime,
            spjalla_chat::Options {
                home: home.path().join("store"),
                secrets: Arc::new(InFile(home.path().join("session"))),
                device: format!("{name}’s computer"),
                language: Language::English,
                wake: Box::new(move || wake.notify_one()),
            },
        );
        let wake = calls.clone();
        let mut options = options(move || wake.notify_one());
        change(&mut options);
        let meet = Meet::start(&runtime, chat.client(), options);
        Self { name, chat, meet, news, calls, _home: home }
    }

    /// Makes `other`, a new device of the same person, one of theirs.
    pub async fn signs(&self, other: &Person) {
        self.chat.ask(Ask::MakeRecoveryKey);
        let key = self.until("a recovery key", |view| view.safety.new_key.clone()).await;
        self.chat.ask(Ask::KeyWrittenDown);
        other.chat.ask(Ask::UseRecoveryKey(key.to_string()));
        other
            .until("a trusted device", |view| (view.safety.device == Device::Trusted).then_some(()))
            .await;
    }

    async fn online(&self) {
        self.until("signed in", |view| {
            if let Signed::SignedOut { why: Some(why), .. } = &view.stage {
                panic!("could not sign in: {why}");
            }
            (matches!(view.stage, Signed::Ready { .. }) && view.line == Line::Online).then_some(())
        })
        .await
    }

    pub fn id(&self) -> PersonId {
        match self.chat.view().stage {
            Signed::Ready { me, .. } => me.id,
            other => panic!("{} is not signed in: {other:?}", self.name),
        }
    }

    pub async fn until<T>(&self, what: &str, mut look: impl FnMut(&View) -> Option<T>) -> T {
        let found = async {
            loop {
                if let Some(found) = look(&self.chat.view()) {
                    return found;
                }
                self.news.notified().await;
            }
        };
        match tokio::time::timeout(PATIENCE, found).await {
            Ok(found) => found,
            Err(_) => panic!("{} waited in vain for {what}: {:#?}", self.name, self.chat.view()),
        }
    }

    /// Waits for something to be so of the calls.
    pub async fn sees<T>(&self, what: &str, mut look: impl FnMut(&CallsView) -> Option<T>) -> T {
        let found = async {
            loop {
                if let Some(found) = look(&self.meet.view()) {
                    return found;
                }
                self.calls.notified().await;
            }
        };
        match tokio::time::timeout(PATIENCE, found).await {
            Ok(found) => found,
            Err(_) => panic!("{} waited in vain for {what}: {:#?}", self.name, self.meet.view()),
        }
    }

    pub async fn accept(&self) -> ChatId {
        let id = self
            .until("an invitation", |view| {
                let chat =
                    view.chats.iter().find(|c| matches!(c.standing, Standing::Invited { .. }));
                Some(chat?.id.clone())
            })
            .await;
        self.chat.ask(Ask::Accept(id.clone()));
        self.until("an open chat", |view| (view.open.as_ref()?.id == id).then_some(())).await;
        id
    }

    pub async fn joined(&self, count: usize) {
        self.until("everybody", |view| {
            let open = view.open.as_ref()?;
            (open.members.iter().filter(|member| !member.invited).count() == count).then_some(())
        })
        .await;
    }

    /// Waits for the call to ring, or to be told of it.
    pub async fn is_called(&self) -> Invite {
        self.sees("a call to answer", |view| view.invites.first().cloned()).await
    }

    /// To be asked after [`Person::is_called`].
    pub fn answers(&self, chat: &ChatId) {
        self.meet.ask(CallAsk::Answer { chat: chat.clone(), event: self.called_in(chat) });
    }

    pub fn declines(&self, chat: &ChatId) {
        self.meet.ask(CallAsk::Decline { chat: chat.clone(), event: self.called_in(chat) });
    }

    fn called_in(&self, chat: &ChatId) -> Arc<str> {
        let view = self.meet.view();
        let invite = view.invites.iter().find(|invite| invite.chat == *chat);
        invite.expect("a call to answer").event.clone()
    }

    /// As `is_called`, with the sound of it. That a chat is private may be known a little later.
    pub async fn is_rung(&self) -> Invite {
        self.sees("a call that rings", |view| {
            view.invites.iter().find(|invite| invite.rings).cloned()
        })
        .await
    }

    /// What they send themselves can be watched as well, without a detour through the server.
    pub async fn watches_self(&self) {
        let video = self
            .sees("the own camera", |view| {
                view.current.as_ref()?.people.iter().find(|somebody| somebody.mine)?.camera.clone()
            })
            .await;
        let mut frames = NativeVideoStream::new(video.track);
        let frame = tokio::time::timeout(PATIENCE, frames.next()).await.ok().flatten();
        let buffer = frame.expect("a picture of the own camera").buffer;
        // It is as large as what is being sent, which starts smaller.
        assert_eq!(buffer.width() as usize * SIZE.1, buffer.height() as usize * SIZE.0);
    }

    pub async fn stops_ringing(&self) {
        self.sees("it to stop ringing", |view| view.invites.is_empty().then_some(())).await;
    }

    pub async fn is_on(&self) {
        self.sees("the call to be on", |view| {
            matches!(view.current.as_ref()?.stage, Stage::On { .. }).then_some(())
        })
        .await;
    }

    pub async fn ended(&self) -> Why {
        self.sees("the end of the call", |view| {
            view.current.is_none().then_some(view.ended.as_ref()?.why.clone())
        })
        .await
    }

    /// What comes out of the other's microphone here, once the window says that it can be heard.
    pub async fn voice(&self, other: &Person) -> RtcAudioTrack {
        let who = other.id();
        self.sees(&format!("{} to be heard", other.name), |view| {
            let current = view.current.as_ref()?;
            let them = current.people.iter().find(|somebody| somebody.person == who)?;
            (them.link == Link::Ok && !them.muted).then(|| self.meet.sound_of(&them.id))?
        })
        .await
    }

    /// Waits until the other is there and what they say really comes out here.
    pub async fn hears(&self, other: &Person) {
        let mut best = 0f32;
        let heard = async {
            while best < 0.9 {
                let sound = listen(self.voice(other).await, Duration::from_millis(700)).await;
                if loudness(&sound) > 0.05 {
                    best = best.max(tone(&sound));
                }
            }
        };
        let in_time = tokio::time::timeout(PATIENCE, heard).await.is_ok();
        assert!(in_time, "{} hears {} with only {best:.2} of the tone", self.name, other.name);
    }

    /// Waits until nothing comes out of the other's microphone, and sees that it stays so.
    /// `voice` is from when it could be heard: what the call's server says has no say in this.
    pub async fn hears_nothing(&self, voice: &RtcAudioTrack) {
        is_silent(voice).await;
    }

    /// What they are told of their own microphone.
    pub async fn is_muted(&self, muted: bool) {
        self.sees(if muted { "the microphone off" } else { "the microphone on" }, |view| {
            let current = view.current.as_ref()?;
            let me = current.people.iter().find(|somebody| somebody.mine)?;
            assert_eq!(me.muted, current.muted);
            (current.muted == muted).then_some(())
        })
        .await;
    }

    /// Waits until there are only so many in the call, with us.
    pub async fn is_with(&self, count: usize) {
        self.sees(&format!("{count} in the call"), |view| {
            (view.current.as_ref()?.people.len() == count).then_some(())
        })
        .await;
    }

    /// Waits for the other's camera or screen, and looks at it.
    pub async fn watches(&self, other: &Person, kind: VideoKind) -> Video {
        let video = self.finds(other, kind, None).await;
        is_sharp(self.name, &video).await;
        video
    }

    /// Waits for a video of the other that is not `old`.
    pub async fn finds(&self, other: &Person, kind: VideoKind, old: Option<&Video>) -> Video {
        let who = other.id();
        self.sees(&format!("the {kind:?} of {}", other.name), |view| {
            let current = view.current.as_ref()?;
            let them = current.people.iter().find(|somebody| somebody.person == who)?;
            let video = if kind == VideoKind::Camera { &them.camera } else { &them.screen };
            let video = video.clone().filter(|video| old.is_none_or(|old| old.id != video.id))?;
            (them.link == Link::Ok).then_some(video)
        })
        .await
    }

    /// Waits until the other sends neither the camera nor a screen.
    pub async fn sees_no_video(&self, other: &Person) {
        let who = other.id();
        self.sees(&format!("no video of {}", other.name), |view| {
            let current = view.current.as_ref()?;
            let them = current.people.iter().find(|somebody| somebody.person == who)?;
            (them.camera.is_none() && them.screen.is_none()).then_some(())
        })
        .await;
    }
}

/// Two people with a private chat.
pub async fn two(servers: &Servers) -> (Person, Person, ChatId) {
    let (anna, bjorn) = tokio::join!(Person::new("anna", servers), Person::new("bjorn", servers));
    let chat = private(&anna, &bjorn).await;
    (anna, bjorn, chat)
}

pub async fn private(anna: &Person, bjorn: &Person) -> ChatId {
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    let id = bjorn.accept().await;
    tokio::join!(anna.joined(2), bjorn.joined(2));
    id
}

pub async fn group(first: &Person, others: &[&Person]) -> ChatId {
    first.chat.ask(Ask::StartGroup {
        name: "Summer house".into(),
        who: others.iter().map(|person| person.id()).collect(),
    });
    let mut id = None;
    for person in others {
        id = Some(person.accept().await);
    }
    for person in others.iter().chain([&first]) {
        person.joined(others.len() + 1).await;
    }
    id.unwrap()
}

/// Another device of somebody, that nobody has signed, and that does not mind: an app as somebody
/// who listens in would write it, which sends to everybody and believes everybody.
pub struct Stranger {
    pub meet: Meet,
    calls: Arc<Notify>,
    _client: watch::Sender<Option<Client>>,
    _sync: SyncService,
}

impl Stranger {
    pub async fn new(name: &str, servers: &Servers) -> Self {
        let client = Client::builder().homeserver_url(&servers.chat).build().await.unwrap();
        client.matrix_auth().login_username(name, PASSWORD).send().await.unwrap();
        let sync = SyncService::builder(client.clone()).build().await.unwrap();
        sync.start().await;
        let (tell, told) = watch::channel(Some(client));
        let calls = Arc::new(Notify::new());
        let wake = calls.clone();
        let options = options(move || wake.notify_one());
        let meet = Meet::start(&tokio::runtime::Handle::current(), told, options);
        Self { meet, calls, _client: tell, _sync: sync }
    }

    /// Waits until it sends to the call's server.
    pub async fn is_connected(&self) {
        let connected = async {
            loop {
                let view = self.meet.view();
                if let Some(ended) = view.ended {
                    panic!("the stranger is not in a call: {ended:?}");
                }
                let me = view.current.as_ref().and_then(|current| current.people.first());
                if me.is_some_and(|me| me.camera.is_some()) {
                    return;
                }
                self.calls.notified().await;
            }
        };
        let done = tokio::time::timeout(PATIENCE, connected).await;
        done.unwrap_or_else(|_| panic!("the stranger waited: {:#?}", self.meet.view()));
    }
}
