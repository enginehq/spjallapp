//! What the system lets us use: the microphone, the camera and notices. The person is asked on the
//! welcome screen, which comes by itself the first time. It comes again when somebody has allowed in
//! the system's settings what they refused before: macOS starts the app anew for that.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use spjallapp_ui::welcome::{AllowAsk, May, Need};

type Needs = Vec<(Need, May)>;

/// The system. Another one in tests.
pub trait System: Send + 'static {
    /// Asks nobody anything.
    fn now(&self) -> Needs;
    /// Has the system ask. Blocks until the person has answered.
    fn ask(&self, need: Need) -> bool;
    fn settings(&self, need: Need);
}

pub struct Allowed {
    work: mpsc::Sender<AllowAsk>,
}

impl Allowed {
    /// `show` is called with how it is, and whether that is to be shown by itself.
    pub fn new(
        system: impl System,
        file: PathBuf,
        show: impl Fn(Needs, bool) + Send + 'static,
    ) -> Self {
        let (work, works) = mpsc::channel();
        let before = std::fs::read_to_string(&file).ok();
        let mut seen = before.is_some();
        // The systems take their time, and the person more than that.
        std::thread::spawn(move || {
            // Android does not say whether it would ask again. It just does not.
            let mut refused = HashSet::new();
            let look = |refused: &HashSet<Need>| -> Needs {
                let now = system.now().into_iter();
                now.map(|(need, may)| match may {
                    May::Unasked if refused.contains(&need) => (need, May::No),
                    may => (need, may),
                })
                .collect()
            };
            let mut now = look(&refused);
            let greet = before.is_none_or(|before| {
                let was_refused = |need: &Need| before.lines().any(|line| line == word(*need));
                now.iter().any(|(need, may)| *may == May::Yes && was_refused(need))
            });
            show(now.clone(), greet);
            if seen && !greet {
                keep(&file, &now);
            }
            for ask in works {
                match ask {
                    AllowAsk::Look => {}
                    AllowAsk::Allow(need) => {
                        if system.ask(need) {
                            refused.remove(&need);
                        } else {
                            refused.insert(need);
                        }
                    }
                    AllowAsk::Settings(need) => {
                        system.settings(need);
                        continue;
                    }
                    AllowAsk::Seen => seen = true,
                }
                let newer = look(&refused);
                if newer != now {
                    now = newer;
                    show(now.clone(), false);
                }
                // Until they have put it away it comes again, also after the app was started anew.
                if seen {
                    keep(&file, &now);
                }
            }
        });
        Self { work }
    }

    pub fn asked(&self, ask: AllowAsk) {
        let _ = self.work.send(ask);
    }
}

fn word(need: Need) -> &'static str {
    match need {
        Need::Microphone => "microphone",
        Need::Camera => "camera",
        Need::Notices => "notices",
        Need::Screen => "screen",
        Need::Closed => "closed",
    }
}

/// What is refused, a line for each.
fn keep(file: &Path, now: &Needs) {
    let refused = now.iter().filter(|(_, may)| *may == May::No);
    let lines: String = refused.map(|(need, _)| format!("{}\n", word(*need))).collect();
    if std::fs::read_to_string(file).is_ok_and(|before| before == lines) {
        return;
    }
    if let Err(error) = std::fs::write(file, lines) {
        log::warn!("that the welcome screen was seen is not kept: {error}");
    }
}

/// Where nobody has to be asked, there is nothing to show.
#[cfg(any(windows, target_os = "linux"))]
pub use nothing::Real;
#[cfg(not(any(windows, target_os = "linux")))]
pub use real::Real;

#[cfg(any(windows, target_os = "linux"))]
mod nothing {
    use super::*;

    pub struct Real;

    impl System for Real {
        fn now(&self) -> Needs {
            Vec::new()
        }

        fn ask(&self, _: Need) -> bool {
            true
        }

        fn settings(&self, _: Need) {}
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod real {
    use std::time::Duration;

    use rune_notify::{Permission, PermissionOptions};
    use spjallapp_meet::call::{self, Use};

    use super::*;

    pub struct Real;

    fn what(need: Need) -> Option<Use> {
        match need {
            Need::Microphone => Some(Use::Microphone),
            Need::Camera => Some(Use::Camera),
            Need::Notices | Need::Screen | Need::Closed => None,
        }
    }

    fn device(what: Use) -> May {
        match call::May::now(what) {
            call::May::Yes => May::Yes,
            call::May::Unasked => May::Unasked,
            call::May::No => May::No,
        }
    }

    /// Nothing where there are no notices, as in an app that was not put together.
    fn notices() -> Option<May> {
        let (tell, told) = mpsc::channel();
        rune_notify::permission(move |now| tell.send(now).unwrap_or_default());
        match told.recv_timeout(Duration::from_secs(3)).ok()? {
            now if now.is_allowed() => Some(May::Yes),
            Permission::NotDetermined => Some(May::Unasked),
            Permission::Denied => Some(May::No),
            _ => None,
        }
    }

    impl System for Real {
        fn now(&self) -> Needs {
            let mut now = vec![
                (Need::Microphone, device(Use::Microphone)),
                (Need::Camera, device(Use::Camera)),
            ];
            now.extend(notices().map(|may| (Need::Notices, may)));
            // macOS has them choose what to share each time, and that is all it takes.
            #[cfg(target_os = "macos")]
            now.push((Need::Screen, May::Yes));
            #[cfg(target_os = "android")]
            now.push((
                Need::Closed,
                if crate::android::may_wait() { May::Yes } else { May::Unasked },
            ));
            now
        }

        fn ask(&self, need: Need) -> bool {
            #[cfg(target_os = "android")]
            if need == Need::Closed {
                return crate::android::ask_to_wait();
            }
            if let Some(what) = what(need) {
                return call::May::ask(what);
            }
            let (tell, told) = mpsc::channel();
            let sound = PermissionOptions::new().sound(true);
            rune_notify::request_permission_with_options(sound, move |now| {
                tell.send(now).unwrap_or_default();
            });
            told.recv_timeout(Duration::from_secs(60)).is_ok_and(|now| now.is_allowed())
        }

        fn settings(&self, need: Need) {
            let opened = match what(need) {
                // Android has it on the app's own page.
                None if need == Need::Closed => {
                    call::May::settings(Use::Camera).map_err(|error| format!("{error:#}"))
                }
                None => rune_notify::open_settings().map_err(|error| format!("{error:?}")),
                Some(what) => call::May::settings(what).map_err(|error| format!("{error:#}")),
            };
            if let Err(error) = opened {
                log::warn!("the system's settings do not open: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Clone, Default)]
    struct MadeUp(Arc<Mutex<Needs>>);

    impl MadeUp {
        fn is(&self, need: Need, may: May) {
            let mut all = self.0.lock().unwrap();
            all.retain(|(one, _)| *one != need);
            all.push((need, may));
        }
    }

    impl System for MadeUp {
        fn now(&self) -> Needs {
            self.0.lock().unwrap().clone()
        }

        /// They allow the camera and nothing else, and it is not said that they refused.
        fn ask(&self, need: Need) -> bool {
            if need == Need::Camera {
                self.is(need, May::Yes);
            }
            need == Need::Camera
        }

        fn settings(&self, _: Need) {}
    }

    #[test]
    fn it_comes_until_it_is_put_away_and_when_something_was_allowed_in_the_settings() {
        let folder = tempfile::tempdir().unwrap();
        let system = MadeUp::default();
        system.is(Need::Microphone, May::Unasked);
        system.is(Need::Camera, May::Unasked);
        let start = || {
            let (tell, told) = mpsc::channel();
            let allowed = Allowed::new(system.clone(), folder.path().join("welcome"), {
                move |needs, greet| drop(tell.send((needs, greet)))
            });
            (allowed, told)
        };
        let (allowed, told) = start();
        assert!(told.recv().unwrap().1);
        allowed.asked(AllowAsk::Allow(Need::Camera));
        assert_eq!(
            told.recv().unwrap(),
            (vec![(Need::Microphone, May::Unasked), (Need::Camera, May::Yes)], false)
        );
        allowed.asked(AllowAsk::Allow(Need::Microphone));
        assert_eq!(told.recv().unwrap().0[0], (Need::Microphone, May::No));
        // The app ended with it still open.
        drop(allowed);
        assert!(told.recv().is_err());
        let (allowed, told) = start();
        assert!(told.recv().unwrap().1);
        allowed.asked(AllowAsk::Allow(Need::Microphone));
        allowed.asked(AllowAsk::Seen);
        drop(allowed);
        while told.recv().is_ok() {}
        // Put away, and nothing has changed.
        system.is(Need::Microphone, May::No);
        let (allowed, told) = start();
        assert!(!told.recv().unwrap().1);
        drop(allowed);
        while told.recv().is_ok() {}
        // Somebody went to the settings.
        system.is(Need::Microphone, May::Yes);
        let (allowed, told) = start();
        assert!(told.recv().unwrap().1);
        allowed.asked(AllowAsk::Seen);
        drop(allowed);
        while told.recv().is_ok() {}
        assert!(!start().1.recv().unwrap().1);
    }
}
