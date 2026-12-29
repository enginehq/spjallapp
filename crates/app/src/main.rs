// Without this Windows opens a terminal beside the window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    spjalla_app::main();
}
