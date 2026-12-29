//! Notices, and the number on the app's icon.

use std::sync::Arc;

use rune::AppHandle;
use rune_notify::{Identity, Notification, Urgency};
use spjalla_model::ChatId;
use spjalla_ui::Window;

use crate::notices::{About, Told};

/// Whose notices they are: two accounts at once are one app to the system, and may be in the same
/// chat.
#[derive(Clone)]
pub struct Tell(pub Arc<str>);

/// Before any window opens. `open` is called, from any thread, when somebody presses a notice.
pub fn start(account: &str, open: impl Fn(ChatId) + Send + Sync + 'static) -> Tell {
    let tell = Tell(format!("{account} ").into());
    if let Err(error) = rune_notify::register(&Identity::new(crate::ID, "Spjallapp")) {
        log::warn!("no notices: {error}");
    }
    let mine = tell.0.clone();
    rune_notify::on_click(move |click| {
        if let Some(name) = click.id.strip_prefix(&*mine) {
            open(About::chat(name));
        }
    });
    // From before the app was closed. Nobody knows any more which of them have been read since,
    // and the list shows what is new.
    // Windows does not list them, but forgets them together.
    #[cfg(windows)]
    rune_notify::remove_group(&tell.group(""));
    // An iPhone keeps the number as well while the app is closed.
    #[cfg(target_os = "ios")]
    rune_notify::set_badge(0);
    let mine = tell.0.clone();
    rune_notify::delivered(move |all| {
        let old = all.iter().map(|one| &*one.id);
        rune_notify::remove(&old.filter(|id| id.starts_with(&*mine)).collect::<Vec<_>>());
    });
    tell
}

impl Tell {
    pub fn tell(&self, told: Told, handle: &AppHandle<Window>) {
        let name = |about: &About| format!("{}{}", self.0, about.name());
        tell(told, handle, name, |name| self.group(name));
    }

    /// What belongs together. Linux would show only the newest of each group.
    fn group(&self, name: &str) -> String {
        if cfg!(windows) { self.0.trim_end().into() } else { name.into() }
    }
}

fn tell(
    told: Told,
    handle: &AppHandle<Window>,
    name: impl Fn(&About) -> String,
    group: impl Fn(&str) -> String,
) {
    if let Some(waiting) = told.waiting {
        handle.update(move |_, _| {
            #[cfg(target_os = "ios")]
            rune_notify::set_badge(waiting);
            // Not every system has a place for it.
            #[cfg(not(target_os = "ios"))]
            if let Err(error) = rune::taskbar::set_app_badge(Some(waiting)) {
                log::debug!("no number on the icon: {error}");
            }
        });
    }
    if told.ask {
        rune_notify::request_permission(|answer| log::info!("notices: {answer:?}"));
    }
    for notice in told.new {
        let call = matches!(notice.about, About::Call(_));
        let urgency = if call { Urgency::Critical } else { Urgency::Normal };
        let id = name(&notice.about);
        let group = group(&id);
        rune_notify::post(
            &Notification::new(id, notice.title)
                .body(notice.text)
                .group(group)
                .urgency(urgency)
                // A call rings by itself.
                .sound(!call),
        );
    }
    let read: Vec<_> = told.read.iter().map(name).collect();
    rune_notify::remove(&read.iter().map(String::as_str).collect::<Vec<_>>());
}
