//! A made-up screen: coloured code in small letters that stands still, then scrolls. Any frame can
//! be drawn again from its number, so what arrives can be compared with what was sent.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use font8x8::{BASIC_FONTS, UnicodeFonts};

const PAGE_LINES: usize = 400;
const LINE: usize = 12;
/// Even, so that chroma lands on whole samples.
const STEP: usize = 4;

/// Luma, Cb and Cr of each colour, BT.709 video range.
const INK: [[u8; 3]; 5] =
    [[210, 128, 128], [150, 160, 100], [165, 90, 150], [130, 110, 175], [110, 128, 128]];
const PAPER: [u8; 3] = [30, 130, 127];

const WORDS: [&str; 24] = [
    "let",
    "fn",
    "struct",
    "match",
    "async",
    "await",
    "room",
    "frame",
    "0x1F",
    "=>",
    "{",
    "}",
    "self.lines",
    "Duration::from_millis(40)",
    "// text must stay sharp",
    "\"hello\"",
    "impl",
    "return",
    "&mut",
    "Vec<u8>",
    "Some(x)",
    "None",
    "1080",
    ";",
];

pub struct Screen {
    pub width: usize,
    pub height: usize,
    /// One tall page of NV12, which the screen shows a window of.
    luma: Vec<u8>,
    chroma: Vec<u8>,
    page: usize,
}

impl Screen {
    pub fn new(width: usize, height: usize) -> Self {
        let page = PAGE_LINES * LINE;
        let mut luma = vec![PAPER[0]; width * page];
        let mut chroma: Vec<u8> =
            [PAPER[1], PAPER[2]].into_iter().cycle().take(width * page / 2).collect();
        let mut seed = 7u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as usize
        };
        for line in 0..PAGE_LINES {
            let mut x = 16 + (next() % 5) * 32;
            // Short and long lines, as code has.
            let end = width * (30 + next() % 65) / 100;
            while x < end {
                let ink = INK[next() % INK.len()];
                for c in WORDS[next() % WORDS.len()].chars() {
                    if x + 8 > width {
                        break;
                    }
                    let glyph = BASIC_FONTS.get(c).unwrap_or_default();
                    for (dy, bits) in glyph.into_iter().enumerate() {
                        for dx in 0..8 {
                            if bits >> dx & 1 == 1 {
                                let (px, py) = (x + dx, line * LINE + 2 + dy);
                                luma[py * width + px] = ink[0];
                                let at = py / 2 * width + px / 2 * 2;
                                chroma[at..at + 2].copy_from_slice(&ink[1..]);
                            }
                        }
                    }
                    x += 8;
                }
                x += 8;
            }
        }
        Self { width, height, luma, chroma, page }
    }

    /// How far down the page frame `id` is: two seconds still, then two seconds of scrolling.
    fn top(&self, id: u32) -> usize {
        let (rounds, at) = (id as usize / 240, id as usize % 240);
        (rounds * 120 + at.saturating_sub(120)) * STEP % (self.page - self.height) / 2 * 2
    }

    /// The rows of frame `id`: luma, then interleaved chroma.
    pub fn frame(&self, id: u32) -> (&[u8], &[u8]) {
        let (w, top) = (self.width, self.top(id));
        (
            &self.luma[top * w..(top + self.height) * w],
            &self.chroma[top / 2 * w..(top + self.height) / 2 * w],
        )
    }

    /// Makes a frame `fps` times a second until `running` says stop: its number, luma and chroma.
    pub fn play(&self, fps: u32, running: &AtomicBool, mut made: impl FnMut(u32, &[u8], &[u8])) {
        let start = Instant::now();
        for id in 1.. {
            if !running.load(Ordering::Relaxed) {
                return;
            }
            let (luma, chroma) = self.frame(id);
            made(id, luma, chroma);
            let due = start + Duration::from_secs_f64(f64::from(id) / f64::from(fps));
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
    }

    /// How like frame `id` this luma is, in decibels. Above 40 the eye sees no difference; under
    /// 30 small letters are smeared. `full` is of luma from 0 to 255; ours is from 16 to 235.
    pub fn sharpness(&self, id: u32, luma: &[u8], stride: usize, full: bool) -> f64 {
        let (want, _) = self.frame(id);
        let as_theirs: [u8; 256] = std::array::from_fn(|y| match full {
            true => ((y as f64 - 16.0) * 255.0 / 219.0).round().clamp(0.0, 255.0) as u8,
            false => y as u8,
        });
        let mut sum = 0u64;
        // Every third row is enough, and quick.
        for y in (0..self.height).step_by(3) {
            let (a, b) = (&want[y * self.width..][..self.width], &luma[y * stride..][..self.width]);
            sum += a
                .iter()
                .zip(b)
                .map(|(a, b)| u64::from(as_theirs[*a as usize].abs_diff(*b)).pow(2))
                .sum::<u64>();
        }
        let mean = sum as f64 / (self.height.div_ceil(3) * self.width) as f64;
        if mean == 0.0 { 99.0 } else { 10.0 * (255.0 * 255.0 / mean).log10() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_like_itself_and_not_like_another() {
        let s = Screen::new(640, 360);
        let sent = s.frame(200).0.to_vec();
        assert_eq!(s.sharpness(200, &sent, 640, false), 99.0);
        assert!(s.sharpness(210, &sent, 640, false) < 25.0);
        assert_eq!(s.top(0), s.top(119), "still first");
        assert!(s.top(130) > s.top(120), "then it scrolls");
    }
}
