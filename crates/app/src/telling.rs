//! Whether a notice says what a message says, and whether it is heard: what somebody chose in the
//! settings, on this device. On an iPhone the part of the app that writes notices reads it too.

use std::path::PathBuf;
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
        let kept = files.first().and_then(|file| std::fs::read_to_string(file).ok());
        let now = kept.map_or(Telling::default(), |kept| Telling::read(&kept));
        let chosen = Self { files: files.into(), now: Arc::new(Mutex::new(now)) };
        // A copy may be missing, from before there was one.
        if now != Telling::default() {
            chosen.write(now);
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

    pub fn keep(&self, Notices { words, sound }: Notices) {
        let telling = Telling { words, sound };
        *self.now.lock().unwrap() = telling;
        self.write(telling);
    }

    fn write(&self, telling: Telling) {
        for file in self.files.iter() {
            if let Err(error) = std::fs::write(file, telling.write()) {
                log::error!("what notices may say is not kept: {error}");
            }
        }
    }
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
        Chosen::new(files.clone()).keep(quiet);
        assert_eq!(Chosen::new(files.clone()).shown(), quiet);
        std::fs::remove_file(&files[1]).unwrap();
        Chosen::new(files.clone());
        assert_eq!(Chosen::new(files[1..].to_vec()).shown(), quiet);
    }
}
