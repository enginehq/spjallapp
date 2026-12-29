//! The chat windows of Spjalla. [`Window`] holds what a window remembers by itself, [`view`]
//! draws it, a [`spjalla_model::View`] goes in and [`spjalla_model::Ask`]s come out:
//!
//! ```no_run
//! let window = spjalla_ui::Window::new(|ask| println!("{ask:?}")).at_server("example.org");
//! let app = spjalla_ui::app(window);
//! // From any thread, whenever something changed:
//! let handle = app.handle();
//! handle.update(|window, _| window.set_view(spjalla_model::made_up::view()));
//! app.run();
//! ```

pub mod call;
mod chat;
mod composer;
mod details;
mod emoji;
mod icons;
mod line;
mod list;
mod people;
mod pictures;
#[cfg(any(test, feature = "tooling"))]
pub mod scenes;
mod settings;
mod sheets;
mod sign_in;
mod style;
#[cfg(test)]
mod tests;
mod time;
mod view;
mod window;
mod words;

pub use view::view;
pub use window::Window;
pub use words::Lang;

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
        ..AppSpec::without_init("Spjalla", (1080.0, 760.0), view)
    }
}

pub fn app(window: Window) -> App<Window> {
    dress(spec().with_state(window))
}

/// The bar at the top is drawn by the views, around the window's own buttons.
pub fn dress(app: App<Window>) -> App<Window> {
    app.titlebar(Titlebar::new(style::TOP))
}
