//! The computer's or the phone's own microphones and speakers, as WebRTC has them.

use std::sync::{Arc, Mutex, Weak};

use anyhow::{Result, bail, ensure};
use libwebrtc::audio_source::RtcAudioSource;
use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;

use crate::engine::Engine;

/// While it is kept, the others are heard, and [`Audio::source`] can be sent.
#[derive(Clone)]
pub struct Audio(Arc<On>);

struct On(Arc<Engine>);

impl Drop for On {
    fn drop(&mut self) {
        self.0.factory.release_platform_adm();
    }
}

impl Audio {
    /// The microphone goes on by itself as soon as it is sent, unless it is not allowed to:
    /// [`Audio::allow_recording`].
    pub fn new() -> Result<Self> {
        static ON: Mutex<Weak<On>> = Mutex::new(Weak::new());
        let mut on = ON.lock().unwrap();
        if let Some(on) = on.upgrade() {
            return Ok(Self(on));
        }
        let engine = Engine::get();
        let factory = &engine.factory;
        ensure!(factory.acquire_platform_adm(), "the system's sound does not start");
        factory.set_adm_recording_enabled(true);
        factory.set_adm_playout_enabled(true);
        // An iPhone takes the echo and the noise out itself, and better. Elsewhere WebRTC does it.
        let itself = cfg!(target_os = "ios");
        if factory.builtin_aec_is_available() {
            factory.enable_builtin_aec(itself);
        }
        if factory.builtin_agc_is_available() {
            factory.enable_builtin_agc(itself);
        }
        if factory.builtin_ns_is_available() {
            factory.enable_builtin_ns(itself);
        }
        let made = Arc::new(On(engine));
        *on = Arc::downgrade(&made);
        Ok(Self(made))
    }

    /// The microphone, whichever it is at the time.
    pub fn source(&self) -> RtcAudioSource {
        RtcAudioSource::Device
    }

    /// What each is called now, and its name. The first is only good until one is plugged in or out:
    /// a system that has no ids gives them numbers.
    pub fn microphones(&self) -> Vec<(String, String)> {
        let factory = &self.0.0.factory;
        let id = |index| factory.recording_device_guid(index);
        listed(factory.recording_devices(), id, |index| factory.recording_device_name(index))
    }

    pub fn speakers(&self) -> Vec<(String, String)> {
        let factory = &self.0.0.factory;
        let id = |index| factory.playout_device_guid(index);
        listed(factory.playout_devices(), id, |index| factory.playout_device_name(index))
    }

    /// The microphone is on, or about to be.
    pub fn records(&self) -> bool {
        self.0.0.factory.recording_is_initialized()
    }

    pub fn plays(&self) -> bool {
        self.0.0.factory.playout_is_initialized()
    }

    /// Uses this one, or whatever the system uses when it is empty. What was on is on again
    /// afterwards, if it can be.
    pub fn use_microphone(&self, id: &str) -> Result<()> {
        let factory = &self.0.0.factory;
        let select = || match number(id) {
            Some(index) => factory.set_recording_device(index),
            None => factory.set_recording_device_by_guid(id),
        };
        swap(self.records(), || factory.stop_recording(), select, || self.record())
    }

    pub fn use_speaker(&self, id: &str) -> Result<()> {
        let factory = &self.0.0.factory;
        let select = || match number(id) {
            Some(index) => factory.set_playout_device(index),
            None => factory.set_playout_device_by_guid(id),
        };
        swap(self.plays(), || factory.stop_playout(), select, || self.play())
    }

    /// Turns the microphone on.
    pub fn record(&self) -> Result<()> {
        let factory = &self.0.0.factory;
        start(
            "microphone",
            || factory.recording_is_initialized() || factory.init_recording(),
            || factory.start_recording(),
            || factory.stop_recording(),
        )
    }

    pub fn play(&self) -> Result<()> {
        let factory = &self.0.0.factory;
        start(
            "speaker",
            || factory.playout_is_initialized() || factory.init_playout(),
            || factory.start_playout(),
            || factory.stop_playout(),
        )
    }

    /// Turns the microphone on, or off for as long as it is not allowed: then WebRTC does not turn
    /// it on by itself either. Playing goes on.
    pub fn allow_recording(&self, allowed: bool) -> Result<()> {
        let factory = &self.0.0.factory;
        if allowed {
            factory.set_adm_recording_enabled(true);
            let started = self.record();
            if started.is_ok() {
                return started;
            }
            factory.stop_recording();
            factory.set_adm_recording_enabled(false);
            return started;
        }
        let stopped = factory.stop_recording();
        factory.set_adm_recording_enabled(false);
        ensure!(stopped, "the microphone stays on");
        Ok(())
    }
}

/// What counting could not tell is nothing.
fn listed(
    many: i16,
    id: impl Fn(u16) -> String,
    name: impl Fn(u16) -> String,
) -> Vec<(String, String)> {
    let one = |index| match id(index) {
        id if id.is_empty() => (format!("{COUNTED}{index}"), name(index)),
        id => (id, name(index)),
    };
    (0..u16::try_from(many).unwrap_or(0)).map(one).collect()
}

/// How the id of something begins that the system only gives a number.
pub const COUNTED: &str = "index:";

fn number(id: &str) -> Option<u16> {
    id.strip_prefix(COUNTED)?.parse().ok()
}

/// WebRTC may start it at the same moment, and then one of the two fails although it runs: it is
/// tried once more. What was only begun does not stay so.
fn start(
    what: &str,
    prepare: impl Fn() -> bool,
    run: impl Fn() -> bool,
    stop: impl Fn() -> bool,
) -> Result<()> {
    if (0..2).any(|_| prepare() && run()) {
        return Ok(());
    }
    stop();
    bail!("the {what} does not start")
}

fn swap(
    was_on: bool,
    stop: impl Fn() -> bool,
    select: impl Fn() -> bool,
    start: impl Fn() -> Result<()>,
) -> Result<()> {
    if was_on && !stop() {
        start()?;
        bail!("the device does not stop");
    }
    let selected = select();
    if was_on {
        start()?;
    }
    ensure!(selected, "there is no such device");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn what_has_no_id_has_a_number() {
        let names = |index| ["Mac", "Headset"][index as usize].to_owned();
        assert_eq!(listed(-1, |_| String::new(), names), []);
        let all = listed(2, |_| String::new(), names);
        assert_eq!(all[1], ("index:1".to_owned(), "Headset".to_owned()));
        assert_eq!(number(&all[1].0), Some(1));
        let all = listed(1, |_| "{0.0.1}".into(), names);
        assert_eq!(number(&all[0].0), None);
    }

    #[test]
    fn who_is_started_by_somebody_else_runs() {
        let tried = Cell::new(0);
        let prepare = || {
            tried.set(tried.get() + 1);
            tried.get() > 1
        };
        assert!(start("it", prepare, || true, || panic!("it runs")).is_ok());
        let stopped = Cell::new(false);
        let stop = || {
            stopped.set(true);
            true
        };
        assert!(start("it", || true, || false, stop).is_err());
        assert!(stopped.get(), "it is taken for running");
    }

    #[test]
    fn what_ran_runs_again_after_a_switch_that_failed() {
        let on = Cell::new(true);
        let turn = |to| {
            on.set(to);
            true
        };
        let start = || {
            turn(true);
            Ok(())
        };
        assert!(swap(true, || turn(false), || false, start).is_err());
        assert!(on.get(), "it was left stopped");
        assert!(swap(true, || turn(false), || true, start).is_ok() && on.get());
        assert!(swap(true, || false, || true, start).is_err() && on.get());
        on.set(false);
        assert!(swap(false, || turn(false), || true, start).is_ok());
        assert!(!on.get(), "choosing another one switched it on");
    }
}
