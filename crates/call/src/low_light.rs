//! Brightens a camera's picture in a dark room. macOS lets no app set a camera's exposure, and in
//! the evening a face lit by its screen is some 10% grey.

/// What the middle of a dark picture is brought to, of 1. An evening should still look like one:
/// more makes faces flat, and shows how little the camera saw.
const MIDDLE: f32 = 0.34;
/// More than this shows mostly noise.
const MOST: f32 = 4.5;
/// Less than this is not worth touching the picture for.
const LEAST: f32 = 1.15;
/// How much of the way to a new brightness each picture goes, so that it does not flicker.
const STEP: f32 = 0.08;

/// The planes of an NV12 picture in video range, and the bytes from one row to the next.
#[derive(Clone, Copy)]
pub struct Planes<'a> {
    pub width: usize,
    pub height: usize,
    pub luma: &'a [u8],
    pub luma_stride: usize,
    pub chroma: &'a [u8],
    pub chroma_stride: usize,
}

/// The gain so far; one for each camera.
#[derive(Default)]
pub struct LowLight {
    gain: Option<f32>,
}

impl LowLight {
    /// How much to brighten the next picture, or nothing if it is bright enough.
    pub fn look(&mut self, picture: &Planes) -> Option<Curve> {
        let wanted = wanted(picture);
        let gain = self.gain.map_or(wanted, |gain| gain + (wanted - gain) * STEP);
        self.gain = Some(gain);
        (gain > LEAST).then(|| Curve::new(gain))
    }
}

fn wanted(p: &Planes) -> f32 {
    // Where a face is; the edges of a room are often darker than anyone in it.
    let mut counts = [0u32; 256];
    let mut all = 0;
    for y in (p.height * 15 / 100..p.height * 85 / 100).step_by(8) {
        let row = &p.luma[y * p.luma_stride..][..p.width];
        for luma in row[p.width / 5..p.width * 4 / 5].iter().step_by(8) {
            counts[usize::from(*luma)] += 1;
            all += 1;
        }
    }
    let share = |share: f32| {
        let mut left = (all as f32 * share) as u32;
        let at = counts.iter().position(|n| {
            let found = *n > left;
            left = left.saturating_sub(*n);
            found
        });
        of_one(at.unwrap_or(255) as u8)
    };
    let (middle, bright) = (share(0.5).max(0.01), share(0.95));
    if middle >= MIDDLE {
        return 1.0;
    }
    let gain = MIDDLE * (1.0 - middle) / (middle * (1.0 - MIDDLE));
    // Dark clothes in good light are meant to be dark.
    let dark = ((0.8 - bright) / 0.3).clamp(0.0, 1.0);
    1.0 + (gain.min(MOST) - 1.0) * dark
}

fn of_one(luma: u8) -> f32 {
    ((f32::from(luma) - 16.0) / 219.0).clamp(0.0, 1.0)
}

/// Lifts the dark by up to a gain, the light less and less, and white not at all.
pub struct Curve {
    luma: [u8; 256],
    /// By luma: how much further from grey a colour goes, in 256ths.
    color: [i32; 256],
}

impl Curve {
    fn new(gain: f32) -> Self {
        let lift = |x: f32| x * gain / (1.0 + (gain - 1.0) * x);
        Self {
            luma: std::array::from_fn(|y| (lift(of_one(y as u8)) * 219.0 + 16.5) as u8),
            color: std::array::from_fn(|y| {
                let x = of_one(y as u8).max(0.02);
                // As much as the luma would be true, but colours carry most of the noise.
                ((lift(x) / x).powf(0.55) * 256.0) as i32
            }),
        }
    }

    pub fn draw(
        &self,
        from: &Planes,
        (luma, luma_stride): (&mut [u8], usize),
        (chroma, chroma_stride): (&mut [u8], usize),
    ) {
        for y in 0..from.height {
            let row = &from.luma[y * from.luma_stride..][..from.width];
            for (to, from) in luma[y * luma_stride..][..from.width].iter_mut().zip(row) {
                *to = self.luma[usize::from(*from)];
            }
        }
        for y in 0..from.height / 2 {
            let lights = &from.luma[2 * y * from.luma_stride..][..from.width];
            let row = &from.chroma[y * from.chroma_stride..][..from.width];
            let to = &mut chroma[y * chroma_stride..][..from.width];
            for ((to, from), light) in to
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(row.as_chunks::<2>().0)
                .zip(lights.as_chunks::<2>().0)
            {
                let more = self.color[usize::from(light[0])];
                for (to, from) in to.iter_mut().zip(from) {
                    let color = 128 + (((i32::from(*from) - 128) * more) >> 8);
                    *to = color.clamp(16, 240) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 160;
    const H: usize = 90;

    fn planes<'a>(luma: &'a [u8], chroma: &'a [u8]) -> Planes<'a> {
        Planes { width: W, height: H, luma, luma_stride: W, chroma, chroma_stride: W }
    }

    #[test]
    fn a_dark_room_gets_light_and_a_lit_one_is_left_alone() {
        let chroma = [120; W * H / 2];
        let dark = [40; W * H];
        let curve = LowLight::default().look(&planes(&dark, &chroma)).expect("dark");
        let (mut luma, mut color) = (vec![0; W * H], vec![0; W * H / 2]);
        curve.draw(&planes(&dark, &chroma), (&mut luma, W), (&mut color, W));
        assert!((85..96).contains(&luma[0]), "{}", luma[0]);
        assert!(color[0] < 115, "its colour is lifted too: {}", color[0]);

        assert!(LowLight::default().look(&planes(&[120; W * H], &chroma)).is_none());
        // A dark shirt under a lamp: most is dark, some is bright.
        let mut lamp = [40; W * H];
        lamp.iter_mut().step_by(3).for_each(|y| *y = 220);
        assert!(LowLight::default().look(&planes(&lamp, &chroma)).is_none());
    }

    #[test]
    fn black_and_white_stay_and_nothing_turns_around() {
        let curve = Curve::new(MOST);
        assert_eq!((curve.luma[16], curve.luma[235]), (16, 235));
        assert!(curve.luma.is_sorted());
    }

    #[test]
    fn it_does_not_jump() {
        let chroma = [128; W * H / 2];
        let mut eye = LowLight::default();
        assert!(eye.look(&planes(&[120; W * H], &chroma)).is_none());
        eye.look(&planes(&[40; W * H], &chroma));
        assert!(eye.gain.unwrap() < 1.5);
    }
}
