//! The chats and the calls, which go on with a window or without one.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rune::Waker;
use spjallapp_chat::{Chat, Options, Secrets};
use spjallapp_meet::Meet;
use spjallapp_ui::call as ui;
use tokio::runtime::Runtime;
use tokio::sync::Notify;

use crate::calls::Calls;
use crate::devices::Chosen;
use crate::links::ByLink;

pub struct How {
    /// Where messages are kept.
    pub home: PathBuf,
    /// Where the key to them is.
    pub secrets: Arc<dyn Secrets>,
    /// See [`Options::spare`].
    pub spare: Option<PathBuf>,
    /// Where call links are made, instead of on the account's server.
    pub links: Option<String>,
    /// Made-up sound and pictures, for tests.
    pub made_up: bool,
}

pub struct Core {
    pub runtime: Runtime,
    /// Something is new.
    pub changed: Arc<Notify>,
    pub chat: Arc<Chat>,
    pub meet: Arc<Meet>,
    pub by_link: Arc<ByLink>,
    pub devices: Arc<Chosen>,
}

impl Core {
    pub fn start(how: How) -> Result<Self> {
        let How { home, secrets, spare, links, made_up } = how;
        let choice = home.join("devices");
        let runtime = tokio::runtime::Runtime::new()?;
        let changed = Arc::new(Notify::new());
        let chat = Arc::new(Chat::start(
            runtime.handle(),
            Options {
                home,
                secrets,
                spare,
                device: device(),
                wake: Box::new({
                    let changed = changed.clone();
                    move || changed.notify_one()
                }),
            },
        ));

        let media: Arc<dyn spjallapp_meet::Media> = if made_up {
            Arc::new(spjallapp_meet::MadeUp::default())
        } else {
            Arc::new(spjallapp_meet::Devices::default())
        };
        let meet = Arc::new(Meet::start(
            runtime.handle(),
            chat.client(),
            spjallapp_meet::Options::new(media.clone(), {
                let changed = changed.clone();
                move || changed.notify_one()
            }),
        ));
        let by_link = ByLink::new(
            chat.clone(),
            meet.clone(),
            media.clone(),
            runtime.handle().clone(),
            links,
            {
                let changed = changed.clone();
                Arc::new(move || changed.notify_one())
            },
        );

        let devices = Arc::new(Chosen::new(
            media,
            choice,
            {
                let changed = changed.clone();
                move || changed.notify_one()
            },
            {
                let by_link = by_link.clone();
                move || by_link.ask(ui::CallAsk::Use(ui::DeviceKind::Camera, None))
            },
        ));

        // The others see at once that we are gone, and not first when the server misses us.
        chat.before_sign_out({
            // It has the chat, which must not have it.
            let by_link = Arc::downgrade(&by_link);
            move || {
                let by_link = by_link.upgrade();
                Box::pin(async move {
                    if let Some(by_link) = by_link {
                        by_link.out().await;
                    }
                })
            }
        });

        Ok(Self { runtime, changed, chat, meet, by_link, devices })
    }

    /// `redraw` is called when a video has a new picture.
    pub fn calls(&self, redraw: Waker) -> Calls {
        let changed = self.changed.clone();
        Calls::new(
            self.meet.clone(),
            self.chat.clone(),
            self.by_link.clone(),
            self.devices.clone(),
            redraw,
            Arc::new(move || changed.notify_one()),
        )
    }

    /// Leaves the call and closes the chats. A server that does not answer must not keep the app
    /// from closing.
    pub fn bye(&self, longest: Duration) {
        self.runtime.block_on(async {
            // Leaving a call needs the account.
            let bye = async {
                self.by_link.out().await;
                self.meet.stop().await;
                self.chat.close().await;
            };
            let _ = tokio::time::timeout(longest, bye).await;
        });
    }
}

/// What the others see in a list of devices.
fn device() -> String {
    let system = match std::env::consts::OS {
        "macos" => "Mac",
        "windows" => "Windows",
        "linux" => "Linux",
        "ios" => "iPhone",
        "android" => "Android",
        other => other,
    };
    format!("Spjallapp, {system}")
}
