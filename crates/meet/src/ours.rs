//! What we send in a call, in a chat or by link: the microphone, the camera and the screen. Each is
//! opened, sent, silenced and taken down here, whatever the connection does in the meantime.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use futures_util::FutureExt;
use livekit::prelude::{LocalTrack, TrackSource};
use spjallapp_call::{Call, NothingChosen, Profile, Sent, Track, VideoKind, Wanted};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::media::{Broken, Captured, Media, Sound};
use crate::view::{CallAsk, Current, Video};

/// How long the microphone stays on after it was muted. Turning it on takes a moment, a second or
/// two with one that has no wire, and that would be cut off whoever only mutes it to cough. Muted for
/// longer it is off, and the system's light for it as well.
const LINGER: Duration = Duration::from_secs(5);

pub struct Ours {
    media: Arc<dyn Media>,
    /// The microphone is to be off. [`Ours::is_muted`] says whether it is.
    muted: bool,
    mic: Mic,
    ear: Ear,
    sound: Sending<Sound>,
    camera: Sending<Captured>,
    screen: Sending<Captured>,
    /// What went wrong last.
    trouble: Option<Arc<str>>,
    work: JoinSet<Done>,
}

/// Something of ours that is sent, or on its way there or back.
struct Sending<T> {
    /// It is to be on.
    on: bool,
    source: Option<Arc<T>>,
    /// The number of `source`, or of the one that is being opened. One with another number was let
    /// go in the meantime.
    number: u64,
    /// Whether the one that is being opened is still to be.
    wanted: Wanted,
    track: Option<Track>,
    /// What a video was sent with.
    profile: Option<Profile>,
    sent: Option<Sent>,
    /// What is sent, or about to be, must not be any more. It is silent until it is taken down, and
    /// nothing new is opened or sent before that.
    stale: bool,
    /// Something is being done about it: what comes after that, comes after that.
    busy: bool,
}

/// Whether the microphone itself is on: see [`Media::listen`]. What is sent of it is another matter,
/// and is silent as soon as it is muted.
#[derive(Default)]
struct Ear {
    open: bool,
    /// Being turned on or off.
    busy: bool,
    /// It is to be seen again whether it works: it was sent anew.
    again: bool,
    /// Since when nobody is to hear it.
    muted: Option<Instant>,
    /// How often it did not go off.
    stuck: u8,
}

/// How the microphone is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mic {
    Fine,
    /// It could not be opened or sent, and is not tried again before it is asked for.
    Failed,
    /// It is being tried again, and does not work yet.
    Again,
}

/// What was done beside the call, so that leaving never waits for it.
enum Done {
    Sound(Result<Sound>),
    /// The microphone was turned on or off.
    Listens(bool, Result<()>),
    /// Something of the sound stopped working, and the rest of what it says.
    Broken(Broken, UnboundedReceiver<Broken>),
    Captured(VideoKind, u64, Result<Captured>),
    /// The pictures of a source stopped coming.
    Ended(VideoKind, u64, Option<anyhow::Error>),
    SentSound(Tried),
    SentVideo(VideoKind, Tried),
    Stopped(VideoKind),
}

/// How sending went.
enum Tried {
    Sent,
    /// The connection went away meanwhile. It is sent again on the next.
    Interrupted,
    Failed(anyhow::Error),
}

const KINDS: [VideoKind; 2] = [VideoKind::Camera, VideoKind::Screen];

impl<T> Sending<T> {
    fn new(on: bool) -> Self {
        Self {
            on,
            source: None,
            number: 0,
            wanted: Wanted::default(),
            track: None,
            profile: None,
            sent: None,
            stale: false,
            busy: false,
        }
    }

    /// Lets go of what it comes from, now and not when a server has answered: that is when the
    /// camera's light goes out.
    fn let_go(&mut self) {
        self.wanted.no_more();
        self.source = None;
        self.number += 1;
        self.take_down();
    }

    fn take_down(&mut self) {
        self.stale = self.sent.is_some() || self.busy && self.track.is_some();
        self.silence(true);
    }

    fn silence(&self, on: bool) {
        if let Some(track) = &self.track {
            track.silence(on);
        }
        // The same one, usually.
        if let Some(sent) = &self.sent {
            sent.silence(on);
        }
    }
}

impl Ours {
    /// Opens the microphone at once: the user may be asked about it.
    pub fn new(media: Arc<dyn Media>, muted: bool, camera: bool) -> Self {
        let mut ours = Self {
            media,
            muted,
            mic: Mic::Fine,
            ear: Ear::default(),
            sound: Sending::new(true),
            camera: Sending::new(camera),
            screen: Sending::new(false),
            trouble: None,
            work: JoinSet::new(),
        };
        ours.open_sound();
        if let Some(told) = ours.media.breaks() {
            ours.listen_for(told);
        }
        ours
    }

    /// The others are heard with what the microphone was opened with, so that comes first. False
    /// while it is being opened for the first time.
    pub fn can_hear(&self) -> bool {
        self.sound.source.is_some() || self.mic == Mic::Failed
    }

    pub fn asked(&mut self, ask: CallAsk) {
        match ask {
            CallAsk::Mute(off) => {
                self.muted = off;
                // Turning it on also tries again a microphone that did not work.
                if !off && self.mic == Mic::Failed {
                    self.mic = Mic::Again;
                    self.ear.again = true;
                    self.trouble = None;
                }
                // At once, whatever else goes on. That it is heard again is up to `advance`, which
                // knows whether there is a call to be heard in.
                if self.is_muted() {
                    self.sound.silence(true);
                }
            }
            CallAsk::Camera(on) => self.turn(VideoKind::Camera, on),
            CallAsk::Share(on) => self.turn(VideoKind::Screen, on),
            // `advance` opens the one that is chosen now.
            CallAsk::OtherCamera => self.camera.let_go(),
            CallAsk::Dismiss => self.trouble = None,
            ask => log::warn!("not about what we send: {ask:?}"),
        }
    }

    fn turn(&mut self, kind: VideoKind, on: bool) {
        let video = self.video(kind);
        video.on = on;
        if !on {
            video.let_go();
        }
    }

    /// The microphone is off, or does not work.
    fn is_muted(&self) -> bool {
        self.muted || self.mic != Mic::Fine
    }

    /// The connection to the call's server is gone, and all we sent on it.
    pub fn disconnected(&mut self) {
        self.sound.sent = None;
        self.ear.again = true;
        for kind in KINDS {
            self.video(kind).sent = None;
        }
    }

    /// Takes everything one step nearer to how it should be. What takes time is done beside: see
    /// [`Ours::step`]. While the call is to be `silent`, nothing of us comes through.
    pub fn advance(
        &mut self,
        call: Option<&Arc<Call>>,
        silent: bool,
        profile: impl Fn(VideoKind) -> Profile,
    ) {
        // What is really sent is not always what we sent last: see [`Sent`].
        if let Some(call) = call {
            let sid = |sent: &Option<Sent>| sent.as_ref().map(|sent| sent.publication.sid());
            let before = sid(&self.sound.sent);
            self.sound.sent = call.sent(TrackSource::Microphone, self.sound.sent.take());
            self.ear.again |= sid(&self.sound.sent) != before;
            self.camera.sent = call.sent(TrackSource::Camera, self.camera.sent.take());
            self.screen.sent = call.sent(TrackSource::Screenshare, self.screen.sent.take());
        }
        self.sound.silence(self.is_muted() || silent);
        self.advance_ear();
        // While it is not settled, what looks as if it were not sent is about to be.
        let call = call.filter(|call| call.is_settled());
        self.advance_sound(call);
        for kind in KINDS {
            self.advance_video(kind, call, silent, profile(kind));
        }
    }

    /// Turns the microphone on when somebody is to hear it, and off when nobody has been for a while.
    fn advance_ear(&mut self) {
        if self.muted || self.mic == Mic::Failed {
            self.ear.muted.get_or_insert_with(Instant::now);
        } else {
            self.ear.muted = None;
        }
        if self.ear.busy {
            return;
        }
        let on = match self.ear.muted {
            Some(_) if self.closes().is_some_and(|then| then <= Instant::now()) => false,
            None if self.sound.sent.is_some() && (!self.ear.open || self.ear.again) => true,
            _ => return,
        };
        // One that is not there is not sent either.
        let Some(sound) = self.sound.source.clone() else { return };
        let stuck = if on { 0 } else { self.ear.stuck };
        self.ear = Ear { open: on, busy: true, again: false, muted: self.ear.muted, stuck };
        let media = self.media.clone();
        // It only holds on to the sound while it works: when we leave, that ends.
        let sound = Arc::downgrade(&sound);
        self.work.spawn_blocking(move || {
            let done = safely(|| sound.upgrade().map_or(Ok(()), |sound| media.listen(&sound, on)));
            Done::Listens(on, done)
        });
    }

    /// When the microphone goes off, if it is only muted now.
    fn closes(&self) -> Option<Instant> {
        self.ear.muted.filter(|_| self.ear.open && !self.ear.busy).map(|since| since + LINGER)
    }

    fn listen_for(&mut self, mut told: UnboundedReceiver<Broken>) {
        self.work.spawn(async move {
            match told.recv().await {
                Some(broken) => Done::Broken(broken, told),
                None => std::future::pending().await,
            }
        });
    }

    fn advance_sound(&mut self, call: Option<&Arc<Call>>) {
        if self.sound.busy || self.mic == Mic::Failed {
            return;
        }
        let Some(sound) = self.sound.source.as_ref().filter(|sound| sound.missing.is_none()) else {
            return self.open_sound();
        };
        if let Some(call) = call
            && self.sound.sent.is_none()
        {
            let track = Track::microphone(sound.source.clone());
            track.silence(true);
            self.sound.track = Some(track.clone());
            self.sound.busy = true;
            let call = call.clone();
            self.work.spawn(async move { Done::SentSound(send(&call, &track).await) });
        }
    }

    fn open_sound(&mut self) {
        self.sound.busy = true;
        let media = self.media.clone();
        self.work.spawn_blocking(move || Done::Sound(safely(|| media.sound())));
    }

    fn advance_video(
        &mut self,
        kind: VideoKind,
        call: Option<&Arc<Call>>,
        silent: bool,
        profile: Profile,
    ) {
        let media = self.media.clone();
        let (video, work) = match kind {
            VideoKind::Camera => (&mut self.camera, &mut self.work),
            VideoKind::Screen => (&mut self.screen, &mut self.work),
        };
        // Somebody came who cannot decode it, or went: it is sent anew, with another codec.
        if video.sent.is_some() && video.profile != Some(profile) {
            video.take_down();
        }
        video.silence(silent || video.stale);
        if video.busy {
            return;
        }
        if video.stale {
            match (&video.sent, call) {
                (Some(sent), Some(call)) => {
                    video.busy = true;
                    let (call, sent) = (call.clone(), sent.clone());
                    work.spawn(async move {
                        let stopped = AssertUnwindSafe(call.stop_sending(&sent.publication));
                        if stopped.catch_unwind().await.is_err() {
                            log::error!("a video could not be stopped");
                        }
                        Done::Stopped(kind)
                    });
                    return;
                }
                // It may be on its way from one connection to the next.
                (Some(_), None) => return,
                (None, _) => (video.stale, video.track) = (false, None),
            }
        }
        if !video.on {
            return;
        }
        let Some(source) = &video.source else {
            video.busy = true;
            video.wanted = Wanted::default();
            let (number, wanted) = (video.number, video.wanted.clone());
            work.spawn_blocking(move || {
                Done::Captured(kind, number, safely(|| media.video_while(kind, &wanted)))
            });
            return;
        };
        if let Some(call) = call
            && video.sent.is_none()
            && !silent
        {
            // The task has the track and not the capture, which ends when we let go of it.
            let track = Track::video(&source.feed, kind, profile);
            (video.track, video.profile) = (Some(track.clone()), Some(profile));
            video.busy = true;
            let call = call.clone();
            work.spawn(async move { Done::SentVideo(kind, send(&call, &track).await) });
        }
    }

    /// Waits until something has been done, or has happened to a camera or a screen. After that
    /// it is time for [`Ours::advance`].
    pub async fn step(&mut self) {
        let closes = self.closes();
        let close = async {
            match closes {
                Some(then) => tokio::time::sleep_until(then).await,
                None => std::future::pending().await,
            }
        };
        let done = async {
            match self.work.join_next().await {
                Some(done) => done,
                None => std::future::pending().await,
            }
        };
        let done = tokio::select! {
            done = done => done,
            () = close => return,
        };
        match done {
            Ok(done) => self.done(done),
            Err(error) => log::error!("{error}"),
        }
    }

    fn done(&mut self, done: Done) {
        match done {
            Done::Sound(sound) => {
                self.sound.busy = false;
                match sound {
                    Ok(sound) => {
                        // A new one is off.
                        self.ear.open = false;
                        if let Some(error) = &sound.missing {
                            self.no_microphone(error);
                        }
                        self.sound.source = Some(Arc::new(sound));
                    }
                    Err(error) => self.no_microphone(&error),
                }
            }
            Done::Listens(on, done) => {
                self.ear.busy = false;
                match done {
                    // That it was tried again and works shows only now.
                    Ok(()) if on && self.mic == Mic::Again => self.mic = Mic::Fine,
                    Ok(()) => {}
                    Err(error) if on => self.no_microphone(&error),
                    // Silent, but the system says that it is on. Once more in a while, a few times.
                    Err(error) => {
                        log::warn!("it stays on: {error:#}");
                        self.ear.stuck += 1;
                        if self.ear.stuck < 4 {
                            (self.ear.open, self.ear.again) = (true, true);
                            self.ear.muted = self.ear.muted.map(|_| Instant::now());
                        }
                    }
                }
            }
            Done::Broken(broken, told) => {
                self.listen_for(told);
                match broken {
                    Broken::Microphone(error) => self.no_microphone(&error),
                    Broken::Speaker(error) => self.trouble(&error),
                }
            }
            Done::Captured(kind, number, captured) => {
                let video = self.video(kind);
                video.busy = false;
                if video.number != number {
                    return;
                }
                match captured {
                    Ok(mut captured) => {
                        let ended = captured.ended.take();
                        video.source = Some(Arc::new(captured));
                        if let Some(ended) = ended {
                            self.work.spawn(async move {
                                let gone = || Some(anyhow!("no more pictures come"));
                                Done::Ended(kind, number, ended.await.unwrap_or_else(|_| gone()))
                            });
                        }
                    }
                    Err(error) if error.is::<NothingChosen>() => self.turn(kind, false),
                    Err(error) => self.failed(kind, &error),
                }
            }
            Done::Ended(kind, number, error) => {
                // One that we let go of says it as well.
                if self.video(kind).number != number {
                    return;
                }
                match error {
                    Some(error) => self.failed(kind, &error),
                    None => self.turn(kind, false),
                }
            }
            Done::SentSound(tried) => {
                self.sound.busy = false;
                match tried {
                    // Whether it can be heard is seen when it is turned on.
                    Tried::Sent => self.ear.again = true,
                    Tried::Interrupted => {}
                    // The others can still be heard with what was opened, so that stays.
                    Tried::Failed(error) => self.no_microphone(&error),
                }
            }
            Done::SentVideo(kind, tried) => {
                let video = self.video(kind);
                video.busy = false;
                if let Tried::Failed(error) = tried {
                    // Of one that was let go nobody wants to know.
                    if !video.stale {
                        self.failed(kind, &error);
                    }
                }
            }
            Done::Stopped(kind) => self.video(kind).busy = false,
        }
    }

    fn no_microphone(&mut self, error: &anyhow::Error) {
        self.trouble(error);
        self.mic = Mic::Failed;
        self.muted = true;
    }

    fn failed(&mut self, kind: VideoKind, error: &anyhow::Error) {
        self.trouble(error);
        self.turn(kind, false);
    }

    fn trouble(&mut self, error: &anyhow::Error) {
        log::warn!("{error:#}");
        self.trouble = Some(format!("{error:#}").into());
    }

    fn video(&mut self, kind: VideoKind) -> &mut Sending<Captured> {
        match kind {
            VideoKind::Camera => &mut self.camera,
            VideoKind::Screen => &mut self.screen,
        }
    }

    pub fn show(&self, view: &mut Current) {
        view.muted = self.is_muted();
        view.camera = self.camera.on;
        view.sharing = self.screen.on;
        view.trouble = self.trouble.clone();
    }

    /// What we see of ourselves: the camera and the screen.
    pub fn seen(&self) -> (Option<Video>, Option<Video>) {
        let seen = |video: &Sending<Captured>| {
            let sent = video.sent.as_ref().filter(|_| video.on && !video.stale)?;
            Some(Video { id: sent.publication.sid().to_string().into(), track: sent.video()? })
        };
        (seen(&self.camera), seen(&self.screen))
    }

    /// The microphone, the camera and the screen are off from now on, and the others hear and see
    /// nothing, however long the goodbye takes.
    pub fn hush(&mut self, call: Option<&Arc<Call>>) {
        // What is on its way from one connection to the next is only known to us.
        self.sound.let_go();
        self.ear = Ear::default();
        self.camera.let_go();
        self.screen.let_go();
        self.work.abort_all();
        for publication in
            call.iter().flat_map(|call| call.local().track_publications().into_values())
        {
            match publication.track() {
                Some(LocalTrack::Audio(track)) => track.disable(),
                Some(LocalTrack::Video(track)) => track.disable(),
                None => {}
            }
        }
    }
}

impl Drop for Ours {
    /// A camera that is being opened is not to go on when nobody is there any more.
    fn drop(&mut self) {
        self.camera.wanted.no_more();
        self.screen.wanted.no_more();
    }
}

/// What panics has failed. Else it would be waited for until the call is over.
fn safely<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(anyhow!("this failed badly")))
}

async fn send(call: &Call, track: &Track) -> Tried {
    let sent = AssertUnwindSafe(call.send(track)).catch_unwind().await;
    match sent.unwrap_or_else(|_| Err(anyhow!("sending failed badly"))) {
        Ok(_) => Tried::Sent,
        Err(error) if !call.is_settled() => {
            log::warn!("{error:#}");
            Tried::Interrupted
        }
        Err(error) => Tried::Failed(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MadeUp;
    use livekit::options::VideoCodec;

    fn silent(ours: &Ours) -> bool {
        ours.sound.track.as_ref().unwrap().is_silent()
    }

    /// While the call is lost nobody knows who is in it. Whoever unmutes then is heard when it is
    /// back, and not before.
    #[tokio::test]
    async fn unmuting_waits_until_somebody_may_hear() {
        let mut ours = Ours::new(Arc::new(MadeUp::default()), false, false);
        ours.step().await;
        let source = ours.sound.source.as_ref().unwrap().source.clone();
        ours.sound.track = Some(Track::microphone(source));
        let profile = |_| Profile::Tuned(VideoCodec::VP8);
        ours.advance(None, false, profile);
        assert!(!silent(&ours));
        ours.advance(None, true, profile);
        assert!(silent(&ours));
        ours.asked(CallAsk::Mute(true));
        ours.asked(CallAsk::Mute(false));
        assert!(silent(&ours), "it is heard by whoever is there");
        ours.advance(None, true, profile);
        assert!(silent(&ours));
        ours.advance(None, false, profile);
        assert!(!silent(&ours));
        // Muting does not wait.
        ours.asked(CallAsk::Mute(true));
        assert!(silent(&ours));
    }

    #[tokio::test]
    async fn a_microphone_that_stays_on_is_turned_off_again_a_few_times() {
        let mut ours = Ours::new(Arc::new(MadeUp::default()), true, false);
        ours.step().await;
        ours.ear.muted = Some(Instant::now());
        let mut tries = 0;
        loop {
            // As `advance_ear` does it.
            (ours.ear.open, ours.ear.busy, ours.ear.again) = (false, true, false);
            ours.done(Done::Listens(false, Err(anyhow!("it does not stop"))));
            tries += 1;
            if ours.closes().is_none() {
                break;
            }
            // Whoever unmutes has it turned on anew.
            assert!(ours.ear.open && ours.ear.again);
        }
        assert_eq!(tries, 4);
        assert!(ours.trouble.is_none() && ours.mic == Mic::Fine);
    }

    /// Everything in it is broken.
    struct Panics;

    impl Media for Panics {
        fn sound(&self) -> Result<Sound> {
            panic!("no sound")
        }

        fn video(&self, _: VideoKind) -> Result<Captured> {
            panic!("no pictures")
        }
    }

    #[tokio::test]
    async fn what_panics_is_off_and_can_be_tried_again() {
        let mut ours = Ours::new(Arc::new(Panics), false, true);
        for _ in 0..2 {
            ours.step().await;
            assert!(!ours.sound.busy && ours.is_muted() && ours.trouble.is_some());
            ours.camera.on = true;
            ours.advance(None, false, |_| Profile::Tuned(VideoCodec::VP8));
            ours.step().await;
            assert!(!ours.camera.busy && !ours.camera.on);
            ours.asked(CallAsk::Mute(false));
            assert!(ours.trouble.is_none());
            ours.advance(None, false, |_| Profile::Tuned(VideoCodec::VP8));
        }
    }
}
