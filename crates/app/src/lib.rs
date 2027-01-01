//! Spjallapp: the windows and the chats put together. A library, as Android starts an app that way.

mod allowed;
#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(windows, target_os = "linux", target_os = "android", feature = "own-reader"))]
mod apart;
mod calls;
#[cfg(all(windows, not(debug_assertions)))]
mod console;
mod core;
mod devices;
mod documents;
#[cfg(target_os = "ios")]
mod iphone;
mod links;
mod lock;
#[cfg(any(windows, target_os = "linux", target_os = "android", test))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod newer;
mod notices;
#[cfg(target_os = "ios")]
mod phone;
#[cfg(all(any(target_os = "ios", target_os = "macos"), not(feature = "own-reader")))]
mod reader;
mod ring;
#[cfg(any(target_os = "ios", test))]
mod ringing;
#[cfg(windows)]
mod room;
#[cfg(any(target_os = "ios", target_os = "android"))]
mod secrets;
mod tell;
mod telling;
mod theme;
#[cfg(any(windows, target_os = "linux"))]
mod tray;
#[cfg(target_os = "macos")]
mod updates;
mod videos;
#[cfg(target_os = "android")]
pub mod waiting;
mod words;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clap::Parser;
use rune::{AppHandle, WindowOptions};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use spjallapp_chat::Keychain as SystemStore;
use spjallapp_chat::{Chat, InFile, Secrets};
use spjallapp_meet::CallAsk;
use spjallapp_model::{Ask, ChatId, NewAccount, Stage};
use spjallapp_ui::{Window, call as ui};
use tokio::sync::Notify;

use allowed::Allowed;
use calls::{Calls, Tone};
use core::{Core, How};
use notices::Notices;
use ring::Ring;
#[cfg(any(target_os = "ios", target_os = "android"))]
use secrets::OnPhone as SystemStore;
use tell::Tell;

/// What the systems know the app by.
const ID: &str = "app.spjall";

#[derive(Parser, Debug)]
#[command(name = "spjallapp")]
struct Args {
    /// The server that the sign-in screen suggests.
    #[arg(long, default_value = option_env!("SPJALLAPP_SERVER").unwrap_or_default())]
    server: String,
    /// Keeps this account apart from the others on this computer.
    #[arg(long, default_value = "main", value_parser = account)]
    account: String,
    /// Where messages are kept, instead of where the system keeps such things.
    #[arg(long, value_name = "FOLDER")]
    home: Option<PathBuf>,
    /// For tests only: keeps the key to the messages in a file beside them, instead of in the
    /// system's keychain. Whoever can read the file can read the messages.
    #[arg(long)]
    key_in_file: bool,
    /// For trying it on one machine only: signs up with this name and a password that everybody
    /// knows, on a server of `spjallapp-servers`. Also does what --account and --key-in-file do.
    #[arg(long, value_name = "NAME", value_parser = account, conflicts_with = "account")]
    try_as: Option<String>,
    /// For tests only: a window at this place on the screen that takes neither clicks nor keys, to
    /// look at beside other work.
    #[arg(long, value_name = "LEFT,TOP", value_parser = place)]
    aside: Option<(i32, i32)>,
    /// For tests only: a tone and a page of code that scrolls, instead of the microphone, the
    /// camera and the screen, and no ringing.
    #[arg(long)]
    made_up: bool,
    /// The one before has put a new version in place, and this waits for it to be gone.
    #[arg(long, hide = true)]
    after_another: bool,
    /// For tests only: where call links are made, instead of on the account's server.
    #[arg(long, value_name = "ADDRESS")]
    links: Option<String>,
}

/// It becomes the name of a folder.
fn account(name: &str) -> Result<String, String> {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if name.is_empty() || !name.chars().all(fine) {
        return Err("letters, digits, - and _ only".into());
    }
    Ok(name.into())
}

fn place(place: &str) -> Result<(i32, i32), String> {
    let (left, top) = place.split_once(',').ok_or("give it as LEFT,TOP")?;
    let number = |s: &str| s.trim().parse().map_err(|e| format!("{s}: {e}"));
    Ok((number(left)?, number(top)?))
}

/// Android may have done it already, for the app while it was closed.
pub(crate) fn log_to_stderr() {
    let how = env_logger::Env::default().default_filter_or("warn,libwebrtc=off");
    let _ = env_logger::Builder::from_env(how).try_init();
}

pub fn main() {
    #[cfg(all(windows, not(debug_assertions)))]
    console::join();
    log_to_stderr();
    let ours = std::iter::once("spjallapp").chain(rune::extra_args().iter().map(String::as_str));
    if let Err(error) = run(Args::parse_from(ours)) {
        eprintln!("{error:#}");
        #[cfg(all(windows, not(debug_assertions)))]
        console::sorry(&error);
        std::process::exit(1);
    }
}

fn run(mut args: Args) -> Result<()> {
    if let Some(name) = &args.try_as {
        args.account.clone_from(name);
        args.key_in_file = true;
    }
    let home = match args.home {
        Some(home) => home,
        None => data().context("this system has no place for an app's data")?.join("Spjallapp"),
    }
    .join(&args.account);
    #[cfg(any(windows, target_os = "linux"))]
    if args.after_another {
        newer::wait_for_the_other();
    }
    // Starting it again brings the window of the first one back.
    let id = match args.account.as_str() {
        "main" => ID.to_string(),
        other => format!("{ID}.{other}"),
    };
    if !rune::single_instance(&id) {
        return Ok(());
    }
    let _alone = alone(&home)?;
    let welcome = home.join("welcome");
    let theme = theme::Chosen::new(home.join("theme"));
    let wanted = documents::Wanted::new(home.join("documents"));
    let first = theme.first;
    let lock = lock::Kept(home.join("lock"));
    #[cfg(target_os = "android")]
    let waits = android::Waits::new(home.join("not-closed"));
    #[allow(unused_mut)]
    let mut telling = vec![home.join("notices")];
    #[cfg(target_os = "ios")]
    telling.extend(iphone::shared().map(|shared| shared.join(spjallapp_push::TELLING)));
    let telling = telling::Chosen::new(telling);

    #[cfg(target_os = "ios")]
    let name = args.account.clone();
    let secrets: Arc<dyn Secrets> = if args.key_in_file {
        Arc::new(InFile(home.join("session")))
    } else {
        Arc::new(SystemStore {
            name: args.account,
            #[cfg(any(target_os = "ios", target_os = "android"))]
            home: home.clone(),
        })
    };

    let core = Core::start(How {
        home,
        secrets,
        #[cfg(target_os = "ios")]
        spare: iphone::spare(&name),
        #[cfg(not(target_os = "ios"))]
        spare: None,
        links: args.links,
        made_up: args.made_up,
    })?;
    let Core { runtime, changed, chat, meet, by_link, devices } = &core;
    #[cfg(target_os = "android")]
    android::hurries(chat, changed);

    if let Some(name) = args.try_as {
        runtime.spawn(sign_up(chat.clone(), args.server.clone(), name));
    }

    let read = Arc::new(Mutex::new(None));
    // Videos may have windows of their own.
    let others = Arc::new(Mutex::new(Vec::<rune::WindowHandle>::new()));
    // It is there before what answers it, which needs the window.
    let allowed = Arc::new(OnceLock::<Allowed>::new());
    let shown = Arc::new(OnceLock::<AppHandle<Window>>::new());
    let window = Window::new({
        let (chat, meet) = (chat.clone(), meet.clone());
        let by_link = by_link.clone();
        move |ask| match ask {
            Ask::Dismiss => {
                by_link.dismiss();
                meet.ask(CallAsk::Dismiss);
                chat.ask(ask);
            }
            ask => chat.ask(ask),
        }
    })
    .on_call({
        let (by_link, devices) = (by_link.clone(), devices.clone());
        move |ask| match ask {
            ui::CallAsk::FindDevices => devices.find(),
            ui::CallAsk::Use(kind, device) => devices.choose(kind, device),
            ask => by_link.ask(ask),
        }
    })
    .on_allow({
        let allowed = allowed.clone();
        move |ask| {
            if let Some(allowed) = allowed.get() {
                allowed.asked(ask);
            }
        }
    })
    .on_windows({
        let others = others.clone();
        move |windows| *others.lock().unwrap() = windows
    })
    .reads_link(links::server)
    .on_theme(first, {
        let handle = shown.clone();
        #[cfg(target_os = "macos")]
        let hidden = std::cell::Cell::new(first.sidebar.hidden);
        move |chosen| {
            theme.keep(chosen);
            look(handle.get(), chosen.scheme);
            // It says what it would do.
            #[cfg(target_os = "macos")]
            if hidden.replace(chosen.sidebar.hidden) != chosen.sidebar.hidden
                && let Some(handle) = handle.get()
                && let Err(error) = handle.set_menu(menu(handle, chosen))
            {
                log::warn!("the menus are as they were: {error}");
            }
        }
    })
    .on_look({
        let (read, changed) = (read.clone(), changed.clone());
        move |chat| {
            *read.lock().unwrap() = chat;
            changed.notify_one();
        }
    })
    .on_notices(telling.shown(), {
        let telling = telling.clone();
        move |chosen| telling.keep(chosen)
    })
    .version(&version())
    .at_server(&args.server);
    let window = {
        let after = lock.now();
        // One that locks goes on to, also when there is nothing to open it with any more.
        if after.is_some() || lock::is_there() {
            let handle = shown.clone();
            let keep = move |after| lock.keep(after);
            #[cfg(target_os = "linux")]
            let window = window.on_lock_by_password(after, keep, move |password| {
                let Some(handle) = handle.get().cloned() else { return };
                lock::ask(password, move |yes| {
                    handle.update(move |window, _| window.knows_me(yes));
                });
            });
            #[cfg(not(target_os = "linux"))]
            let window = window.on_lock(after, keep, move || {
                let Some(handle) = handle.get().cloned() else { return };
                #[cfg(target_os = "android")]
                lock::ask(&handle);
                #[cfg(not(target_os = "android"))]
                lock::ask(move |yes| handle.update(move |window, _| window.knows_me(yes)));
            });
            window
        } else {
            window
        }
    };
    #[cfg(any(windows, target_os = "linux", target_os = "android", feature = "own-reader"))]
    let window = {
        let handle = shown.clone();
        let apart = apart::Apart::new(move |came| {
            let Some(handle) = handle.get() else { return };
            handle.update(move |window, _| {
                if came.is_wanted() {
                    window.document_came(came.document);
                }
            });
        });
        window.with_reader(apart, wanted.now(), move |on| wanted.keep(on))
    };
    #[cfg(all(any(target_os = "ios", target_os = "macos"), not(feature = "own-reader")))]
    let window = {
        let handle = shown.clone();
        let system = reader::System::new(move |said| {
            let Some(handle) = handle.get() else { return };
            handle.update(move |window, tx| match said {
                reader::Said::Follow(to) => window.follow_from_document(&to, tx),
                reader::Said::Failed => window.cannot_read(),
                #[cfg(target_os = "macos")]
                reader::Said::Leave => window.leave_document(),
            });
        });
        window.with_reader(system, wanted.now(), move |on| wanted.keep(on))
    };
    #[cfg(target_os = "ios")]
    let window = {
        let handle = shown.clone();
        let took = move |path| {
            if let Some(handle) = handle.get() {
                handle.update(move |window, _| window.took(path));
            }
        };
        window.with_photos(iphone::camera(took)).on_sound(spjallapp_meet::call::iphone::plays)
    };
    #[cfg(target_os = "android")]
    let window = {
        let (waits, changed) = (waits.clone(), changed.clone());
        window.on_closed(waits.now(), move |on| {
            let kept = waits.keep(on);
            changed.notify_one();
            kept
        })
    };
    #[cfg(target_os = "android")]
    let window = {
        let handle = shown.clone();
        let took = move |path| {
            if let Some(handle) = handle.get() {
                handle.update(move |window, _| window.took(path));
            }
        };
        let film = android::camera(true, took.clone());
        window.with_photos(Some(android::camera(false, took))).with_films(film)
    };
    #[cfg(target_os = "macos")]
    let window = if updates::here() { window.on_update(updates::check) } else { window };
    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
    let window = newer(window, runtime.handle(), &shown);
    // Not in a picture of the screen, nor in the one that the switcher between apps shows.
    #[cfg(target_os = "android")]
    let (window, screen) = {
        let screen = Arc::new(OnceLock::<rune::WindowHandle>::new());
        let there = screen.clone();
        let window = window.on_secret(move |shown| {
            if let Some(screen) = there.get() {
                screen.set_exclude_from_capture(shown || android::hides_all());
            }
        });
        (window, screen)
    };
    // Headphones came or went.
    #[cfg(any(target_os = "ios", target_os = "android"))]
    spjallapp_meet::call::phone::when_moved({
        let devices = devices.clone();
        move || devices.find()
    });
    let focused = Arc::new(AtomicBool::new(false));
    // For what takes nothing along.
    static TELLS: OnceLock<(Arc<AtomicBool>, Arc<Notify>)> = OnceLock::new();
    let _ = TELLS.set((focused.clone(), changed.clone()));
    let app = spjallapp_ui::app(window)
        .app_id(&id)
        // It goes on without its window, but nobody is to be heard and seen without knowing.
        .on_close(|window, _| {
            // A window that is gone says nothing any more, and the app may lock meanwhile.
            if let Some((focused, changed)) = TELLS.get() {
                focused.store(false, Ordering::Relaxed);
                changed.notify_one();
            }
            window.became_active(false);
            window.ask_call(ui::CallAsk::Leave);
        })
        .on_window_focus({
            let (focused, changed) = (focused.clone(), changed.clone());
            #[cfg(target_os = "android")]
            let (screen, shown) = (screen.clone(), shown.clone());
            move |event| {
                focused.store(event.focused(), Ordering::Relaxed);
                changed.notify_one();
                // They come back from turning the lock on, too.
                #[cfg(target_os = "android")]
                if event.focused()
                    && let Some(handle) = shown.get()
                {
                    let screen = screen.clone();
                    handle.update(move |window, _| {
                        android::hide(window.hides());
                        if let Some(screen) = screen.get() {
                            let hides = window.shows_secret() || android::hides_all();
                            screen.set_exclude_from_capture(hides);
                        }
                    });
                }
            }
        });
    #[cfg(target_os = "android")]
    let app = app.on_window(move |window| {
        let _ = screen.set(window.clone());
    });
    // An iPhone's Rune says it only this way, which takes nothing along.
    #[cfg(target_os = "ios")]
    let app = {
        app.on_focus(|window, on, _| {
            // At once: the view would hear of it with the next picture, and an app that was left
            // draws none. What comes meanwhile would count as seen.
            window.became_active(on);
            iphone::cover(!on && (window.shows_secret() || window.hides()));
            // There may not have been a window before.
            iphone::look(window.theme().scheme);
            if let Some((focused, changed)) = TELLS.get() {
                focused.store(on, Ordering::Relaxed);
                changed.notify_one();
            }
        })
    };
    // What `build.rs` put into the app.
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    // Where the desktop does not find it by the app's name.
    #[cfg(target_os = "linux")]
    if let Err(error) = rune::set_app_icon(include_bytes!("../icon/icon.png")) {
        log::warn!("no icon on the window: {error}");
    }
    // It goes on without its window, or nobody could call. The Dock brings it back.
    #[cfg(target_os = "macos")]
    let app = {
        let app = app.standard_menus().keep_running().on_ready(|_| updates::start());
        let items = menu(&app.handle(), first);
        items.into_iter().fold(app, rune::App::menu_item)
    };
    #[cfg(any(windows, target_os = "linux"))]
    let tray = tray::show(app.handle());
    #[cfg(any(windows, target_os = "linux"))]
    let app = if tray.is_some() { app.keep_running() } else { app };
    let app = match args.aside {
        Some(place) => app
            .accessory()
            .window_options(WindowOptions::default().position(place).click_through(true)),
        #[cfg(windows)]
        None => match room::place(spjallapp_ui::spec().size) {
            Some((position, size)) => {
                let mut options = WindowOptions::default().position(position);
                options.physical_size = Some(size);
                app.window_options(options)
            }
            None => app,
        },
        #[cfg(not(windows))]
        None => app,
    };

    let handle = app.handle();
    let _ = shown.set(handle.clone());
    look(Some(&handle), first.scheme);
    // Tests use nothing of the system's, so there is nothing to ask about.
    if !args.made_up {
        let handle = handle.clone();
        let _ = allowed.set(Allowed::new(allowed::Real, welcome, move |needs, greet| {
            handle.update(move |window, _| window.set_needs(needs, greet));
        }));
    }
    let tell = tell::start(&id, {
        let handle = handle.clone();
        move |id| {
            // Through the window, which knows what it shows.
            handle.update(move |window, tx| window.pick(&id, tx));
            handle.open();
        }
    });
    // Before the app runs: Apple may have started it for a call.
    #[cfg(target_os = "ios")]
    let (app, phone) = {
        let phone = phone::start(&name, chat.clone(), by_link.clone(), {
            let changed = changed.clone();
            Arc::new(move || changed.notify_one())
        });
        let app = app
            .on_remote_notification_token(move |_, address, _| match address {
                Ok(address) => phone.notices_at(&address),
                Err(error) => log::warn!("Apple does not know this phone: {error}"),
            })
            .on_ready(|_| rune::ios::register_remote_notifications());
        (app, phone)
    };
    let calls = core.calls({
        let handle = handle.clone();
        Arc::new(move || {
            handle.wake();
            // Phones have only the one.
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            others.lock().unwrap().iter().for_each(rune::WindowHandle::wake_app);
        })
    });
    runtime.spawn(pass_on(PassOn {
        chat: chat.clone(),
        calls,
        #[cfg(target_os = "android")]
        by_link: by_link.clone(),
        window: Some(handle),
        changed: changed.clone(),
        focused,
        read,
        tell,
        telling,
        heard: !args.made_up,
        #[cfg(target_os = "ios")]
        phone,
    }));
    let bye = move |longest| {
        let _alone = &_alone;
        core.bye(longest);
    };
    let _ = BYE.set(Box::new(bye));
    // Rune ends the process when somebody quits, so nothing that comes after `run` is done.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    rune::fast_exit(leave);
    app.run();
    Ok(())
}

/// The windows are gone, and the process is about to be.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn leave() {
    if let Some(bye) = BYE.get() {
        let begun = std::time::Instant::now();
        bye(Duration::from_secs(12));
        log::info!("said goodbye in {:?}", begun.elapsed());
    }
    #[cfg(any(windows, target_os = "linux"))]
    if AGAIN.load(Ordering::Relaxed)
        && let Err(error) = newer::begin_again()
    {
        log::error!("the new version does not start: {error:#}");
    }
}

/// A new version is in place, and is to begin when this one has ended.
#[cfg(any(windows, target_os = "linux"))]
static AGAIN: AtomicBool = AtomicBool::new(false);

/// Has this copy of the app bring its own new versions, if it can.
#[cfg(any(windows, target_os = "linux", target_os = "android"))]
fn newer(
    window: Window,
    runtime: &tokio::runtime::Handle,
    shown: &Arc<OnceLock<AppHandle<Window>>>,
) -> Window {
    let handle = shown.clone();
    let looks = newer::Looks::new(
        runtime.clone(),
        Arc::new(move |newer| {
            if let Some(handle) = handle.get() {
                handle.update(move |window, _| window.newer_is(newer));
            }
        }),
    );
    let Some(looks) = looks else { return window };
    let handle = shown.clone();
    window
        .on_update({
            let looks = looks.clone();
            move || looks.look()
        })
        .on_newer(move || {
            let handle = handle.clone();
            looks.put_in_place(move || {
                let Some(handle) = handle.get().cloned() else { return };
                let app = handle.clone();
                handle.update(move |window, _| {
                    let _may = window.newer_is_there();
                    // Android ends the app itself, once they have said yes.
                    #[cfg(any(windows, target_os = "linux"))]
                    if _may {
                        AGAIN.store(true, Ordering::Relaxed);
                        app.quit();
                    }
                    #[cfg(target_os = "android")]
                    let _ = app;
                });
            });
        })
}

/// Has what the system draws of the app be light, dark or as the system is.
fn look(app: Option<&AppHandle<Window>>, scheme: rune::ColorScheme) {
    #[cfg(target_os = "ios")]
    let _ = (app, iphone::look(scheme));
    #[cfg(not(target_os = "ios"))]
    if let Some(app) = app {
        app.set_color_scheme(scheme);
    }
}

/// What people look for in the menus of a Mac app. The first of them are in the one that has the
/// app's name.
#[cfg(target_os = "macos")]
fn menu(
    handle: &rune::AppHandle<Window>,
    theme: spjallapp_ui::Theme,
) -> Vec<rune::MenuItem<Window>> {
    use rune::MenuItem;
    let keys = |keys: &str| keys.parse().expect("a shortcut");
    // The app goes on without its window.
    let opens = |name: &str, does: fn(&mut Window)| {
        let handle = handle.clone();
        MenuItem::with_action(name, move |window: &mut Window, _| {
            does(window);
            handle.open();
        })
    };
    let mut all = Vec::new();
    if updates::here() {
        let look = MenuItem::new(words::updates(), |window: &mut Window, _| window.update());
        all.extend([look.id("updates"), MenuItem::separator()]);
    }
    let settings = opens(words::settings(), Window::open_settings);
    let new_chat = opens(words::new_chat(), Window::new_chat);
    let calls = opens(words::calls(), Window::show_calls);
    let sidebar = opens(words::sidebar(theme.sidebar.hidden), Window::toggle_sidebar);
    let handle = handle.clone();
    let open = MenuItem::with_action(words::open(), move |window: &mut Window, tx| {
        // The same keys are for this where a picture is shown.
        window.fit_picture(tx);
        handle.open();
    });
    all.extend([
        settings.id("settings").key_equivalent(keys("cmd+,")),
        new_chat.id("new-chat").menu("File").key_equivalent(keys("cmd+n")),
        calls.id("calls").menu("File"),
        sidebar.id("sidebar").menu("View").key_equivalent(keys("ctrl+cmd+s")),
        MenuItem::separator().menu("Window"),
        open.id("open").menu("Window").key_equivalent(keys("cmd+0")),
    ]);
    all
}

/// A window that only says why there is no other.
#[cfg(target_os = "android")]
pub fn sorry(error: &anyhow::Error) {
    use rune::tok::{self, type_};
    let said = format!("{error:#}");
    eprintln!("{said}");
    type Said = (&'static str, String);
    fn view((sorry, said): &Said, cx: &mut rune::Cx<Said>) -> rune::El {
        let [top, right, bottom, left] = cx.safe_area();
        let theme = tok::theme(true);
        let line = |text: &str| rune::text(text).wrap().w_full();
        rune::col()
            .w_full()
            .h_full()
            .pt(top + 24.0)
            .pr(right + 24.0)
            .pb(bottom + 24.0)
            .pl(left + 24.0)
            .gap(12.0)
            .fill(theme.bg)
            .child(line(sorry).font(type_::TITLE).color(theme.text))
            .child(line(said).font(type_::BODY).color(theme.text_secondary))
    }
    rune::AppSpec::without_init("Spjallapp", (360.0, 420.0), view)
        .with_state((words::no_start(), said))
        .run();
}

static BYE: OnceLock<Box<dyn Fn(Duration) + Send + Sync>> = OnceLock::new();

/// Leaves the call and closes the chats, before the process ends. Blocks for a few seconds at the
/// most: Android gives an app that is closed no longer.
#[cfg(target_os = "android")]
pub fn bye() {
    if let Some(bye) = BYE.get() {
        bye(Duration::from_secs(4));
    }
}

/// Everybody knows this password: only for servers that nobody else can reach.
async fn sign_up(chat: Arc<Chat>, server: String, name: String) {
    while chat.view().stage == Stage::Starting {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if matches!(chat.view().stage, Stage::SignedOut { .. }) {
        chat.ask(Ask::SignUp(NewAccount {
            server,
            name,
            password: "only-for-tests".into(),
            invite: "only-for-tests".into(),
        }));
    }
}

/// What this copy is called, and which build of it this is where the system knows.
fn version() -> String {
    let version = env!("CARGO_PKG_VERSION");
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    if let Some(build) = objc2_foundation::NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&objc2_foundation::NSString::from_str("CFBundleVersion"))
        .and_then(|build| build.downcast::<objc2_foundation::NSString>().ok())
    {
        return format!("{version} ({build})");
    }
    #[cfg(any(windows, target_os = "linux", target_os = "android"))]
    if let Some(build) = newer::build() {
        return format!("{version} ({build})");
    }
    version.into()
}

/// Where the system keeps what apps write.
fn data() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    return rune::android::files_dir();
    #[cfg(not(target_os = "android"))]
    dirs::data_dir()
}

/// Two of us in the same messages would damage them.
fn alone(home: &Path) -> Result<std::fs::File> {
    std::fs::create_dir_all(home).with_context(|| home.display().to_string())?;
    // Before there is anything in it. Without its key, which stays on this phone, nobody could read
    // it anyway.
    #[cfg(target_os = "ios")]
    if let Err(error) = iphone::not_in_backups(home) {
        log::error!("the messages go into backups: {error:#}");
    }
    let file = std::fs::File::create(home.join("in-use"))?;
    // Whoever opens it again right after quitting has the first one still saying goodbye.
    let longest = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < longest => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(std::fs::TryLockError::WouldBlock) => bail!(
                "Spjallapp is running already. For a second person, start it with --account NAME."
            ),
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

struct PassOn {
    chat: Arc<Chat>,
    calls: Calls,
    /// For a call that was answered outside of the app.
    #[cfg(target_os = "android")]
    by_link: Arc<links::ByLink>,
    /// None while an Android app is closed.
    window: Option<AppHandle<Window>>,
    changed: Arc<Notify>,
    focused: Arc<AtomicBool>,
    /// The chat whose lines somebody has before them.
    read: Arc<Mutex<Option<ChatId>>>,
    tell: Tell,
    telling: telling::Chosen,
    /// Whether calls ring aloud.
    heard: bool,
    #[cfg(target_os = "ios")]
    phone: &'static phone::Phone,
}

/// Shows the window what is new, and the system what is worth a notice.
async fn pass_on(mut on: PassOn) {
    let mut notices = Notices::default();
    let mut tone = Tone::Quiet;
    let mut ring = Ring::default();
    #[cfg(target_os = "android")]
    let mut android = android::Outside::default();
    // Only the newest: an iPhone's app can be in a call for hours before anybody opens it, and the
    // window looks at nothing until then.
    let newest = Arc::new(Mutex::new(None));
    #[cfg(target_os = "ios")]
    let mut looked = false;
    #[cfg(target_os = "ios")]
    let mut out = false;
    loop {
        #[cfg(target_os = "ios")]
        if on.phone.waits() {
            let _ = tokio::time::timeout(Duration::from_secs(1), on.changed.notified()).await;
        } else {
            on.changed.notified().await;
        }
        #[cfg(not(target_os = "ios"))]
        on.changed.notified().await;
        let mut view = on.chat.view();
        #[allow(unused_mut)]
        let mut look = on.calls.look(&mut view);
        #[cfg(target_os = "ios")]
        on.phone.look(&mut look);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        let focused = on.focused.load(Ordering::Relaxed);
        let read = on.read.lock().unwrap().clone();
        let read = read.as_ref();
        let telling = on.telling.now();
        notices.hides = !telling.words;
        #[allow(unused_mut)]
        let mut told = notices.look(&view, &look.invited, focused, read, now);
        // Then Apple tells of it, whether the app runs or not.
        #[cfg(target_os = "ios")]
        {
            if !focused && on.chat.is_woken() {
                told.new.clear();
                told.waiting = None;
            }
            if focused && !std::mem::replace(&mut looked, focused) || !told.read.is_empty() {
                let chats = view.chats.iter();
                phone::read(chats.filter(|chat| chat.unread == 0).map(|chat| &chat.id));
                told.waiting = told.waiting.or(Some(notices.waiting()));
            }
            looked = focused;
            let is_out = matches!(view.stage, Stage::SignedOut { .. });
            if is_out && !std::mem::replace(&mut out, is_out) {
                phone::forget();
            }
            out = is_out;
        }
        #[cfg(target_os = "android")]
        android.look(&on, &view, &look, focused, &mut told);
        if let Some(window) = &on.window
            && newest.lock().unwrap().replace((view, look.window)).is_none()
        {
            let newest = newest.clone();
            window.update(move |window, tx| {
                let Some((view, calls)) = newest.lock().unwrap().take() else { return };
                // An iPhone's screen would go dark while somebody looks at the others in a call.
                if cfg!(target_os = "ios") {
                    tx.set_keep_awake(calls.current.is_some());
                }
                window.set_view(view);
                window.set_calls(calls);
            });
        }
        // Then the phone itself rings.
        #[cfg(target_os = "android")]
        if android.is_quiet() && look.tone == Tone::Ringing {
            look.tone = Tone::Quiet;
        }
        if tone != look.tone {
            tone = look.tone;
            if on.heard {
                ring.play(tone);
            }
        }
        if !told.is_empty() {
            on.tell.tell(told, telling.sound, on.window.as_ref());
        }
    }
}
