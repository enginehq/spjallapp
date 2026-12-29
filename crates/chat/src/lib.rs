//! The chat side: a Matrix account, its chats and messages, all encrypted.
//! It fills in a [`View`] and does what an [`Ask`] says. It knows nothing
//! about windows.

mod account;
mod files;
mod jpeg;
mod keep;
mod lines;
mod list;
mod open;
mod people;
mod safety;
mod send;
mod words;

pub use keep::{InFile, Keychain, Secrets};
pub use matrix_sdk;
pub use words::Language;

use account::House;
use matrix_sdk::Client;
use spjalla_model::{Ask, View};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use words::Words;

pub struct Options {
    /// Where messages and files are kept, encrypted.
    pub home: PathBuf,
    /// Where the key to them is kept.
    pub secrets: Arc<dyn Secrets>,
    /// What this device is called in the list of devices.
    pub device: String,
    pub language: Language,
    /// Called, from any thread, when [`Chat::view`] has something new.
    pub wake: Box<dyn Fn() + Send + Sync>,
}

/// Runs until it is dropped.
pub struct Chat {
    desk: Arc<Desk>,
    asks: mpsc::UnboundedSender<Ask>,
    work: tokio::task::JoinHandle<()>,
}

impl Chat {
    pub fn start(runtime: &Handle, options: Options) -> Self {
        let desk = Arc::new(Desk {
            view: Mutex::default(),
            client: watch::channel(None).0,
            words: Words(options.language),
            options,
        });
        let (asks, waiting) = mpsc::unbounded_channel();
        let work = runtime.spawn(work(desk.clone(), waiting));
        Self { desk, asks, work }
    }

    pub fn view(&self) -> View {
        self.desk.view.lock().unwrap().clone()
    }

    pub fn ask(&self, ask: Ask) {
        // Fails only when the work is over, and then nobody waits for it.
        let _ = self.asks.send(ask);
    }

    /// The account, for calls; nothing while signed out.
    pub fn client(&self) -> watch::Receiver<Option<Client>> {
        self.desk.client.subscribe()
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.work.abort();
    }
}

/// What everything here shares: the view being filled in, and how the app
/// wants things.
struct Desk {
    view: Mutex<View>,
    client: watch::Sender<Option<Client>>,
    words: Words,
    options: Options,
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
                self.trouble(self.words.error(&error));
                None
            }
        }
    }
}

async fn work(desk: Arc<Desk>, mut asks: mpsc::UnboundedReceiver<Ask>) {
    let mut house = account::restore(&desk).await;
    loop {
        let ask = match &mut house {
            // The server may end the session at any time.
            Some(home) => tokio::select! {
                ask = asks.recv() => ask,
                () = home.thrown_out() => {
                    house = None;
                    account::forget(&desk, Some(desk.words.thrown_out())).await;
                    continue;
                }
            },
            None => asks.recv().await,
        };
        let Some(ask) = ask else { return };
        log::debug!("{ask:?}");
        match (ask, &house) {
            (Ask::Dismiss, _) => desk.change(|view| view.trouble = None),
            (
                Ask::SignIn {
                    server,
                    name,
                    password,
                },
                None,
            ) => {
                house = account::sign_in(&desk, &server, &name, &password).await;
            }
            (Ask::SignUp(new), None) => house = account::sign_up(&desk, &new).await,
            (Ask::SignOut, Some(home)) => {
                home.sign_out().await;
                house = None;
                account::forget(&desk, None).await;
            }
            (ask, Some(home)) => House::ask(home, ask).await,
            (ask, None) => log::warn!("{ask:?} while signed out"),
        }
    }
}
