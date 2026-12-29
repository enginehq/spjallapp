//! What Windows and Linux need to make pictures to send of what they capture: NV12 in the colours
//! the receivers take it to have, BT.709 with black at 16. The heavy work is done by libyuv, which
//! is inside WebRTC already and uses what the processor has for it.

use std::ffi::c_int;
use std::time::{Duration, Instant};

use livekit::webrtc::video_frame::{NV12Buffer, VideoBuffer};

use crate::low_light::{LowLight, Planes};

/// libyuv's own, which is only pointed at.
#[repr(C)]
struct Matrix {
    _opaque: [u8; 0],
}

// SAFETY: as libyuv's headers have them; WebRTC's library, which LiveKit links, contains them.
unsafe extern "C" {
    /// BT.709 with black at 16, from blue, green, red and alpha in memory.
    static kArgbH709Constants: Matrix;

    fn ARGBToNV12Matrix(
        from: *const u8,
        from_stride: c_int,
        luma: *mut u8,
        luma_stride: c_int,
        chroma: *mut u8,
        chroma_stride: c_int,
        matrix: *const Matrix,
        width: c_int,
        height: c_int,
    ) -> c_int;
}

/// The size to send a screen at: its own, or smaller with the longest side no longer than
/// `longest`. Encoders want even sizes.
pub fn fit((width, height): (u32, u32), longest: u32) -> (u32, u32) {
    let side = width.max(height);
    let of = |x: u32| if side <= longest { x } else { x * longest / side };
    ((of(width) & !1).max(2), (of(height) & !1).max(2))
}

/// Has `draw` fill a new picture: luma and its stride, chroma and its stride. It says 0 when all
/// went well, as libyuv does.
pub fn picture(
    (width, height): (u32, u32),
    draw: impl FnOnce(*mut u8, c_int, *mut u8, c_int) -> c_int,
) -> Option<NV12Buffer> {
    let mut picture = NV12Buffer::new(width, height);
    let (luma_stride, chroma_stride) = picture.strides();
    let (luma, chroma) = picture.data_mut();
    let done =
        draw(luma.as_mut_ptr(), luma_stride as c_int, chroma.as_mut_ptr(), chroma_stride as c_int);
    (done == 0).then_some(picture)
}

/// Whether `data` has `rows` rows of `row` bytes, `stride` bytes from one to the next.
pub fn holds(data: &[u8], stride: usize, row: usize, rows: u32) -> bool {
    row > 0 && rows > 0 && stride >= row && data.len() >= stride * (rows as usize - 1) + row
}

/// Of a screen: blue, green, red and a byte that says nothing. The size must be even.
pub fn from_bgra(bgra: &[u8], stride: usize, size: (u32, u32)) -> Option<NV12Buffer> {
    let (width, height) = size;
    if !holds(bgra, stride, width as usize * 4, height) || width % 2 + height % 2 != 0 {
        return None;
    }
    picture(size, |luma, luma_stride, chroma, chroma_stride| {
        // SAFETY: `bgra` is as large as was checked above, the picture as `NV12Buffer` made it.
        unsafe {
            ARGBToNV12Matrix(
                bgra.as_ptr(),
                stride as c_int,
                luma,
                luma_stride,
                chroma,
                chroma_stride,
                &raw const kArgbH709Constants,
                width as c_int,
                height as c_int,
            )
        }
    })
}

/// A camera's picture as it comes, before its colours are ours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layout {
    /// Two bytes a pixel. Large pictures do not fit through USB 2 at 30 a second like this.
    Yuyv,
    /// Every picture a JPEG.
    Jpeg,
    /// What we send. Only few cameras have it.
    Nv12,
}

/// Copies a picture that is as it should be.
pub fn nv12(
    (luma, luma_stride): (&[u8], usize),
    (chroma, chroma_stride): (&[u8], usize),
    size: (u32, u32),
) -> Option<NV12Buffer> {
    let row = size.0 as usize;
    if !holds(luma, luma_stride, row, size.1) || !holds(chroma, chroma_stride, row, size.1 / 2) {
        return None;
    }
    let mut picture = NV12Buffer::new(size.0, size.1);
    let strides = picture.strides();
    let (to_luma, to_chroma) = picture.data_mut();
    let copy = |to: &mut [u8], to_stride: u32, from: &[u8], stride: usize| {
        for (to, from) in to.chunks_mut(to_stride as usize).zip(from.chunks(stride)) {
            to[..row].copy_from_slice(&from[..row]);
        }
    };
    copy(to_luma, strides.0, luma, luma_stride);
    copy(to_chroma, strides.1, chroma, chroma_stride);
    Some(picture)
}

/// A picture in one piece, as Windows gives it: `rows` rows of luma, each `pitch` bytes from the one
/// before, and the chroma right after them. Only `size` of it is to be seen. Nothing when `data`
/// does not hold that, or is upside down.
#[cfg(any(windows, test))]
pub fn nv12_in_one(data: &[u8], pitch: i32, rows: u32, size: (u32, u32)) -> Option<NV12Buffer> {
    let stride = usize::try_from(pitch).ok()?;
    if size.1 > rows || size.0 % 2 + size.1 % 2 != 0 {
        return None;
    }
    let (luma, chroma) = data.split_at_checked(stride.checked_mul(rows as usize)?)?;
    nv12((luma, stride), (chroma, stride), size)
}

/// The same picture, or a brighter one if it is dark.
pub fn brighten(picture: NV12Buffer, eye: &mut LowLight) -> NV12Buffer {
    let (width, height) = (picture.width(), picture.height());
    let (luma_stride, chroma_stride) = picture.strides();
    let (luma, chroma) = picture.data();
    let from = Planes {
        width: width as usize,
        height: height as usize,
        luma,
        luma_stride: luma_stride as usize,
        chroma,
        chroma_stride: chroma_stride as usize,
    };
    let Some(curve) = eye.look(&from) else { return picture };
    let mut brighter = NV12Buffer::new(width, height);
    let strides = brighter.strides();
    let (luma, chroma) = brighter.data_mut();
    curve.draw(&from, (luma, strides.0 as usize), (chroma, strides.1 as usize));
    brighter
}

/// One way a camera can give pictures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub layout: Layout,
}

/// The place of the best one: fast enough first, then as wide as everybody expects, then large.
/// Above 1920 the others would not see a difference, but this machine would.
pub fn best(shapes: &[Shape]) -> Option<usize> {
    let rank = |shape: &Shape| {
        let wide = shape.width * 9 == shape.height * 16;
        let small = shape.width.max(shape.height) <= 1920;
        // Of those that are too large, the smallest.
        let size = i64::from(shape.width) * i64::from(shape.height) * if small { 1 } else { -1 };
        // JPEGs only where nothing else is as good: they cost time and detail.
        (shape.fps > 28.0, small, wide, size, shape.layout != Layout::Jpeg, shape.layout)
    };
    let even =
        |shape: &Shape| shape.width % 2 + shape.height % 2 == 0 && shape.width * shape.height > 0;
    let fine = shapes.iter().enumerate().filter(|(_, shape)| even(shape));
    fine.max_by_key(|(_, shape)| rank(shape)).map(|(at, _)| at)
}

/// How long something may give no pictures before it is over. Only a picture that could be used
/// counts: what comes damaged, or starts and breaks again, would go on for ever otherwise.
pub struct Patience {
    longest: Duration,
    since: Option<Instant>,
}

impl Patience {
    pub fn new(longest: Duration) -> Self {
        Self { longest, since: None }
    }

    /// There should be pictures from now on. Said again before one came, it changes nothing.
    pub fn starts(&mut self, now: Instant) {
        self.since.get_or_insert(now);
    }

    /// A picture was used.
    #[cfg(any(windows, test))]
    pub fn rewarded(&mut self) {
        self.since = None;
    }

    /// How much of it is left, which is nothing when it is over.
    pub fn left(&self, now: Instant) -> Duration {
        self.longest.saturating_sub(self.since.map_or(Duration::ZERO, |since| now - since))
    }

    pub fn is_over(&self, now: Instant) -> bool {
        self.left(now).is_zero()
    }
}

/// Lets something happen no more often than it should, on average.
pub struct Pace {
    every: Duration,
    next: Instant,
}

impl Pace {
    pub fn new(per_second: u32) -> Self {
        Self { every: Duration::from_secs(1) / per_second, next: Instant::now() }
    }

    /// How long to wait at `now` until it may happen, and that it will happen then.
    pub fn wait(&mut self, now: Instant) -> Duration {
        let at = self.next.max(now);
        // From when it was due and not from when it happened, or it would be a little slower than
        // asked for; but what was missed long ago is not made up for.
        self.next = self.next.max(now.checked_sub(self.every).unwrap_or(now)) + self.every;
        at - now
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const BT709: (f32, f32) = (0.2126, 0.0722);

    /// The colour in the middle of a picture.
    pub fn seen(picture: &NV12Buffer) -> [u8; 3] {
        seen_at(picture, picture.width() as usize / 2, picture.height() as usize / 2)
    }

    pub fn seen_at(picture: &NV12Buffer, x: usize, y: usize) -> [u8; 3] {
        let (luma, chroma) = picture.data();
        let strides = picture.strides();
        let at = y / 2 * strides.1 as usize + x / 2 * 2;
        [luma[y * strides.0 as usize + x], chroma[at], chroma[at + 1]]
    }

    pub fn near(a: [u8; 3], b: [f32; 3]) {
        let near = a.iter().zip(b).all(|(a, b)| (f32::from(*a) - b).abs() <= 2.0);
        assert!(near, "{a:?} is not {b:?}");
    }

    /// What a colour from 0 to 1 is in a standard, with black at 16 or at 0.
    pub fn coded([r, g, b]: [f32; 3], (red, blue): (f32, f32), full: bool) -> [f32; 3] {
        let y = red * r + (1.0 - red - blue) * g + blue * b;
        let (cb, cr) = ((b - y) / (2.0 * (1.0 - blue)), (r - y) / (2.0 * (1.0 - red)));
        match full {
            true => [255.0 * y, 128.0 + 255.0 * cb, 128.0 + 255.0 * cr],
            false => [16.0 + 219.0 * y, 128.0 + 224.0 * cb, 128.0 + 224.0 * cr],
        }
    }

    pub const COLOURS: [[f32; 3]; 6] = [
        [0.0, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        [0.8, 0.55, 0.45],
        [0.7, 0.2, 0.2],
        [0.2, 0.6, 0.3],
        [0.1, 0.2, 0.7],
    ];

    #[test]
    fn a_screen_keeps_its_colours() {
        for colour in COLOURS {
            let [r, g, b] = colour.map(|x| (x * 255.0) as u8);
            // Rows are longer than the picture, as graphics cards have them, and what is there is
            // anything. The lower half has another colour, so that every row has its place.
            let (w, h, stride) = (64, 32, 300);
            let mut bgra = vec![0x5a; stride * h];
            for (y, row) in bgra.chunks_mut(stride).enumerate() {
                let pixel = if y < h / 2 { [b, g, r, 0] } else { [g, r, b, 0] };
                row[..w * 4].as_chunks_mut::<4>().0.fill(pixel);
            }
            let picture = from_bgra(&bgra, stride, (w as u32, h as u32)).unwrap();
            let [red, green, blue] = colour;
            for x in [0, w / 2, w - 2] {
                for y in [0, 6, 14] {
                    near(seen_at(&picture, x, y), coded(colour, BT709, false));
                    near(seen_at(&picture, x, y + 16), coded([blue, red, green], BT709, false));
                }
            }
        }
    }

    #[test]
    fn a_picture_that_is_too_short_is_refused() {
        assert!(from_bgra(&[0; 64 * 32 * 4 - 1], 64 * 4, (64, 32)).is_none());
        assert!(from_bgra(&[0; 63 * 32 * 4], 63 * 4, (63, 32)).is_none(), "an odd size");
        assert!(nv12((&[0; 64 * 32], 64), (&[0; 64 * 15], 64), (64, 32)).is_none());
    }

    #[test]
    fn a_picture_in_one_piece_is_read_as_it_lies() {
        // 64 by 32 to be seen, of 36 rows of 80 bytes: what is beside it and below is anything.
        let (stride, rows) = (80, 36);
        let mut data = vec![0x5a; stride * rows * 3 / 2];
        for y in 0..32 {
            data[y * stride..][..64].fill(y as u8);
        }
        for y in 0..16 {
            data[(rows + y) * stride..][..64].fill(100 + y as u8);
        }
        let picture = nv12_in_one(&data, 80, 36, (64, 32)).unwrap();
        for y in [0, 7, 31] {
            let chroma = 100 + y as u8 / 2;
            assert_eq!(seen_at(&picture, 63, y), [y as u8, chroma, chroma]);
        }
        assert!(nv12_in_one(&data, -80, 36, (64, 32)).is_none(), "upside down");
        assert!(nv12_in_one(&data, 60, 36, (64, 32)).is_none(), "rows shorter than the picture");
        assert!(nv12_in_one(&data, 80, 30, (64, 32)).is_none(), "fewer rows than it has");
        assert!(nv12_in_one(&data[..80 * 50], 80, 36, (64, 32)).is_none(), "cut off");
        assert!(nv12_in_one(&data, i32::MAX, u32::MAX, (64, 32)).is_none());
    }

    #[test]
    fn only_a_picture_begins_the_time_anew() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut patience = Patience::new(Duration::from_secs(60));
        assert!(!patience.is_over(at(1000)), "nothing is missing");
        patience.starts(at(1000));
        // It starts again and again, and breaks before a picture comes.
        for seconds in 1000..1060 {
            patience.starts(at(seconds));
            assert!(!patience.is_over(at(seconds)));
        }
        assert_eq!(patience.left(at(1050)), Duration::from_secs(10));
        assert!(patience.is_over(at(1060)));
        patience.rewarded();
        assert!(!patience.is_over(at(1060)));
        patience.starts(at(1061));
        assert!(!patience.is_over(at(1120)) && patience.is_over(at(1121)));
    }

    #[test]
    fn a_dark_camera_is_brightened() {
        let dark = || nv12((&[40; 64 * 32], 64), (&[120; 64 * 16], 64), (64, 32)).unwrap();
        let mut eye = LowLight::default();
        assert!(seen(&brighten(dark(), &mut eye))[0] > 80);
        let lit = nv12((&[130; 64 * 32], 64), (&[120; 64 * 16], 64), (64, 32)).unwrap();
        assert_eq!(seen(&brighten(lit, &mut LowLight::default()))[0], 130);
    }

    #[test]
    fn a_large_screen_is_made_smaller() {
        assert_eq!(fit((1920, 1080), 2560), (1920, 1080));
        assert_eq!(fit((3840, 2160), 2560), (2560, 1440));
        assert_eq!(fit((2160, 3840), 2560), (1440, 2560));
        assert_eq!(fit((1367, 769), 2560), (1366, 768));
        assert_eq!(fit((5120, 1440), 2560), (2560, 720));
    }

    #[test]
    fn the_best_way_to_use_a_camera() {
        let shape = |width, height, fps, layout| Shape { width, height, fps, layout };
        let usb = [
            shape(640, 480, 30.0, Layout::Yuyv),
            shape(1920, 1080, 5.0, Layout::Yuyv),
            shape(1280, 720, 30.0, Layout::Jpeg),
            shape(1920, 1080, 30.0, Layout::Jpeg),
            shape(3840, 2160, 30.0, Layout::Jpeg),
        ];
        assert_eq!(best(&usb), Some(3), "large pictures only fit as JPEGs");
        let built_in = [
            shape(1280, 720, 30.0, Layout::Jpeg),
            shape(1280, 720, 29.97, Layout::Yuyv),
            shape(1280, 720, 30.0, Layout::Nv12),
            shape(1600, 1200, 30.0, Layout::Yuyv),
        ];
        assert_eq!(best(&built_in), Some(2));
        assert_eq!(best(&built_in[..2]), Some(1));
        assert_eq!(best(&[shape(3840, 2160, 30.0, Layout::Nv12)]), Some(0));
        assert_eq!(best(&[shape(640, 480, 10.0, Layout::Yuyv)]), Some(0), "better than nothing");
        assert_eq!(best(&[]), None);
    }

    #[test]
    fn a_fast_screen_is_slowed_down_and_a_slow_one_is_not() {
        let start = Instant::now();
        let count = |hertz: u32| {
            let mut pace = Pace::new(60);
            let (mut now, mut sent) = (start, 0);
            let mut shown = 0;
            while now < start + Duration::from_secs(2) {
                now += pace.wait(now);
                sent += 1;
                // The next picture that the screen has after this one.
                while start + Duration::from_secs(shown) / hertz <= now {
                    shown += 1;
                }
                now = start + Duration::from_secs(shown) / hertz;
            }
            sent
        };
        assert!((115..=122).contains(&count(144)), "{}", count(144));
        assert!((117..=122).contains(&count(60)), "{}", count(60));
        assert!((58..=62).contains(&count(30)), "{}", count(30));
    }

    #[test]
    fn a_picture_is_made_in_time() {
        let (w, h) = (2560, 1440);
        let bgra = vec![90; w * h * 4];
        let start = Instant::now();
        for _ in 0..20 {
            from_bgra(&bgra, w * 4, (w as u32, h as u32)).unwrap();
        }
        let each = start.elapsed() / 20;
        println!("{each:?} a screen");
        assert!(cfg!(debug_assertions) || each < Duration::from_millis(12));
    }
}
