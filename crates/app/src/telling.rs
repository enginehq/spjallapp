//! Whether a notice says what a message says, and whether it is heard: what somebody chose in the
//! settings, on this device. On an iPhone the part of the app that writes notices reads it too.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use spjallapp_push::Telling;
use spjallapp_ui::Notices;

#[derive(Clone)]
pub struct Chosen {
    files: Arc<Vec<PathBuf>>,
    now: Arc<Mutex<Telling>>,
}

impl Chosen {
    /// It is kept in all of these, and read from the first.
    pub fn new(files: Vec<PathBuf>) -> Self {
        let now = files.first().map_or(Telling::default(), |file| Telling::of(file));
        let chosen = Self { files: files.into(), now: Arc::new(Mutex::new(now)) };
        // A copy may be missing, from before there was one.
        if now != Telling::default()
            && let Err(error) = chosen.write(now)
        {
            log::error!("what notices may say is not kept: {error}");
        }
        chosen
    }

    pub fn now(&self) -> Telling {
        *self.now.lock().unwrap()
    }

    pub fn shown(&self) -> Notices {
        let Telling { words, sound } = self.now();
        Notices { words, sound }
    }

    /// Whether it could be kept, and everywhere.
    pub fn keep(&self, Notices { words, sound }: Notices) -> bool {
        let telling = Telling { words, sound };
        let mut now = self.now.lock().unwrap();
        if let Err(error) = self.write(telling) {
            log::error!("what notices may say is not kept: {error}");
            // Some may have it already.
            let _ = self.write(*now);
            return false;
        }
        *now = telling;
        true
    }

    fn write(&self, telling: Telling) -> std::io::Result<()> {
        self.files.iter().try_for_each(|file| write(file, telling.write()))
    }
}

/// Whoever reads it meanwhile sees what was in it before or all that is new.
pub fn write(file: &Path, text: &str) -> std::io::Result<()> {
    let new = file.with_extension("new");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_so_the_next_time_and_everywhere() {
        let home = tempfile::tempdir().unwrap();
        let files = vec![home.path().join("one"), home.path().join("two")];
        let quiet = Notices { words: false, sound: true };
        assert_eq!(Chosen::new(files.clone()).shown(), Notices::default());
        assert!(Chosen::new(files.clone()).keep(quiet));
        assert_eq!(Chosen::new(files.clone()).shown(), quiet);
        let nowhere = Chosen::new(vec![files[0].clone(), home.path().join("none").join("two")]);
        assert!(!nowhere.keep(Notices::default()));
        assert_eq!((nowhere.shown(), Chosen::new(files.clone()).shown()), (quiet, quiet));
        std::fs::remove_file(&files[1]).unwrap();
        Chosen::new(files.clone());
        assert_eq!(Chosen::new(files[1..].to_vec()).shown(), quiet);
    }
}
