//! The chat windows of Spjallapp. [`Window`] holds what a window remembers by itself, [`view`]
//! draws it, a [`spjallapp_model::View`] goes in and [`spjallapp_model::Ask`]s come out:
//!
//! ```no_run
//! let window = spjallapp_ui::Window::new(|ask| println!("{ask:?}")).at_server("example.org");
//! let app = spjallapp_ui::app(window);
//! // From any thread, whenever something changed:
//! let handle = app.handle();
//! handle.update(|window, _| window.set_view(spjallapp_model::made_up::view()));
//! app.run();
//! ```

mod album;
pub mod call;
mod chat;
mod composer;
mod details;
mod document;
mod emoji;
mod find;
mod full;
mod icons;
mod line;
mod list;
mod lock;
mod marks;
mod mention;
mod newer;
mod panel;
mod past;
mod people;
mod photos;
mod pictures;
mod player;
mod reader;
mod report;
#[cfg(any(test, feature = "tooling"))]
pub mod scenes;
mod settings;
mod sheets;
mod sidebar;
mod sign_in;
#[cfg(any(test, feature = "tooling"))]
mod site;
mod style;
mod swipe;
#[cfg(test)]
mod tests;
mod theme;
mod time;
mod view;
pub mod welcome;
mod window;
mod words;

pub use newer::Newer;
pub use photos::place_for_photo;
pub use reader::{Opens, Reader};
pub use sidebar::Sidebar;
pub use theme::Theme;
pub use view::view;
pub use window::{Notices, Window};

use rune::{App, AppSpec, Titlebar};

/// The window as Rune wants it, for an app that adds to it before it runs.
pub fn spec() -> AppSpec<Window> {
    AppSpec {
        min_size: Some((360.0, 420.0)),
        // The system's own typeface: people read it all day in everything else.
        families: ("system-ui", "ui-monospace"),
        setup: Some(Window::start),
        poll: Some(Window::poll),
        on_key: Some(Window::key),
        ..AppSpec::without_init("Spjallapp", (1080.0, 760.0), view)
    }
}

pub fn app(window: Window) -> App<Window> {
    let app = dress(spec().with_state(window));
    // The view hears of it with the next picture, and an app that was left draws none: what comes
    // meanwhile would count as seen.
    #[cfg(target_os = "android")]
    let app = app.on_focus(|window, on, _| window.became_active(on));
    app
}

/// The bar at the top is drawn by the views, around the window's own buttons.
pub fn dress(app: App<Window>) -> App<Window> {
    app.titlebar(Titlebar::new(style::TOP))
}
