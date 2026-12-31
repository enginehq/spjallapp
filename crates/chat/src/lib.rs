//! The chat side: a Matrix account, its chats and messages, all encrypted.
//! It fills in a [`View`] and does what an [`Ask`] says. It knows nothing
//! about windows.

mod account;
mod block;
mod devices;
mod files;
mod jpeg;
mod keep;
mod lines;
mod list;
mod marks;
mod movie;
mod open;
mod past;
mod peek;
mod people;
mod quiet;
mod reading;
mod received;
mod safety;
mod search;
mod send;
mod shared;
mod shelf;
mod unsent;
mod woken;
mod words;

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub use keep::Keychain;
pub use keep::{InFile, Secrets};
pub use matrix_sdk;
pub use peek::{Said, peek};
pub use spjallapp_push::Key;
pub use woken::Phone;
pub use words::{invited, new_from, new_message, started};

use account::House;
use futures_util::future::BoxFuture;
use matrix_sdk::Client;
use spjallapp_model::{Ask, ChatId, Person, PersonId, View};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

pub struct Options {
    /// Where messages and files are kept, encrypted.
    pub home: PathBuf,
    /// Where the key to them is kept.
    pub secrets: Arc<dyn Secrets>,
    /// Where [`peek`] finds a copy of the keys to the messages, sealed as they are. A folder for
    /// nothing else.
    pub spare: Option<PathBuf>,
    /// What this device is called in the list of devices.
    pub device: String,
    /// Called, from any thread, when [`Chat::view`] has something new.
    pub wake: Box<dyn Fn() + Send + Sync>,
}

/// Runs until it is dropped, or better [`Chat::close`]d.
pub struct Chat {
    desk: Arc<Desk>,
    asks: mpsc::UnboundedSender<Option<Ask>>,
    work: Mutex<Option<JoinHandle<()>>>,
}

impl Chat {
    pub fn start(runtime: &Handle, options: Options) -> Self {
        let desk = Arc::new(Desk {
            view: Mutex::default(),
            client: watch::channel(None).0,
            options,
            house: Mutex::default(),
            before_sign_out: OnceLock::new(),
            phone: watch::channel(None).0,
            wakes: watch::channel(false).0,
        });
        let (asks, waiting) = mpsc::unbounded_channel();
        let work = runtime.spawn(work(desk.clone(), waiting));
        Self { desk, asks, work: Mutex::new(Some(work)) }
    }

    pub fn view(&self) -> View {
        self.desk.view.lock().unwrap().clone()
    }

    pub fn ask(&self, ask: Ask) {
        // Fails only when the work is over, and then nobody waits for it.
        let _ = self.asks.send(Some(ask));
    }

    /// Somebody in a chat, whether or not it is open.
    pub async fn person(&self, chat: &ChatId, who: &PersonId) -> Person {
        let house = self.desk.house.lock().unwrap().upgrade();
        match house {
            Some(house) => house.somebody(chat, who).await,
            None => people::unknown(who),
        }
    }

    /// Stops, and waits until nothing is written to the disk any more. What is
    /// still to be sent goes when the app is started again.
    pub async fn close(&self) {
        let _ = self.asks.send(None);
        let work = self.work.lock().unwrap().take();
        if let Some(work) = work {
            let _ = work.await;
        }
    }

    /// What is to be done before an account is gone from here, while it still can be used: leaving
    /// its calls. Given once.
    pub fn before_sign_out(
        &self,
        work: impl Fn() -> BoxFuture<'static, ()> + Send + Sync + 'static,
    ) {
        let _ = self.desk.before_sign_out.set(Box::new(work));
    }

    /// Has the server wake this phone, from now on and whoever signs in.
    pub fn wake_by(&self, phone: Phone) {
        self.desk.phone.send_if_modified(|known| {
            let new = known.as_ref() != Some(&phone);
            *known = Some(phone);
            new
        });
    }

    /// Whether the server does that. Then the phone tells of what comes while nobody looks, and the
    /// app need not.
    pub fn is_woken(&self) -> bool {
        *self.desk.wakes.borrow()
    }

    /// Asks the server for news now. An app that slept has a connection that may be dead, and would
    /// wait a while before it noticed.
    pub fn hurry(&self) {
        let house = self.desk.house.lock().unwrap().upgrade();
        if let Some(house) = house {
            house.run({
                let house = house.clone();
                async move {
                    let _alone = house.connecting.lock().await;
                    house.sync.stop().await;
                    house.sync.start().await;
                }
            });
        }
    }

    /// The account, for calls; nothing while signed out.
    pub fn client(&self) -> watch::Receiver<Option<Client>> {
        self.desk.client.subscribe()
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        // Not just cut off: what runs for the account holds on to itself.
        let _ = self.asks.send(None);
    }
}

/// What everything here shares: the view being filled in, and how the app
/// wants things.
struct Desk {
    view: Mutex<View>,
    client: watch::Sender<Option<Client>>,
    options: Options,
    /// While somebody is signed in.
    house: Mutex<Weak<House>>,
    before_sign_out: OnceLock<Box<dyn Fn() -> BoxFuture<'static, ()> + Send + Sync>>,
    phone: watch::Sender<Option<Phone>>,
    /// The server wakes it for the account that is signed in.
    wakes: watch::Sender<bool>,
}

impl Desk {
    fn change<T>(&self, change: impl FnOnce(&mut View) -> T) -> T {
        let answer = change(&mut self.view.lock().unwrap());
        (self.options.wake)();
        answer
    }

    fn trouble(&self, what: impl Into<Arc<str>>) {
        let what = what.into();
        log::warn!("{what}");
        self.change(|view| view.trouble = Some(what));
    }

    /// Shows what went wrong, if something did.
    fn check<T>(&self, did: anyhow::Result<T>) -> Option<T> {
        match did {
            Ok(it) => Some(it),
            Err(error) => {
                log::warn!("{error:#}");
                self.trouble(words::error(&error));
                None
            }
        }
    }
}

async fn work(desk: Arc<Desk>, mut asks: mpsc::UnboundedReceiver<Option<Ask>>) {
    let mut house = account::restore(&desk).await;
    loop {
        let ask = match &mut house {
            // The server may end the session at any time.
            Some(home) => tokio::select! {
                ask = asks.recv() => ask,
                // Only this is waited for beside the asks: the next one would cut the rest short.
                () = home.thrown_out.notified() => {
                    home.shut().await;
                    let folder = home.folder.clone();
                    house = None;
                    account::forget(&desk, Some(words::thrown_out()), &folder).await;
                    continue;
                }
            },
            None => asks.recv().await,
        };
        let Some(ask) = ask.flatten() else {
            if let Some(home) = &house {
                home.close().await;
            }
            return;
        };
        log::debug!("{ask:?}");
        match (ask, &house) {
            (Ask::Dismiss, _) => desk.change(|view| view.trouble = None),
            (Ask::SignIn { server, name, password }, None) => {
                house = account::sign_in(&desk, &server, &name, &password).await;
            }
            (Ask::SignUp(new), None) => house = account::sign_up(&desk, &new).await,
            (Ask::SignOut { anyway, told }, Some(home)) => {
                // Not even "anyway": nobody was asked about the key, or told that there is no backup.
                if home.key_waits().await
                    || !anyway && !home.can_go().await
                    || home.backup_gone(told)
                {
                    desk.change(|view| view.safety.behind += 1);
                    continue;
                }
                // From here on nothing is lost, or it was agreed to: if the app ends now, the rest
                // is done when it starts again.
                account::note_leaving(&desk);
                if let Some(work) = desk.before_sign_out.get()
                    && tokio::time::timeout(Duration::from_secs(10), work()).await.is_err()
                {
                    log::warn!("signing out does not wait any longer");
                }
                home.sign_out().await;
                let folder = home.folder.clone();
                house = None;
                account::forget(&desk, None, &folder).await;
            }
            (Ask::DeleteAccount { password }, Some(home)) => {
                // First, so that nothing is removed here with a wrong password. The server ends this
                // session with it, and if the app ends now it finds that out the next time.
                if desk.check(home.delete_account(&password).await).is_none() {
                    continue;
                }
                account::note_leaving(&desk);
                home.shut().await;
                let folder = home.folder.clone();
                house = None;
                account::forget(&desk, None, &folder).await;
            }
            (ask, Some(home)) => House::ask(home, ask).await,
            (ask, None) => log::warn!("{ask:?} while signed out"),
        }
    }
}
