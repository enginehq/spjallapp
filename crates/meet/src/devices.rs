//! The computer's own microphone, speaker, camera and screen, or the phone's, and which of them.

use std::sync::Arc;

/// One of several microphones, speakers or cameras.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// Stays the same when the app or the computer starts again, as far as the system has such a
    /// thing.
    pub id: Arc<str>,
    pub name: Arc<str>,
}

/// What there is now. `Default` for media that has no choice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub microphones: Vec<Device>,
    pub speakers: Vec<Device>,
    pub cameras: Vec<Device>,
}

/// By id. Nothing: whatever the system uses. That is also used in place of one that is not
/// connected, until the first call after it is again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chosen {
    pub microphone: Option<Arc<str>>,
    pub speaker: Option<Arc<str>>,
    pub camera: Option<Arc<str>>,
}

/// Lets the microphone record, or stops it. Playing goes on.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub(crate) fn record(audio: &livekit::prelude::PlatformAudio, on: bool) -> anyhow::Result<()> {
    use anyhow::Context;
    audio.allow_recording(on).context("the microphone")
}

#[cfg(any(target_os = "ios", target_os = "android"))]
#[derive(Default)]
pub struct Devices {
    pub(crate) camera: std::sync::Mutex<Option<Arc<str>>>,
    pub(crate) on: Arc<std::sync::Mutex<crate::media::phones::On>>,
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub use computer::Devices;

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
mod computer {
    use std::sync::{Arc, Mutex, Weak};

    use anyhow::{Context, Result, anyhow, bail};
    use livekit::prelude::{AudioResult, PlatformAudio, PlayoutDeviceId, RecordingDeviceId};

    #[cfg(target_os = "linux")]
    use spjallapp_call::linux as system;
    #[cfg(target_os = "macos")]
    use spjallapp_call::mac as system;
    #[cfg(windows)]
    use spjallapp_call::windows as system;
    use spjallapp_call::{VideoKind, Wanted};
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

    use super::{Chosen, Device, Found};
    use crate::media::{Broken, Captured, Media, Sound};

    /// The longest side a screen is sent at. Letters at a Retina screen's own size cost four times
    /// the bits of this and look the same in a window.
    const LONGEST: u32 = 2560;

    #[cfg(target_os = "linux")]
    const NO_SOUND: &str = "no sound devices were found: connect a microphone and a speaker, and \
        see that PulseAudio runs, or PipeWire with its part for PulseAudio";
    #[cfg(not(target_os = "linux"))]
    const NO_SOUND: &str = "no sound devices were found: connect a microphone and a speaker";

    #[derive(Default)]
    pub struct Devices {
        chosen: Mutex<Chosen>,
        /// The sound of the call that is on.
        on: Mutex<Weak<PlatformAudio>>,
        /// Tells that call what does not work any more.
        broken: Mutex<Option<UnboundedSender<Broken>>>,
    }

    /// Something for sound as we show it, and what WebRTC calls it now.
    type Known = (Device, String);

    /// WebRTC only has an id for each on Windows. Elsewhere it counts them, and the numbers change
    /// when something is plugged in: there the name has to do.
    fn known(all: impl Iterator<Item = (String, String)>) -> Vec<Known> {
        let mut known = Vec::<Known>::new();
        for (now, name) in all {
            let counted = now.starts_with("index:");
            // Whatever the system uses comes first there, before it comes by its own name.
            if now == "index:0" && name.to_lowercase().starts_with("default") {
                continue;
            }
            let same = known.iter().filter(|(one, _)| *one.name == *name).count();
            let id = match (counted, same) {
                (false, _) => now.clone(),
                (true, 0) => name.clone(),
                (true, _) => format!("{name} ({})", same + 1),
            };
            known.push((Device { id: id.into(), name: name.into() }, now));
        }
        known
    }

    fn microphones(audio: &PlatformAudio) -> Vec<Known> {
        known(audio.recording_devices().map(|one| (one.id.as_str().to_owned(), one.name)))
    }

    fn speakers(audio: &PlatformAudio) -> Vec<Known> {
        known(audio.playout_devices().map(|one| (one.id.as_str().to_owned(), one.name)))
    }

    /// What WebRTC calls the one that was chosen: nothing for the system's, also in place of one
    /// that is not there.
    fn now(known: &[Known], chosen: Option<&Arc<str>>) -> String {
        let found = known.iter().find(|(one, _)| Some(&one.id) == chosen);
        found.map(|(_, now)| now.clone()).unwrap_or_default()
    }

    /// A microphone or a speaker that can be on while another one is chosen.
    trait Switched {
        /// It is on, or about to be.
        fn runs(&self) -> bool;
        /// Nothing is whatever the system uses. What was on is on again afterwards, if it can be.
        fn switch(&self, id: &str) -> AudioResult<()>;
        fn start(&self) -> AudioResult<()>;
    }

    struct Microphone<'a>(&'a PlatformAudio);

    impl Switched for Microphone<'_> {
        fn runs(&self) -> bool {
            self.0.is_recording_initialized()
        }

        fn switch(&self, id: &str) -> AudioResult<()> {
            self.0.switch_recording_device(&RecordingDeviceId::from_unchecked_guid(id))
        }

        fn start(&self) -> AudioResult<()> {
            self.0.start_recording()
        }
    }

    struct Speaker<'a>(&'a PlatformAudio);

    impl Switched for Speaker<'_> {
        fn runs(&self) -> bool {
            self.0.is_playout_initialized()
        }

        fn switch(&self, id: &str) -> AudioResult<()> {
            self.0.switch_playout_device(&PlayoutDeviceId::from_unchecked_guid(id))
        }

        fn start(&self) -> AudioResult<()> {
            self.0.start_playout()
        }
    }

    /// Has the one with this id used, or the system's when it does not work. Fails when one that was
    /// on is off now: whatever went wrong, the call must not go on in silence without a word.
    fn change(one: &impl Switched, id: &str) -> AudioResult<()> {
        let was_on = one.runs();
        let Err(error) = one.switch(id) else { return Ok(()) };
        log::warn!("the one that was chosen: {error}");
        if let Err(error) = one.switch("") {
            log::warn!("the system's: {error}");
        }
        if was_on && !one.runs() { one.start() } else { Ok(()) }
    }

    fn use_microphone(audio: &PlatformAudio, chosen: &Chosen) -> Result<()> {
        let id = now(&microphones(audio), chosen.microphone.as_ref());
        change(&Microphone(audio), &id).context("the microphone")
    }

    fn use_speaker(audio: &PlatformAudio, chosen: &Chosen) -> Result<()> {
        let id = now(&speakers(audio), chosen.speaker.as_ref());
        change(&Speaker(audio), &id).context("the speaker")
    }

    impl Media for Devices {
        fn sound(&self) -> Result<Sound> {
            let audio = Arc::new(PlatformAudio::new().context(NO_SOUND)?);
            let missing = microphones(&audio).is_empty();
            if missing && speakers(&audio).is_empty() {
                bail!(NO_SOUND);
            }
            let chosen = self.chosen.lock().unwrap();
            // It is turned on when somebody is to hear us, and not before.
            if let Err(error) = audio.allow_recording(false) {
                log::warn!("{error}");
            }
            use_microphone(&audio, &chosen)?;
            use_speaker(&audio, &chosen)?;
            *self.on.lock().unwrap() = Arc::downgrade(&audio);
            Ok(Sound {
                source: audio.rtc_source(),
                missing: missing.then(|| anyhow!("no microphone was found: connect one")),
                keep: Box::new(audio),
            })
        }

        fn listen(&self, sound: &Sound, on: bool) -> Result<()> {
            // Kept until it is done, as another one may be chosen meanwhile, and so that a call that
            // was left has no say in the next.
            let chosen = self.chosen.lock().unwrap();
            let kept = sound.keep.downcast_ref::<Arc<PlatformAudio>>();
            let Some(audio) = self.on.lock().unwrap().upgrade() else { return Ok(()) };
            if !kept.is_some_and(|kept| Arc::ptr_eq(kept, &audio)) {
                return Ok(());
            }
            // While it was off, some may have come and gone, and then they are counted anew.
            if on && !audio.is_recording_initialized() {
                use_microphone(&audio, &chosen)?;
            }
            audio.allow_recording(on).context("the microphone")
        }

        fn breaks(&self) -> Option<UnboundedReceiver<Broken>> {
            let (tell, told) = unbounded_channel();
            *self.broken.lock().unwrap() = Some(tell);
            Some(told)
        }

        fn video(&self, kind: VideoKind) -> Result<Captured> {
            self.video_while(kind, &Wanted::default())
        }

        fn video_while(&self, kind: VideoKind, wanted: &Wanted) -> Result<Captured> {
            // What captures need not be used from several threads at once: it is only dropped.
            Ok(match kind {
                VideoKind::Camera => {
                    let id = self.chosen.lock().unwrap().camera.clone();
                    let (feed, capture, ended) = system::camera(id.as_deref(), wanted)?;
                    Captured { feed, ended: Some(ended), keep: Box::new(Mutex::new(capture)) }
                }
                VideoKind::Screen => {
                    let (feed, capture, ended) = system::screen(LONGEST, wanted)?;
                    Captured { feed, ended: Some(ended), keep: Box::new(Mutex::new(capture)) }
                }
            })
        }

        fn found(&self) -> Found {
            let only = |known: Vec<Known>| known.into_iter().map(|(one, _)| one).collect();
            // This finds the devices and starts none of them.
            let (microphones, speakers) = match PlatformAudio::new() {
                Ok(audio) => (only(microphones(&audio)), only(speakers(&audio))),
                Err(error) => {
                    log::warn!("no sound devices: {error}");
                    Default::default()
                }
            };
            let cameras = system::cameras().into_iter();
            let cameras = cameras.map(|(id, name)| Device { id: id.into(), name: name.into() });
            Found { microphones, speakers, cameras: cameras.collect() }
        }

        fn choose(&self, chosen: Chosen) {
            // Kept until all is done, so that of two choices the last one counts.
            let mut now = self.chosen.lock().unwrap();
            let before = std::mem::replace(&mut *now, chosen);
            let Some(audio) = self.on.lock().unwrap().upgrade() else { return };
            let broken = |what: Broken| {
                log::warn!("{what:?}");
                if let Some(tell) = &*self.broken.lock().unwrap() {
                    let _ = tell.send(what);
                }
            };
            // Whoever talks should not be interrupted for nothing.
            if before.microphone != now.microphone
                && let Err(error) = use_microphone(&audio, &now)
            {
                broken(Broken::Microphone(error));
            }
            if before.speaker != now.speaker
                && let Err(error) = use_speaker(&audio, &now)
            {
                broken(Broken::Speaker(error));
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::cell::Cell;

        use livekit::prelude::AudioError;

        use super::*;

        fn on(all: &[(&str, &str)]) -> Vec<Known> {
            known(all.iter().map(|(id, name)| ((*id).to_owned(), (*name).to_owned())))
        }

        #[test]
        fn what_was_chosen_is_found_again_wherever_it_is_plugged_in() {
            let chosen = Some(Arc::from("Headset"));
            let before = on(&[
                ("index:0", "default (MacBook)"),
                ("index:1", "MacBook"),
                ("index:2", "Headset"),
            ]);
            assert_eq!(
                before.iter().map(|(one, _)| &*one.name).collect::<Vec<_>>(),
                ["MacBook", "Headset"]
            );
            assert_eq!(now(&before, chosen.as_ref()), "index:2");
            let gone = on(&[("index:0", "default (MacBook)"), ("index:1", "MacBook")]);
            assert_eq!(now(&gone, chosen.as_ref()), "", "whatever the system uses");
            assert_eq!(now(&gone, None), "");
            let back = on(&[
                ("index:0", "default (Headset)"),
                ("index:1", "Headset"),
                ("index:2", "MacBook"),
            ]);
            assert_eq!(now(&back, chosen.as_ref()), "index:1");
        }

        #[test]
        fn two_of_a_kind_can_be_told_apart() {
            let two = on(&[("index:0", "Default"), ("index:1", "USB"), ("index:2", "USB")]);
            assert_eq!(now(&two, Some(&two[1].0.id)), "index:2");
            assert_ne!(two[0].0.id, two[1].0.id);
            // Windows has ids of its own.
            let windows = on(&[("{0.0.1}", "USB"), ("{0.0.2}", "USB")]);
            assert_eq!(*windows[1].0.id, *"{0.0.2}");
            assert_eq!(now(&windows, Some(&windows[1].0.id)), "{0.0.2}");
        }

        /// One that works only with some ids, and stops when it is given another.
        struct Moody {
            on: Cell<bool>,
            works: &'static [&'static str],
            starts: bool,
        }

        impl Switched for Moody {
            fn runs(&self) -> bool {
                self.on.get()
            }

            fn switch(&self, id: &str) -> AudioResult<()> {
                if self.works.contains(&id) {
                    return Ok(());
                }
                self.on.set(false);
                Err(AudioError::DeviceNotFound)
            }

            fn start(&self) -> AudioResult<()> {
                self.on.set(self.starts);
                if self.starts { Ok(()) } else { Err(AudioError::PlatformInitFailed) }
            }
        }

        #[test]
        fn a_switch_that_fails_leaves_it_on_or_says_so() {
            let one = |on, works, starts| Moody { on: Cell::new(on), works, starts };
            let works = one(true, &["", "1"], true);
            assert!(change(&works, "1").is_ok() && works.runs());
            // The other one is gone, and the first try has stopped what was on.
            let gone = one(true, &[""], true);
            assert!(change(&gone, "1").is_ok() && gone.runs());
            let broken = one(true, &[], false);
            assert!(change(&broken, "1").is_err());
            // Muted, it is off, and stays off.
            let off = one(false, &[""], true);
            assert!(change(&off, "1").is_ok() && !off.runs());
        }

        /// Looks at this machine's own, and turns none of them on.
        #[test]
        fn what_this_machine_has() {
            let devices = Devices::default();
            let found = devices.found();
            println!("{found:#?}");
            let ids = |all: &[Device]| all.iter().map(|one| one.id.clone()).collect::<Vec<_>>();
            for all in [&found.microphones, &found.speakers, &found.cameras] {
                let ids = ids(all);
                let once: std::collections::HashSet<_> = ids.iter().collect();
                assert_eq!(once.len(), ids.len(), "{ids:?}");
                assert!(all.iter().all(|one| !one.id.is_empty() && !one.name.is_empty()));
            }
            assert_eq!(devices.found(), found, "the ids change");
        }
    }
}
