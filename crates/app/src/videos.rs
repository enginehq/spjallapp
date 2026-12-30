//! Videos of a call on their way to the window: each has a surface, and a task that fills it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::StreamExt;
use rune::native_surface::{ByteFrame, ColorInfo, Format, Transfer};
use rune::{NativeSurface, Waker};
use spjallapp_meet::Video;
use spjallapp_meet::call::VideoKind;
use spjallapp_meet::call::webrtc::native::yuv_helper;
use spjallapp_meet::call::webrtc::prelude::*;
use spjallapp_meet::call::webrtc::video_stream::native::NativeVideoStream;
use tokio::task::JoinHandle;

pub struct Videos {
    shown: HashMap<Arc<str>, Shown>,
    /// Draws the window again: a surface has a new picture.
    redraw: Waker,
    /// A video has its first picture, so its tile is another one.
    begun: Arc<dyn Fn() + Send + Sync>,
}

struct Shown {
    surface: NativeSurface,
    begun: Arc<AtomicBool>,
    reading: JoinHandle<()>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.reading.abort();
    }
}

impl Videos {
    pub fn new(redraw: Waker, begun: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { shown: HashMap::new(), redraw, begun }
    }

    /// Where `video` is drawn, once it has a picture.
    pub fn surface(&mut self, video: &Video, kind: VideoKind, mine: bool) -> Option<NativeSurface> {
        let shown = self.shown.entry(video.id.clone()).or_insert_with(|| {
            let surface = NativeSurface::new();
            surface.set_waker(self.redraw.clone());
            // People expect themselves as in a mirror.
            surface.set_mirrored(mine && kind == VideoKind::Camera);
            let begun = Arc::new(AtomicBool::new(false));
            let first = {
                let (begun, tell) = (begun.clone(), self.begun.clone());
                move || {
                    begun.store(true, Ordering::Release);
                    tell();
                }
            };
            Shown {
                reading: tokio::spawn(read(video.clone(), surface.clone(), kind, first)),
                surface,
                begun,
            }
        });
        shown.begun.load(Ordering::Acquire).then(|| shown.surface.clone())
    }

    /// Lets go of the videos that are not among `there`.
    pub fn keep(&mut self, there: &HashSet<Arc<str>>) {
        self.shown.retain(|id, _| there.contains(id));
    }
}

fn colors(kind: VideoKind) -> ColorInfo {
    let transfer = match kind {
        VideoKind::Screen => Transfer::Srgb,
        VideoKind::Camera => Transfer::Bt709,
    };
    ColorInfo { transfer, ..ColorInfo::default() }
}

async fn read(video: Video, surface: NativeSurface, kind: VideoKind, first: impl Fn()) {
    let mut frames = NativeVideoStream::new(video.track);
    let mut count = 0;
    let mut shown = false;
    while let Some(frame) = frames.next().await {
        count += 1;
        if let Err(error) = show(&surface, &*frame.buffer, kind, count) {
            log::error!("drawing a video: {error}");
            continue;
        }
        if !shown {
            shown = true;
            first();
        }
    }
}

fn show(
    surface: &NativeSurface,
    buffer: &dyn VideoBuffer,
    kind: VideoKind,
    id: u64,
) -> Result<(), String> {
    #[cfg(target_vendor = "apple")]
    if let Some(picture) = buffer.as_native().and_then(spjallapp_meet::call::apple::Picture::of) {
        use rune::native_surface::macos::PixelBuffer;
        // SAFETY: `picture` holds a live CVPixelBuffer that nothing writes to any more.
        let buffer = unsafe { PixelBuffer::from_raw(picture.as_raw()) }?;
        return surface.push(buffer.with_color(colors(kind)), id);
    }
    // Decoded in software: the planes go up to the GPU from here.
    let i420 = buffer.to_i420();
    let (w, h) = (i420.width() & !1, i420.height() & !1);
    let (y, u, v) = i420.data();
    let (sy, su, sv) = i420.strides();
    let size = w as usize * h as usize;
    let (mut luma, mut chroma) = (vec![0; size], vec![0; size / 2]);
    yuv_helper::i420_to_nv12(y, sy, u, su, v, sv, &mut luma, w, &mut chroma, w, w as i32, h as i32);
    let planes = [luma, chroma];
    surface.push_bytes(ByteFrame::new(w, h, Format::Nv12Video, colors(kind), planes), id)
}
