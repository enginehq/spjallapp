//! Documents that are read in the app: in a view of the system's, which the app gives us, with our
//! own bar over it. Somebody may turn this off, and then a press saves the file as before.

use std::sync::Arc;

use rune::{El, NativeView, Tx, col, el, row};
use rune_kit::{ControlSize, Spinner, headless};
use spjallapp_model::{Ask, File, Media, MediaId};

use crate::icons;
use crate::style::Look;
use crate::window::{Sheet, Window};

/// Larger ones are only saved: all of it has to be in the memory.
const MOST: u64 = 64 << 20;

/// What shows a document. A file comes from somebody else, so it must neither run what is in it nor
/// fetch anything.
pub trait Reader {
    /// Whether it can show a file with this name.
    fn reads(&self, name: &str) -> bool;
    /// Puts it into `place`. False when it is not what its name says.
    fn open(&mut self, name: &str, bytes: &Arc<[u8]>, place: &NativeView) -> bool;
    /// Nobody reads it any more. Nothing of it may stay.
    fn close(&mut self);
}

#[derive(Default)]
enum Now {
    #[default]
    Nothing,
    Shows(NativeView),
    Cannot,
}

#[derive(Default)]
pub struct Documents {
    reader: Option<Box<dyn Reader>>,
    /// Whether somebody wants it, and what is to be done when that changes.
    on: bool,
    keep: Option<Box<dyn Fn(bool)>>,
    now: Now,
}

impl Documents {
    pub fn is_there(&self) -> bool {
        self.reader.is_some()
    }

    pub fn is_on(&self) -> bool {
        self.on
    }
}

impl Window {
    pub fn with_reader(
        mut self,
        reader: impl Reader + 'static,
        on: bool,
        keep: impl Fn(bool) + 'static,
    ) -> Self {
        self.documents = Documents {
            reader: Some(Box::new(reader)),
            on,
            keep: Some(Box::new(keep)),
            now: Now::Nothing,
        };
        self
    }

    pub(crate) fn read_here(&mut self, on: bool) {
        self.documents.on = on;
        if let Some(keep) = &self.documents.keep {
            keep(on);
        }
    }

    /// Whether a press on it opens it here.
    pub(crate) fn reads(&self, file: &File) -> bool {
        let Documents { reader, on, .. } = &self.documents;
        let reader = reader.as_ref().filter(|_| *on && file.bytes.is_none_or(|n| n <= MOST));
        reader.is_some_and(|reader| reader.reads(&file.name))
    }

    pub(crate) fn read(&mut self, file: &File) {
        self.show(Sheet::Document { media: file.media.clone(), name: file.name.clone() });
        match self.view.media.get(&file.media) {
            Some(Media::Ready(_) | Media::Loading) => {}
            Some(Media::Failed(_)) => self.ask(Ask::FetchAgain(file.media.clone())),
            None => self.ask(Ask::Fetch(file.media.clone())),
        }
        self.read_when_there();
    }

    /// The document that was asked for may have come.
    pub(crate) fn read_when_there(&mut self) -> bool {
        let Some(Sheet::Document { media, name }) = &self.sheet else { return false };
        let Documents { reader: Some(reader), now, .. } = &mut self.documents else { return false };
        let (Now::Nothing, Some(Media::Ready(bytes))) = (&now, self.view.media.get(media)) else {
            return false;
        };
        let place = NativeView::new();
        *now = if reader.open(name, bytes, &place) { Now::Shows(place) } else { Now::Cannot };
        true
    }

    pub(crate) fn stop_reading(&mut self) {
        if let Some(reader) = &mut self.documents.reader
            && !matches!(std::mem::take(&mut self.documents.now), Now::Nothing)
        {
            reader.close();
        }
    }

    /// The system gave up on the one on show.
    pub fn cannot_read(&mut self) {
        if matches!(self.documents.now, Now::Shows(_)) {
            self.stop_reading();
            self.documents.now = Now::Cannot;
        }
    }

    /// Escape, pressed while the document had the keyboard.
    pub fn leave_document(&mut self) {
        if matches!(self.sheet, Some(Sheet::Document { .. })) {
            self.back();
        }
    }

    /// Somebody pressed a link in it.
    pub fn follow_from_document(&mut self, to: &str, tx: &mut Tx) {
        if matches!(self.sheet, Some(Sheet::Document { .. })) {
            self.follow(to, tx);
        }
    }
}

pub fn view(
    s: &Window,
    look: &Look,
    media: &MediaId,
    name: &Arc<str>,
    (width, height): (f32, f32),
    over: &mut Vec<El>,
) {
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let (id, file) = (media.clone(), name.to_string());
    let save = look
        .icon_button(&icons::SAVE, look.save())
        .on_press(move |s: &mut Window, tx: &mut Tx| s.save_file(&id, &file, tx))
        .build(k)
        .key("save-document");
    let title = look.title(&**name).truncate_middle().grow(1.0).shrink().min_w(0.0);
    let title = title.role("heading").level(2);
    let top = row().w_full().gap(6.0).items_center();
    let top = if look.phone {
        let back = look.icon_button(&icons::BACK, w.back).on_press(Window::back).build(k);
        let top = top.h(look.top + look.high).pt(look.high).pl(6.0).pr(6.0);
        top.child(back.key("page-back")).child(title).child(save)
    } else {
        let close = look.icon_button(&icons::CLOSE, w.close).control_size(ControlSize::Small);
        let close = close.on_press(Window::back).build(k).key("sheet-close");
        top.h(52.0).pl(18.0).pr(12.0).child(title).child(save).child(close)
    };

    let says = |words: &str| look.quiet(words).wrap().align(rune::Align::Center).max_w(300.0);
    let body = col().key("document").w_full().grow(1.0).min_h(0.0);
    let body = match (&s.documents.now, s.view.media.get(media)) {
        (Now::Shows(place), _) => body.native_view(place),
        (Now::Cannot, _) => body.center().child(says(w.cannot_show)),
        (_, Some(Media::Failed(why))) => body.center().child(says(why)),
        _ => body.center().child(Spinner::new().size(24.0).build(k)),
    };
    let panel = col().fill(if look.phone { c.bg_base } else { c.layer_01 }).child(top).child(body);
    let dialog = headless::Dialog::new("document-sheet").open(true).label(&**name);
    let dialog = if look.phone {
        dialog.content(panel.w_full().h(height))
    } else {
        let panel = panel
            .w((width - 48.0).min(960.0))
            .h(height - 64.0)
            .radius(k.radius.xl)
            .clip_corners([k.radius.xl; 4])
            .border(1.0, c.border_base);
        dialog
            .scrim(el().fill(c.scrim).token_motion(k.motion.overlay))
            .content(k.elevate(panel, &k.elevation.overlay))
    };
    dialog.on_close(Window::back).build(over);
}
