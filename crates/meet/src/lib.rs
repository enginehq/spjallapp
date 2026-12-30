//! Calls in chats: who is in one, ringing, everybody's keys, and the call itself. It fills in a
//! [`CallsView`] and does what a [`CallAsk`] says. It knows nothing about windows.
//!
//! Who is in a call, the keys and the ringing are MatrixRTC, and the library for that does them.
//! The sound and the pictures go through `spjallapp-call`. This crate puts the two together, and
//! says who may be heard and seen: only a device that its owner has signed.

mod current;
mod devices;
pub mod link;
mod made_up;
mod media;
mod ours;
mod ring;
mod trust;
mod view;
mod work;

pub use devices::{Chosen, Device, Devices, Found};
pub use made_up::MadeUp;
pub use matrix_rtc_core::EncryptionConfig;
pub use media::{Broken, Captured, Media, Sound};
pub use spjallapp_call as call;
pub use view::{
    CallAsk, CallsView, Current, Ended, Invite, Link, Ongoing, Somebody, Stage, Video, Why,
};

use std::sync::{Arc, Mutex};
use std::time::Duration;

use matrix_sdk::Client;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot, watch};

pub struct Options {
    /// The microphone, the camera and the screen.
    pub media: Arc<dyn Media>,
    /// How long it rings before nobody is said to have answered. At most two minutes.
    pub ring_for: Duration,
    /// When keys change: see [`EncryptionConfig`].
    pub keys: EncryptionConfig,
    /// How long the server waits for a sign of life before it takes us out of a call.
    pub gone_after: Duration,
    /// How long it takes to join, as with a slow server.
    #[cfg(feature = "testing")]
    pub joining_takes: Duration,
    /// Called, from any thread, when [`Meet::view`] has something new.
    pub wake: Box<dyn Fn() + Send + Sync>,
}

impl Options {
    pub fn new(media: Arc<dyn Media>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            media,
            ring_for: Duration::from_secs(60),
            keys: EncryptionConfig::default(),
            gone_after: Duration::from_secs(30),
            #[cfg(feature = "testing")]
            joining_takes: Duration::ZERO,
            wake: Box::new(wake),
        }
    }
}

/// Runs until it is dropped. A call that is on is then left as when the app dies: the others see
/// us go when the server has not heard from us for a while. [`Meet::stop`] leaves properly.
pub struct Meet {
    desk: Arc<Desk>,
    asks: mpsc::UnboundedSender<work::Order>,
    work: tokio::task::JoinHandle<()>,
}

impl Meet {
    /// Follows `client`, which has the account that is signed in: `Chat::client()`.
    pub fn start(
        runtime: &Handle,
        client: watch::Receiver<Option<Client>>,
        options: Options,
    ) -> Self {
        // Pictures are shown as they come. It must be said before the first call of the app.
        if let Err(error) = livekit::webrtc::enable_zero_playout_delay() {
            log::warn!("playback keeps its buffer: {error}");
        }
        let desk = Arc::new(Desk::new(options));
        let (asks, waiting) = mpsc::unbounded_channel();
        let work = runtime.spawn(work::run(desk.clone(), client, waiting));
        Self { desk, asks, work }
    }

    pub fn view(&self) -> CallsView {
        self.desk.view.lock().unwrap().clone()
    }

    pub fn ask(&self, ask: CallAsk) {
        // Fails only when the work is over, and then nobody waits for it.
        let _ = self.asks.send(work::Order::Ask(ask));
    }

    /// The keys of the last call, to see what somebody who kept them can still do with them.
    #[cfg(feature = "testing")]
    pub fn keys(&self) -> Option<spjallapp_call::Keys> {
        self.desk.keys.lock().unwrap().clone()
    }

    /// The last call, to disturb its connection.
    #[cfg(feature = "testing")]
    pub fn call(&self) -> Option<Arc<spjallapp_call::Call>> {
        self.desk.call.lock().unwrap().clone()
    }

    /// What comes out of the microphone of [`Somebody::id`], after it was decrypted.
    #[cfg(feature = "testing")]
    pub fn sound_of(&self, id: &str) -> Option<livekit::webrtc::audio_track::RtcAudioTrack> {
        let name = self.desk.names.lock().unwrap().get(id)?.clone();
        let there = self.call()?.room().remote_participants();
        let person = there.into_values().find(|person| person.identity().as_str() == name)?;
        person.track_publications().into_values().find_map(|one| match one.track()? {
            livekit::prelude::RemoteTrack::Audio(track) => Some(track.rtc_track()),
            livekit::prelude::RemoteTrack::Video(_) => None,
        })
    }

    /// Leaves, and waits until we are in no call any more and the server has told the others, or a
    /// few seconds when it does not answer. What was asked before this is done first, so a call that
    /// was just being started is over then too.
    pub async fn left(&self) {
        let (done, wait) = oneshot::channel();
        let _ = self.asks.send(work::Order::Leave(done));
        // Nobody answers when whoever was signed in no longer is, and then the call goes as well.
        if wait.await.is_err() {
            while self.view().current.is_some() && !self.work.is_finished() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }

    /// Leaves the call and says so to the others, before the app closes. What is asked after
    /// that is not heard.
    pub async fn stop(&self) {
        let (done, wait) = oneshot::channel();
        let _ = self.asks.send(work::Order::Stop(done));
        let _ = tokio::time::timeout(Duration::from_secs(5), wait).await;
    }
}

impl Drop for Meet {
    fn drop(&mut self) {
        self.work.abort();
    }
}

/// What everything here shares: the view being filled in, and how the app wants things.
struct Desk {
    view: Mutex<CallsView>,
    options: Options,
    #[cfg(feature = "testing")]
    keys: Mutex<Option<spjallapp_call::Keys>>,
    #[cfg(feature = "testing")]
    call: Mutex<Option<Arc<spjallapp_call::Call>>>,
    /// What those who may be heard are called on the call's server, by [`Somebody::id`].
    #[cfg(feature = "testing")]
    names: Mutex<std::collections::HashMap<Arc<str>, String>>,
}

impl Desk {
    fn new(options: Options) -> Self {
        Self {
            view: Mutex::default(),
            options,
            #[cfg(feature = "testing")]
            keys: Mutex::default(),
            #[cfg(feature = "testing")]
            call: Mutex::default(),
            #[cfg(feature = "testing")]
            names: Mutex::default(),
        }
    }

    /// Wakes the app only when something is different.
    fn change(&self, change: impl FnOnce(&mut CallsView)) {
        let mut view = self.view.lock().unwrap();
        let mut next = view.clone();
        change(&mut next);
        if *view != next {
            *view = next;
            drop(view);
            (self.options.wake)();
        }
    }
}
