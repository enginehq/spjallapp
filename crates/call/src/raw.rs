//! What only Linux needs: other systems turn a camera's pictures into ours themselves, and say when
//! a screen looks different.

use std::ffi::c_int;

use livekit::webrtc::video_frame::{NV12Buffer, VideoBuffer};

use crate::frames::{Layout, holds, nv12, picture};

// SAFETY: as libyuv's headers have them; WebRTC's library, which LiveKit links, contains them.
unsafe extern "C" {
    fn YUY2ToNV12(
        from: *const u8,
        from_stride: c_int,
        luma: *mut u8,
        luma_stride: c_int,
        chroma: *mut u8,
        chroma_stride: c_int,
        width: c_int,
        height: c_int,
    ) -> c_int;

    fn MJPGToNV12(
        from: *const u8,
        from_size: usize,
        luma: *mut u8,
        luma_stride: c_int,
        chroma: *mut u8,
        chroma_stride: c_int,
        from_width: c_int,
        from_height: c_int,
        width: c_int,
        height: c_int,
    ) -> c_int;
}

/// What a camera's numbers mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colours {
    /// How much of red and of blue there is in the luma.
    red: f32,
    blue: f32,
    /// Black is at 0 and not at 16.
    full: bool,
}

impl Colours {
    /// What we send.
    const OURS: Self = Self { red: 0.2126, blue: 0.0722, full: false };

    /// From what V4L2 says of a picture: its colour space, its matrix and its range, by the numbers
    /// of `linux/videodev2.h`. Each can be left open, and then it follows from the one before.
    pub fn of(space: u32, matrix: u32, range: u32, layout: Layout) -> Self {
        let (red, blue) = match (matrix, space) {
            // BT.709 is also meant for the colours of films. The second of each is for more colours.
            (2 | 4, _) | (0, 3 | 12) => (0.2126, 0.0722),
            // BT.2020 and SMPTE 240M.
            (6 | 7, _) | (0, 10) => (0.2627, 0.0593),
            (8, _) | (0, 2) => (0.212, 0.087),
            // BT.601, as most USB cameras and JPEGs have it.
            _ => (0.299, 0.114),
        };
        let full = match range {
            1 => true,
            2 => false,
            // Few drivers say it of a JPEG that is not in the colour space called JPEG.
            _ => space == 7 || layout == Layout::Jpeg,
        };
        Self { red, blue, full }
    }
}

/// Of a camera on Linux, in whatever colours it has.
pub fn from_camera(
    data: &[u8],
    layout: Layout,
    stride: usize,
    size: (u32, u32),
    colours: Colours,
) -> Option<NV12Buffer> {
    let (width, height) = size;
    if width % 2 + height % 2 != 0 {
        return None;
    }
    let (w, h) = (width as c_int, height as c_int);
    let mut made = match layout {
        Layout::Yuyv => {
            if !holds(data, stride, width as usize * 2, height) {
                return None;
            }
            picture(size, |luma, luma_stride, chroma, chroma_stride| {
                // SAFETY: as in `from_bgra`.
                unsafe {
                    let (from, stride) = (data.as_ptr(), stride as c_int);
                    YUY2ToNV12(from, stride, luma, luma_stride, chroma, chroma_stride, w, h)
                }
            })
        }
        Layout::Jpeg => picture(size, |luma, luma_stride, chroma, chroma_stride| {
            // SAFETY: libyuv reads no more than the length it is given, and refuses a JPEG of
            // another size than it is told.
            unsafe {
                let (from, len) = (data.as_ptr(), data.len());
                MJPGToNV12(from, len, luma, luma_stride, chroma, chroma_stride, w, h, w, h)
            }
        }),
        Layout::Nv12 => {
            let rows = height as usize;
            let chroma_at = stride * rows;
            if !holds(data, stride, width as usize, height + height / 2) {
                return None;
            }
            nv12((&data[..chroma_at], stride), (&data[chroma_at..], stride), size)
        }
    }?;
    if colours != Colours::OURS {
        recolour(&mut made, colours);
    }
    Some(made)
}

const ONE: f32 = 16384.0;

/// From a camera's colours to ours: skin is too red without it.
fn recolour(picture: &mut NV12Buffer, from: Colours) {
    // What a step of Cb and of Cr does to red, green and blue in the one, and what that is in the
    // other. The luma itself stays, for grey is grey in both.
    let (ours, full) = (Colours::OURS, from.full);
    let (red, blue) = (2.0 * (1.0 - from.red), 2.0 * (1.0 - from.blue));
    let green = |of: f32, step: f32| -of * step / (1.0 - from.red - from.blue);
    let rest = 1.0 - ours.red - ours.blue;
    let luma_cb = ours.blue * blue + rest * green(from.blue, blue);
    let luma_cr = ours.red * red + rest * green(from.red, red);
    let (as_cb, as_cr) = (0.5 / (1.0 - ours.blue), 0.5 / (1.0 - ours.red));

    // Luma has 219 steps and chroma 224 with black at 16, and both have 255 with black at 0.
    let (luma_all, chroma_all) = if full { (255.0, 255.0) } else { (219.0, 224.0) };
    let of = |x: f32, to: f32, from: f32| (x * to / from * ONE) as i32;
    let y = of(1.0, 219.0, luma_all);
    let base = ((16.5 - if full { 0.0 } else { 16.0 * 219.0 / luma_all }) * ONE) as i32;
    let (y_cb, y_cr) = (of(luma_cb, 219.0, chroma_all), of(luma_cr, 219.0, chroma_all));
    let cb = [(blue - luma_cb) * as_cb, -luma_cr * as_cb].map(|x| of(x, 224.0, chroma_all));
    let cr = [-luma_cb * as_cr, (red - luma_cr) * as_cr].map(|x| of(x, 224.0, chroma_all));
    let shift = |x: i32, low: i32, high: i32| (x >> 14).clamp(low, high) as u8;
    let middle = (128.5 * ONE) as i32;

    let width = picture.width() as usize;
    let (luma_stride, chroma_stride) = picture.strides();
    let (luma, chroma) = picture.data_mut();
    let rows =
        luma.chunks_mut(luma_stride as usize * 2).zip(chroma.chunks_mut(chroma_stride as usize));
    for (luma, chroma) in rows {
        let (above, below) = luma.split_at_mut(luma_stride as usize);
        let pairs = above[..width].as_chunks_mut::<2>().0.iter_mut();
        let pairs = pairs.zip(below[..width].as_chunks_mut::<2>().0);
        for ((above, below), chroma) in pairs.zip(chroma[..width].as_chunks_mut::<2>().0) {
            let (b, r) = (i32::from(chroma[0]) - 128, i32::from(chroma[1]) - 128);
            let more = base + y_cb * b + y_cr * r;
            for luma in above.iter_mut().chain(below) {
                *luma = shift(y * i32::from(*luma) + more, 16, 235);
            }
            *chroma = [
                shift(cb[0] * b + cb[1] * r + middle, 16, 240),
                shift(cr[0] * b + cr[1] * r + middle, 16, 240),
            ];
        }
    }
}

/// Tells whether a screen looks different, for systems that do not say so themselves.
#[derive(Default)]
pub struct Watch {
    size: (usize, usize),
    rows: Vec<u8>,
}

impl Watch {
    /// Every fourth row is enough to notice a letter, and much quicker. What is thinner than that
    /// is noticed when the screen is sent again anyway.
    const STEP: usize = 4;

    /// Whether these `row` bytes in rows of `stride` are others than the last time.
    pub fn changed(&mut self, data: &[u8], stride: usize, row: usize) -> bool {
        let rows = || data.chunks(stride).step_by(Self::STEP).filter_map(|line| line.get(..row));
        let size = (row, data.len() / stride);
        if self.size == size && rows().eq(self.rows.chunks(row)) {
            return false;
        }
        self.size = size;
        self.rows.clear();
        for line in rows() {
            self.rows.extend_from_slice(line);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::frames::tests::{BT709, COLOURS, coded, near, seen, seen_at};

    /// 64 by 32, the left half (204, 140, 115) and the right half (51, 77, 179).
    const JPEG: &[u8] = include_bytes!("two-colours.jpg");
    const USB: Colours = Colours { red: 0.299, blue: 0.114, full: false };

    #[test]
    fn what_is_no_picture_is_refused() {
        let refused = |data: &[u8], layout, stride| {
            from_camera(data, layout, stride, (64, 32), Colours::OURS).is_none()
        };
        assert!(refused(&[0; 100], Layout::Yuyv, 128));
        assert!(refused(&[0; 100], Layout::Nv12, 64));
        assert!(refused(b"not a picture", Layout::Jpeg, 0));
        assert!(refused(&JPEG[..200], Layout::Jpeg, 0), "half a picture");
        assert!(
            from_camera(JPEG, Layout::Jpeg, 0, (128, 32), Colours::OURS).is_none(),
            "of another size"
        );
    }

    #[test]
    fn a_camera_gets_the_colours_of_a_screen() {
        let size = (64, 32);
        // As V4L2 says it: nothing at all, a webcam, television, a wide range, and an old standard.
        let said = [
            (0, 0, 0),
            (8, 1, 0),
            (3, 0, 0),
            (1, 0, 1),
            (10, 0, 0),
            (3, 1, 2),
            (2, 0, 0),
            (7, 0, 0),
        ];
        for (colour, (space, matrix, range)) in
            COLOURS.into_iter().flat_map(|colour| said.map(|said| (colour, said)))
        {
            let as_said = Colours::of(space, matrix, range, Layout::Yuyv);
            let numbers = coded(colour, (as_said.red, as_said.blue), as_said.full);
            let [y, cb, cr] = numbers.map(|x| x.round().min(255.0) as u8);
            let yuyv: Vec<u8> = [y, cb, y, cr].into_iter().cycle().take(64 * 32 * 2).collect();
            let picture = from_camera(&yuyv, Layout::Yuyv, 128, size, as_said).unwrap();
            near(seen(&picture), coded(colour, BT709, false));

            let mut nv12 = vec![y; 64 * 32];
            nv12.extend([cb, cr].into_iter().cycle().take(64 * 16));
            let picture = from_camera(&nv12, Layout::Nv12, 64, size, as_said).unwrap();
            near(seen(&picture), coded(colour, BT709, false));
        }
    }

    #[test]
    fn what_a_camera_says_of_its_colours() {
        let of = |space, matrix, range| Colours::of(space, matrix, range, Layout::Yuyv);
        assert_eq!(of(0, 0, 0), USB);
        assert_eq!(of(8, 0, 0), USB, "a webcam");
        assert_eq!(of(3, 0, 0), Colours::OURS);
        assert_eq!(of(8, 2, 2), Colours::OURS, "the matrix counts for more than the space");
        assert_eq!(of(3, 1, 1), Colours { full: true, ..USB });
        let jpeg = |range| Colours::of(8, 0, range, Layout::Jpeg);
        assert_eq!((jpeg(0).full, jpeg(1).full, jpeg(2).full), (true, true, false));
    }

    #[test]
    fn a_jpeg_is_read_with_its_colours() {
        // Webcams leave out the tables that everybody knows.
        let mut short = JPEG[..2].to_vec();
        let mut rest = &JPEG[2..];
        while let [0xff, kind, high, low, ..] = *rest {
            let (part, more) = rest.split_at(2 + usize::from(high) * 256 + usize::from(low));
            if kind != 0xc4 {
                short.extend(part);
            }
            rest = more;
            // What comes after this is the picture itself.
            if kind == 0xda {
                break;
            }
        }
        short.extend(rest);
        assert!(short.len() + 400 < JPEG.len());
        let colours = Colours::of(8, 0, 0, Layout::Jpeg);
        for jpeg in [JPEG, &short] {
            let picture = from_camera(jpeg, Layout::Jpeg, 0, (64, 32), colours).unwrap();
            let of = |rgb: [f32; 3]| coded(rgb.map(|x| x / 255.0), BT709, false);
            near(seen_at(&picture, 16, 16), of([204.0, 140.0, 115.0]));
            near(seen_at(&picture, 48, 16), of([51.0, 77.0, 179.0]));
        }
    }

    #[test]
    fn a_new_letter_is_noticed() {
        let (row, stride, rows) = (400, 416, 100);
        let mut screen = vec![7; stride * rows];
        let mut watch = Watch::default();
        assert!(watch.changed(&screen, stride, row));
        assert!(!watch.changed(&screen, stride, row));
        for y in 41..47 {
            screen[y * stride + 100] = 8;
        }
        assert!(watch.changed(&screen, stride, row));
        assert!(!watch.changed(&screen, stride, row));
        screen[44 * stride + row] = 9;
        assert!(!watch.changed(&screen, stride, row), "beside the picture");
        assert!(watch.changed(&screen[..stride * 50], stride, row), "another size");
    }

    #[test]
    fn a_picture_is_made_in_time() {
        let yuyv = vec![90; 1920 * 1080 * 2];
        let start = Instant::now();
        for _ in 0..20 {
            from_camera(&yuyv, Layout::Yuyv, 1920 * 2, (1920, 1080), USB).unwrap();
        }
        let each = start.elapsed() / 20;
        println!("{each:?} a camera's picture");
        assert!(cfg!(debug_assertions) || each < Duration::from_millis(12));
    }
}
