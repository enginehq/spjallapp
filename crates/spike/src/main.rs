//! Phase 0: a Rune window with an end-to-end encrypted call in it.
//!
//! Start `livekit-server --config server/this-machine.yaml`, run this twice, and give the second
//! one what "Copy invite" of the first one copied.

mod backend;
mod camera_test;
mod view;

use clap::Parser;
use rune::{AppSpec, Titlebar, WindowOptions};

#[derive(Parser, Clone, Debug)]
#[command(name = "spjalla-spike")]
pub struct Args {
    #[arg(long, default_value = "ws://127.0.0.1:7880")]
    pub url: String,
    #[arg(long, default_value = "spjall")]
    pub room: String,
    /// What the others see. Must differ from theirs.
    #[arg(long, default_value_t = format!("mac-{}", std::process::id()))]
    pub name: String,
    /// The call's secret, which the server never gets. A new one is made without it.
    #[arg(long)]
    pub key: Option<String>,
    /// Share a made-up screen as soon as the call starts, for trying it without anyone's screen.
    #[arg(long)]
    pub made_up: bool,
    /// Prints every video's figures each second.
    #[arg(long)]
    pub figures: bool,
    /// A small window at this place on the screen, over the others and letting clicks through:
    /// for measuring beside other work. A covered window draws nothing.
    #[arg(long, value_name = "LEFT,TOP", value_parser = place)]
    pub aside: Option<(i32, i32)>,
    /// Takes a picture with each way of using the camera, into this folder, and quits.
    #[arg(long, value_name = "FOLDER")]
    pub camera_test: Option<std::path::PathBuf>,
    // Of `server/this-machine.yaml`; everyone has them.
    #[arg(long, default_value = "devkey")]
    pub api_key: String,
    #[arg(long, default_value = "only-for-a-server-on-this-machine")]
    pub api_secret: String,
}

fn place(s: &str) -> Result<(i32, i32), String> {
    let (left, top) = s.split_once(',').ok_or("give it as LEFT,TOP")?;
    let number = |s: &str| s.trim().parse().map_err(|e| format!("{s}: {e}"));
    Ok((number(left)?, number(top)?))
}

fn main() {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,libwebrtc=off"),
    )
    .init();
    let ours =
        std::iter::once("spjalla-spike").chain(rune::extra_args().iter().map(String::as_str));
    let args = Args::parse_from(ours);
    if let Some(folder) = &args.camera_test {
        if let Err(e) = camera_test::run(folder) {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }
    let aside = args.aside;
    let spec = AppSpec {
        min_size: Some((360.0, 240.0)),
        setup: Some(|state: &mut view::State, waker| state.start(waker)),
        poll: Some(|state, _, _| state.refresh()),
        scenes: &[("call", view::State::pretend)],
        ..AppSpec::without_init(
            "Spjalla",
            if aside.is_some() { (480.0, 390.0) } else { (1080.0, 720.0) },
            view::view,
        )
    };
    let app = spec.with_init(move || view::State::new(args)).titlebar(Titlebar::new(view::TOP));
    match aside {
        None => app.run(),
        Some(place) => app
            .window_options(
                WindowOptions::default().position(place).always_on_top(true).click_through(true),
            )
            .run(),
    }
}
