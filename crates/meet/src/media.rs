//! Where the sound and the pictures we send come from.

use std::any::Any;
use std::sync::Arc;

use anyhow::Result;
use livekit::webrtc::audio_source::RtcAudioSource;
use spjallapp_call::{Ended, VideoFeed, VideoKind, Wanted};
use tokio::sync::mpsc::UnboundedReceiver;

#[cfg(any(target_os = "ios", target_os = "android"))]
use crate::devices::Devices;
use crate::devices::{Chosen, Found};

/// Opens the microphone, the camera and the screen. What it does may block, for as long as it
/// takes the user to allow it.
pub trait Media: Send + Sync {
    /// Called before a call is joined. While it is kept, the others can be heard as well. The
    /// microphone need not be on yet: see [`Media::listen`].
    fn sound(&self) -> Result<Sound>;

    /// Turns the microphone of `sound` on, or off while it is muted, so that the system's light for
    /// it goes out. The others are heard all the same. It is asked for again after a new connection:
    /// then it says whether the microphone still works.
    fn listen(&self, sound: &Sound, on: bool) -> Result<()> {
        let _ = (sound, on);
        Ok(())
    }

    /// Says when the microphone or the speaker of the sound that was opened last stops working.
    fn breaks(&self) -> Option<UnboundedReceiver<Broken>> {
        None
    }

    fn video(&self, kind: VideoKind) -> Result<Captured>;

    /// The same, for as long as it is `wanted`: a camera that was turned off again while the user
    /// was asked about it is not turned on any more. Whatever can stop in the middle does it here.
    fn video_while(&self, kind: VideoKind, wanted: &Wanted) -> Result<Captured> {
        wanted.check()?;
        let captured = self.video(kind)?;
        wanted.check()?;
        Ok(captured)
    }

    /// What there is to choose from now. It may block for a moment, but turns nothing on and asks
    /// the user nothing.
    fn found(&self) -> Found {
        Found::default()
    }

    /// Has these used from now on. A microphone and a speaker change at once in a call that is on.
    /// For the camera see [`crate::CallAsk::OtherCamera`]. It may block for a moment as well.
    fn choose(&self, chosen: Chosen) {
        let _ = chosen;
    }
}

/// What stopped working in the middle of a call, and why.
#[derive(Debug)]
pub enum Broken {
    Microphone(anyhow::Error),
    Speaker(anyhow::Error),
}

pub struct Sound {
    pub source: RtcAudioSource,
    /// Why there is no microphone in it. The others can be heard all the same.
    pub missing: Option<anyhow::Error>,
    /// Whatever must stay for the sound to come, dropped when it need not come any more.
    pub keep: Box<dyn Any + Send + Sync>,
}

/// Pictures on their way to `feed`, until `keep` is dropped.
pub struct Captured {
    pub feed: Arc<VideoFeed>,
    /// Says when they stop coming before that, for what can tell.
    pub ended: Option<Ended>,
    pub keep: Box<dyn Any + Send + Sync>,
}

impl Captured {
    pub fn new(feed: Arc<VideoFeed>, keep: Box<dyn Any + Send + Sync>) -> Self {
        Self { feed, ended: None, keep }
    }
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) mod phones {
    use super::*;
    use crate::devices::{Device, record};
    use anyhow::{Context, anyhow};
    use livekit::prelude::PlatformAudio;
    use spjallapp_call::phone;
    use std::sync::{Mutex, Weak};
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    /// The sound of the call that is on, and who hears of what is wrong with it.
    #[derive(Default)]
    pub(crate) struct On {
        kept: Weak<Kept>,
        /// Which call's sound was asked for last.
        turn: u64,
        tell: Option<UnboundedSender<Broken>>,
        /// It came before anybody listened.
        untold: Option<Broken>,
    }

    impl On {
        fn tell(&mut self, broken: Broken) {
            log::warn!("{broken:?}");
            self.untold = match &self.tell {
                Some(tell) => tell.send(broken).err().map(|unsent| unsent.0),
                None => Some(broken),
            };
        }

        /// Has the sound be as it should be now.
        fn settle(&mut self) {
            let Some(kept) = self.kept.upgrade() else { return };
            let settled = kept.lock().unwrap().settle();
            if let Err(broken) = settled {
                self.tell(broken);
            }
        }
    }

    /// What [`Sound::keep`] is.
    type Kept = Mutex<Playing>;

    pub(crate) struct Playing {
        /// WebRTC plays and records with it. Without it, it does neither, and the call goes on. The
        /// sound ends before the call does, so it comes first.
        audio: Option<PlatformAudio>,
        /// Somebody is to hear us.
        listening: bool,
        /// It was said that there is no sound.
        said: bool,
        _call: phone::InCall,
    }

    impl Playing {
        /// Plays and records while the phone lets us, and does neither while it does not. Says once
        /// when that ends, or does not begin.
        fn settle(&mut self) -> Result<(), Broken> {
            if !phone::is_ours() {
                self.audio = None;
                if std::mem::replace(&mut self.said, true) {
                    return Ok(());
                }
                return Err(Broken::Speaker(anyhow!(
                    "no sound now: a phone call or another app has it, or Spjallapp was left while the \
                     call began. It comes by itself, or when you open Spjallapp"
                )));
            }
            if self.audio.is_none() {
                let audio = PlatformAudio::new().context("the sound does not start");
                let audio = audio.map_err(Broken::Speaker)?;
                // By itself it may record as soon as it is there.
                let recording = record(&audio, self.listening);
                (self.audio, self.said) = (Some(audio), false);
                recording.map_err(Broken::Microphone)?;
            }
            Ok(())
        }
    }

    impl Media for Devices {
        /// Also when there is no sound yet: it begins by itself, see [`Playing::settle`].
        fn sound(&self) -> Result<Sound> {
            let turn = {
                let mut on = self.on.lock().unwrap();
                on.turn += 1;
                on.turn
            };
            // This may ask somebody, who may have left and be in another call when they answer.
            let mut call = phone::InCall::begin()?;
            let missing = call.missing.take();
            let playing = Playing { audio: None, listening: false, said: false, _call: call };
            let kept = Arc::new(Kept::new(playing));
            let mut on = self.on.lock().unwrap();
            anyhow::ensure!(on.turn == turn, "the sound is for a call that came after this one");
            (on.kept, on.untold) = (Arc::downgrade(&kept), None);
            phone::when_turned({
                let on = Arc::downgrade(&self.on);
                move || {
                    if let Some(on) = on.upgrade() {
                        on.lock().unwrap().settle();
                    }
                }
            });
            on.settle();
            Ok(Sound { source: RtcAudioSource::Device, missing, keep: Box::new(kept) })
        }

        fn listen(&self, sound: &Sound, listening: bool) -> Result<()> {
            // Kept until it is done, so that a call that was left has no say in the next.
            let mut on = self.on.lock().unwrap();
            let now = on.kept.upgrade();
            let Some(kept) = sound.keep.downcast_ref::<Arc<Kept>>() else { return Ok(()) };
            if !now.is_some_and(|now| Arc::ptr_eq(&now, kept)) {
                return Ok(());
            }
            let mut playing = kept.lock().unwrap();
            playing.listening = listening;
            // While there is no sound, it is only remembered.
            let done = match &playing.audio {
                Some(audio) => record(audio, listening).map_err(Broken::Microphone),
                None => playing.settle(),
            };
            match done {
                Err(Broken::Microphone(error)) => return Err(error),
                Err(broken) => on.tell(broken),
                Ok(()) => {}
            }
            Ok(())
        }

        fn breaks(&self) -> Option<UnboundedReceiver<Broken>> {
            let (tell, told) = unbounded_channel();
            let mut on = self.on.lock().unwrap();
            on.tell = Some(tell);
            if let Some(broken) = on.untold.take() {
                on.tell(broken);
            }
            Some(told)
        }

        fn video(&self, kind: VideoKind) -> Result<Captured> {
            self.video_while(kind, &Wanted::default())
        }

        fn video_while(&self, kind: VideoKind, wanted: &Wanted) -> Result<Captured> {
            match kind {
                VideoKind::Camera => {
                    let id = self.camera.lock().unwrap().clone();
                    let (feed, capture, ended) = phone::camera(id.as_deref(), wanted)?;
                    Ok(Captured { feed, ended: Some(ended), keep: Box::new(Mutex::new(capture)) })
                }
                // Only an extension beside the app may see a phone's screen.
                VideoKind::Screen => anyhow::bail!("not on a phone yet"),
            }
        }

        /// Of the speakers, the one that is used now comes first.
        fn found(&self) -> Found {
            // Whoever shows them has words of its own for these few.
            let known = |id: String| Device { name: id.as_str().into(), id: id.into() };
            let all = |ids: Vec<String>| ids.into_iter().map(known).collect();
            let (speakers, cameras) = (all(phone::ways()), all(phone::cameras()));
            Found { microphones: Vec::new(), speakers, cameras }
        }

        fn choose(&self, chosen: Chosen) {
            *self.camera.lock().unwrap() = chosen.camera;
            if let Some(way) = chosen.speaker {
                phone::go(&way);
            }
        }
    }
}
