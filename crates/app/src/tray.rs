//! The icon beside the clock, on systems without a Dock: calls ring while no window is open, and
//! this is the way back to it and the way out.

use rune::{AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use spjallapp_ui::Window;

use crate::words::Words;

const OPEN: &str = "open";
const QUIT: &str = "quit";

/// It stays for as long as what this gives is kept.
pub fn show(handle: AppHandle<Window>, words: Words) -> Option<Tray> {
    let tray =
        TrayIcon::from_png_resized(include_bytes!("../icon/icon.png"), 32).and_then(|icon| {
            let spec = TraySpec::new(crate::ID, "Spjallapp", icon)
                .icon_name(crate::ID)
                .tooltip("Spjallapp")
                .menu(vec![
                    TrayItem::action(OPEN, words.open()),
                    TrayItem::Separator,
                    TrayItem::action(QUIT, words.quit()),
                ]);
            Tray::new(spec, move |event| match event {
                TrayEvent::Activate { .. } => handle.open(),
                TrayEvent::Menu(id) if id == OPEN => handle.open(),
                TrayEvent::Menu(id) if id == QUIT => handle.quit(),
                _ => {}
            })
        });
    tray.inspect_err(|error| log::warn!("no icon beside the clock: {error}")).ok()
}
