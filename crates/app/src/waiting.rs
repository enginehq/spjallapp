//! Android: messages and calls while the app is closed. A service keeps the process alive, and this
//! goes on in it: all of the app but its window. See crates/android/kotlin/Waiting.kt.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, bail};
use rune_notify::Identity;
use spjallapp_chat::Secrets;

use crate::secrets::OnPhone;
use crate::{Core, How, PassOn, android, telling};

struct Going {
    core: Core,
    _alone: std::fs::File,
}

static NOW: Mutex<Option<Going>> = Mutex::new(None);

/// `files` is the app's own folder. Nothing happens where nobody ever signed in.
pub fn start(files: &Path) -> Result<()> {
    let mut now = NOW.lock().unwrap();
    if now.is_some() {
        bail!("it goes on already");
    }
    crate::log_to_stderr();
    android::is_closed(true);
    let name = "main";
    let home = files.join("Spjallapp").join(name);
    let alone = crate::alone(&home)?;
    let secrets: Arc<dyn Secrets> = Arc::new(OnPhone { name: name.into(), home: home.clone() });
    let telling = telling::Chosen::new(vec![home.join("notices")]);
    if let Err(error) = rune_notify::register(&Identity::new(crate::ID, "Spjallapp")) {
        log::warn!("no notices: {error}");
    }
    let core = Core::start(How { home, secrets, spare: None, links: None, made_up: false })?;
    android::hurries(&core.chat, &core.changed);
    core.runtime.spawn(crate::pass_on(PassOn {
        chat: core.chat.clone(),
        calls: core.calls(Arc::new(|| ())),
        by_link: core.by_link.clone(),
        // Those that are still on the screen stay: they are not read yet.
        tell: crate::tell::Tell::of(crate::ID),
        telling,
        window: None,
        changed: core.changed.clone(),
        focused: Arc::default(),
        read: Arc::default(),
        heard: true,
    }));
    core.changed.notify_one();
    *now = Some(Going { core, _alone: alone });
    Ok(())
}

/// The app opens and has the chats for itself, or it is not to wait any more. Blocks until nothing
/// is written any more.
pub fn stop() {
    android::is_closed(false);
    let going = NOW.lock().unwrap().take();
    if let Some(Going { core, _alone }) = going {
        core.bye(Duration::from_secs(4));
        // Without waiting for what may still look up a name.
        core.runtime.shutdown_background();
    }
}
