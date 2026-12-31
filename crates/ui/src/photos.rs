//! Photos and videos from a phone's own library, and from its camera. A computer has them as files.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime};

use rune::{FileHandle, PhotoFilter, PhotoPickerOptions, Share, Tx, Waker};
use spjallapp_model::{Ask, ChatId, Media, MediaId, photos_folder as folder};

use crate::welcome::{May, Need};
use crate::window::{Sheet, Window};

/// How long a copy stays that nobody has sent. One that is sent goes right after that. The system
/// clears that folder too.
const KEPT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// What a picture is for.
#[derive(Clone, Debug, PartialEq)]
pub enum For {
    /// The next message in this chat.
    Message(ChatId),
    Me,
    /// The picture of this chat.
    Chat(ChatId),
}

type Chosen = (For, io::Result<PathBuf>);

pub struct Photos {
    /// There is a library to choose from.
    pub here: bool,
    /// Opens the camera. Nothing where we cannot.
    pub camera: Option<Box<dyn Fn()>>,
    /// Opens it for a video, where it does not do both.
    pub films: Option<Box<dyn Fn()>>,
    taken_for: Option<ChatId>,
    /// What goes to where somebody wants it as soon as it has come, and what it is called.
    saving: Option<(MediaId, String)>,
    waker: Option<Waker>,
    chosen: (Sender<Chosen>, Receiver<Chosen>),
}

impl Default for Photos {
    fn default() -> Self {
        Self {
            here: false,
            camera: None,
            films: None,
            taken_for: None,
            saving: None,
            waker: None,
            chosen: channel(),
        }
    }
}

impl Photos {
    pub fn start(&mut self, waker: Waker) {
        self.waker = Some(waker);
        if self.here {
            std::thread::spawn(|| clear(&folder()));
        }
    }

    /// For another account: without what the last one chose.
    pub fn empty(self) -> Self {
        if self.here {
            std::thread::spawn(|| std::fs::remove_dir_all(folder()));
        }
        Self { taken_for: None, saving: None, chosen: channel(), ..self }
    }

    /// Copies them to where they stay: a phone takes its own away when nobody holds them any more.
    fn keep(&self, handles: Vec<FileHandle>, what: For) {
        let (tell, waker) = (self.chosen.0.clone(), self.waker.clone());
        std::thread::spawn(move || {
            for handle in handles {
                let kept = keep(&handle);
                if tell.send((what.clone(), kept)).is_err() {
                    return;
                }
                if let Some(waker) = &waker {
                    waker();
                }
            }
        });
    }
}

/// Where a photo or a video can be put that is to be sent. It does not stay there for long.
pub fn place_for_photo(name: &str) -> io::Result<PathBuf> {
    // Each in a folder of its own: two may have the same name.
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let place = folder().join(now.as_nanos().to_string());
    std::fs::create_dir_all(&place)?;
    // Only the last part of the name, so that it cannot choose the folder.
    Ok(place.join(Path::new(name).file_name().unwrap_or("photo".as_ref())))
}

fn keep(handle: &FileHandle) -> io::Result<PathBuf> {
    let path = place_for_photo(handle.name())?;
    io::copy(&mut handle.reader()?, &mut std::fs::File::create(&path)?)?;
    Ok(path)
}

fn clear(folder: &Path) {
    for one in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let made = one.metadata().and_then(|about| about.modified());
        let old = made.is_ok_and(|made| made.elapsed().is_ok_and(|age| age > KEPT));
        if old {
            let _ = std::fs::remove_dir_all(one.path());
        }
    }
}

impl Window {
    /// For a phone: photos come from its library, and from what `camera` opens, which answers with
    /// [`Window::took`].
    pub fn with_photos(mut self, camera: Option<Box<dyn Fn()>>) -> Self {
        (self.photos.here, self.photos.camera) = (true, camera);
        self
    }

    /// For a phone whose camera is opened either for a photo or for a video.
    pub fn with_films(mut self, camera: Box<dyn Fn()>) -> Self {
        self.photos.films = Some(camera);
        self
    }

    pub(crate) fn choose_photos(&mut self, tx: &mut Tx) {
        let Some(chat) = self.picked.clone() else { return };
        let all = PhotoPickerOptions::new().filter(PhotoFilter::ImagesAndVideos).unlimited();
        tx.pick_photos(all, move |s: &mut Window, answer, _| {
            s.picked_photos(answer, For::Message(chat))
        });
    }

    /// `title` is said by a dialog for files.
    pub(crate) fn choose_picture(&mut self, title: &str, what: For, tx: &mut Tx) {
        if self.photos.here {
            tx.pick_photos(PhotoPickerOptions::new(), move |s: &mut Window, answer, _| {
                s.picked_photos(answer, what);
            });
            return;
        }
        let kinds = ["png", "jpg", "jpeg"].map(String::from).to_vec();
        let options = rune::FileDialogOptions {
            filters: vec![(title.into(), kinds)],
            ..rune::FileDialogOptions::default()
        };
        tx.open_file(options, move |s: &mut Window, answer, _| match answer {
            Ok(Some(path)) => s.use_photo(what, path),
            Ok(None) => {}
            Err(_) => s.no_dialog(),
        });
    }

    fn picked_photos(&mut self, answer: rune::PhotoPickerResult, what: For) {
        match answer {
            Ok(None) => {}
            Ok(Some(handles)) => self.photos.keep(handles, what),
            Err(_) => self.note(crate::words::WORDS.no_photo),
        }
    }

    /// A phone has no folders to choose from. It asks what is to be done with the file: put it with
    /// the photos, with the files, or give it to another app.
    pub(crate) fn hand_over(&mut self, media: &MediaId, name: String, tx: &mut Tx) {
        match self.view.media.get(media) {
            Some(Media::Ready(_) | Media::Loading) => {}
            Some(Media::Failed(_)) => self.ask(Ask::FetchAgain(media.clone())),
            None => self.ask(Ask::Fetch(media.clone())),
        }
        // One that has just been asked for again has not failed again.
        let failed = matches!(self.view.media.get(media), Some(Media::Failed(_)));
        self.photos.saving = Some((media.clone(), name));
        if !failed {
            self.hand_over_when_there(tx);
        }
    }

    pub(crate) fn hand_over_when_there(&mut self, tx: &mut Tx) -> bool {
        let Some((media, name)) = &self.photos.saving else { return false };
        let kept = match self.view.media.get(media) {
            Some(Media::Ready(bytes)) => {
                place_for_photo(name).and_then(|path| std::fs::write(&path, bytes).map(|()| path))
            }
            Some(Media::Failed(_)) => Err(io::ErrorKind::NotFound.into()),
            _ => return false,
        };
        self.photos.saving = None;
        match kept {
            Ok(path) => {
                tx.share(Share::new().file(&path), "spjallapp", move |s: &mut Window, went, _| {
                    // It was only there for this, and anybody with the phone open could read it.
                    if let Some(place) = path.parent() {
                        let _ = std::fs::remove_dir_all(place);
                    }
                    if went.is_err() {
                        s.note(crate::words::WORDS.not_saved);
                    }
                })
            }
            Err(_) => self.note(crate::words::WORDS.not_saved),
        }
        true
    }

    pub(crate) fn open_camera(&mut self, films: bool) {
        // It would only show black. That page leads to the system's settings.
        if self.needs.contains(&(Need::Camera, May::No)) {
            return self.show(Sheet::Welcome);
        }
        self.photos.taken_for = self.picked.clone();
        let camera = if films { &self.photos.films } else { &self.photos.camera };
        if let Some(camera) = camera {
            camera();
        }
    }

    /// The camera has written a photo or a video here.
    pub fn took(&mut self, path: PathBuf) {
        if let Some(chat) = self.photos.taken_for.take() {
            self.use_photo(For::Message(chat), path);
        }
    }

    fn use_photo(&mut self, what: For, path: PathBuf) {
        match what {
            For::Message(chat) => {
                // The chat may be another one by now.
                self.attach_in(&chat, path);
            }
            For::Me => self.ask(Ask::MyPicture(path)),
            For::Chat(chat) => self.ask(Ask::In(chat, Box::new(Ask::Picture(path)))),
        }
    }

    /// What was copied since the last time.
    pub(crate) fn take_photos(&mut self) -> bool {
        let mut changed = false;
        while let Ok((what, path)) = self.photos.chosen.1.try_recv() {
            changed = true;
            match path {
                Ok(path) => self.use_photo(what, path),
                Err(_) => self.note(crate::words::WORDS.no_photo),
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_is_copied_and_its_name_leads_nowhere() {
        let handle = FileHandle::from_bytes("../../a.jpg", b"picture".to_vec());
        let path = keep(&handle).unwrap();
        assert!(path.starts_with(folder()));
        assert_eq!(path.file_name().unwrap(), "a.jpg");
        assert_eq!(std::fs::read(&path).unwrap(), b"picture");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
