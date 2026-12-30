//! People with their own devices, for tests of what they see of each other.

#![allow(dead_code)]

use spjallapp_chat::{Chat, InFile, Options, Secrets};
use spjallapp_model::*;
use spjallapp_servers::{INVITE, Servers};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::Notify;

pub const PASSWORD: &str = "a long one that nobody guesses";

pub struct Device {
    pub chat: Chat,
    pub name: &'static str,
    news: Arc<Notify>,
    home: Arc<TempDir>,
}

/// Turns on the log when `RUST_LOG` is set.
pub fn servers() -> Option<Servers> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    Servers::start().expect("servers")
}

impl Device {
    /// A new device on which nobody has signed in.
    pub fn new(name: &'static str) -> Self {
        Self::at(name, Arc::new(tempfile::tempdir().unwrap()))
    }

    /// The same with another place for the secret.
    pub fn with(name: &'static str, secrets: Arc<dyn Secrets>) -> Self {
        Self::made(name, Arc::new(tempfile::tempdir().unwrap()), secrets)
    }

    fn at(name: &'static str, home: Arc<TempDir>) -> Self {
        let secrets = Arc::new(InFile(home.path().join("session")));
        Self::made(name, home, secrets)
    }

    fn made(name: &'static str, home: Arc<TempDir>, secrets: Arc<dyn Secrets>) -> Self {
        let news = Arc::new(Notify::new());
        let wake = news.clone();
        let chat = Chat::start(
            &tokio::runtime::Handle::current(),
            Options {
                home: home.path().join("store"),
                secrets,
                spare: Some(home.path().join("spare")),
                device: format!("{name}’s computer"),
                wake: Box::new(move || wake.notify_one()),
            },
        );
        Self { chat, name, news, home }
    }

    /// The app is closed and opened again.
    pub async fn restart(self) -> Self {
        let name = self.name;
        Self::open_again(name, self.close().await)
    }

    /// Gives what [`Device::open_again`] needs.
    pub async fn close(self) -> Arc<TempDir> {
        let Self { chat, home, .. } = self;
        chat.close().await;
        home
    }

    pub fn open_again(name: &'static str, home: Arc<TempDir>) -> Self {
        Self::at(name, home)
    }

    /// The same, but for an app that just ends. `runtime` is what it ran on.
    pub fn crash(self, runtime: tokio::runtime::Runtime) -> Self {
        let Self { chat, name, home, .. } = self;
        runtime.shutdown_background();
        drop(chat);
        Self::at(name, home)
    }

    pub fn home(&self) -> PathBuf {
        self.home.path().into()
    }

    pub fn store(&self) -> PathBuf {
        self.home.path().join("store")
    }

    /// Somebody new.
    pub async fn sign_up(name: &'static str, servers: &Servers) -> Self {
        let device = Self::new(name);
        device.until("the sign-in window", signed_out).await;
        device.chat.ask(Ask::SignUp(NewAccount {
            server: servers.chat.clone(),
            name: name.into(),
            password: PASSWORD.into(),
            invite: INVITE.into(),
        }));
        device.until("signed in", online).await;
        device
            .until("a trusted device", |view| {
                (view.safety.device == spjallapp_model::Device::Trusted).then_some(())
            })
            .await;
        device
    }

    /// One more device of somebody.
    pub async fn sign_in(name: &'static str, servers: &Servers) -> Self {
        let device = Self::new(name);
        device.until("the sign-in window", signed_out).await;
        device.chat.ask(Ask::SignIn {
            server: servers.chat.clone(),
            name: name.into(),
            password: PASSWORD.into(),
        });
        device.until("signed in", online).await;
        device
    }

    pub fn id(&self) -> PersonId {
        match self.chat.view().stage {
            Stage::Ready { me, .. } => me.id,
            other => panic!("{} is not signed in: {other:?}", self.name),
        }
    }

    /// Waits for something to be in the view.
    pub async fn until<T>(&self, what: &str, mut look: impl FnMut(&View) -> Option<T>) -> T {
        let found = async {
            loop {
                if let Some(found) = look(&self.chat.view()) {
                    return found;
                }
                self.news.notified().await;
            }
        };
        match tokio::time::timeout(Duration::from_secs(60), found).await {
            Ok(found) => found,
            Err(_) => {
                panic!("{} waited in vain for {what}; the view: {:#?}", self.name, self.chat.view())
            }
        }
    }

    pub async fn invited(&self) -> ChatId {
        self.until("an invitation", |view| {
            view.chats
                .iter()
                .find(|chat| matches!(chat.standing, Standing::Invited { .. }))
                .map(|chat| chat.id.clone())
        })
        .await
    }

    pub async fn open(&self) -> Arc<OpenChat> {
        self.until("an open chat", |view| view.open.clone()).await
    }

    pub async fn accept(&self) -> ChatId {
        let id = self.invited().await;
        self.chat.ask(Ask::Accept(id.clone()));
        let open = self.open().await;
        assert_eq!(open.id, id);
        id
    }

    /// Waits until everybody in the open chat has joined.
    pub async fn joined(&self, count: usize) {
        self.until("everybody", |view| {
            let open = view.open.as_ref()?;
            (open.members.iter().filter(|member| !member.invited).count() == count).then_some(())
        })
        .await;
    }

    pub fn say(&self, text: &str) {
        self.chat.ask(Ask::Say { text: text.into(), reply: None });
    }

    /// Waits for a message that says `text`, sent and received.
    pub async fn hears(&self, text: &str) -> (LineId, Arc<Message>) {
        self.message(text, |message| message.sent == Sent::Yes).await
    }

    pub async fn message(
        &self,
        text: &str,
        is: impl Fn(&Message) -> bool,
    ) -> (LineId, Arc<Message>) {
        self.until(&format!("“{text}”"), |view| {
            let (line, message) = find(view, |message| said(message) == Some(text))?;
            is(&message).then_some((line, message))
        })
        .await
    }
}

fn signed_out(view: &View) -> Option<()> {
    matches!(view.stage, Stage::SignedOut { .. }).then_some(())
}

fn online(view: &View) -> Option<()> {
    if let Stage::SignedOut { why: Some(why), .. } = &view.stage {
        panic!("could not sign in: {why}");
    }
    (matches!(view.stage, Stage::Ready { .. }) && view.line == Line::Online).then_some(())
}

pub fn said(message: &Message) -> Option<&str> {
    match &message.body {
        Body::Text(text) | Body::Emote(text) => Some(text),
        _ => None,
    }
}

/// The newest message that is like this.
pub fn find(view: &View, is: impl Fn(&Message) -> bool) -> Option<(LineId, Arc<Message>)> {
    view.open.as_ref()?.lines.iter().rev().find_map(|row| {
        let What::Message(message) = &row.what else {
            return None;
        };
        is(message).then(|| (row.id.clone(), message.clone()))
    })
}
