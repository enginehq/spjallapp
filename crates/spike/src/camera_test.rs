//! The same scene with each way of using the camera, to see which is best in a dark room.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use spjallapp_call::low_light::Planes;
use spjallapp_call::mac::{Camera, CameraOptions, Picture};
use spjallapp_call::{VideoFeed, VideoKind};

/// Long enough for the camera to get used to the light.
const EACH: Duration = Duration::from_millis(2500);

pub fn run(folder: &Path) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    // A feed starts a task of its own.
    let runtime = tokio::runtime::Runtime::new()?;
    let _inside = runtime.enter();
    let options = |size, slowest, brighten| CameraOptions { size, slowest, brighten };
    let ways = [
        ("wide-30", options(None, 30, false)),
        ("wide-15", options(None, 15, false)),
        ("tall-30", options(Some((1760, 1328)), 30, false)),
        ("tall-15", options(Some((1760, 1328)), 15, false)),
        ("as-in-a-call", CameraOptions::default()),
    ];
    for (name, options) in ways {
        if let Err(e) = take(&folder.join(format!("{name}.bmp")), name, options) {
            println!("{name}: {e:#}");
        }
    }
    Ok(())
}

fn take(path: &Path, name: &str, options: CameraOptions) -> Result<()> {
    let camera = Camera::main(options)?;
    let feed = Arc::new(VideoFeed::new(camera.width, camera.height, VideoKind::Camera));
    let seen = Arc::new(Mutex::new(Seen::default()));
    let capture = camera.capture(feed, {
        let seen = seen.clone();
        Some(Arc::new(move |picture| {
            seen.lock().unwrap().add(picture);
        }))
    })?;
    std::thread::sleep(EACH);
    drop(capture);
    println!("{name}: {}, {}", camera.name, seen.lock().unwrap().save(path)?);
    Ok(())
}

#[derive(Default)]
struct Seen {
    times: Vec<Instant>,
    /// The last three: the camera has only so many pictures to lend.
    last: VecDeque<Picture>,
}

impl Seen {
    fn add(&mut self, picture: &Picture) {
        self.times.push(Instant::now());
        self.last.push_back(picture.clone());
        if self.last.len() > 3 {
            self.last.pop_front();
        }
    }

    /// Writes the sharpest of the last few, as a blink or a nod is nobody's fault.
    fn save(&self, path: &Path) -> Result<String> {
        // Of the last second; before that the camera gets used to the light.
        let end = *self.times.last().context("the camera gave no pictures")?;
        let fps = self.times.iter().filter(|t| end - **t < Duration::from_secs(1)).count();
        let of = |p: &Picture| p.with_planes(detail).unwrap_or_default();
        let best = self.last.iter().max_by(|a, b| of(a).1.total_cmp(&of(b).1)).context("none")?;
        let ((light, sharp), (w, h)) = (of(best), best.size());
        std::fs::write(path, best.with_planes(bmp).context("the picture cannot be read")?)?;
        Ok(format!("{w}x{h}, {fps} fps, light {light:.0}, detail {sharp:.2}"))
    }
}

/// The mean luma of the middle, and how much neighbours four apart differ there for that light.
fn detail(p: &Planes) -> (f64, f64) {
    let (mut sum, mut edges, mut count) = (0u64, 0u64, 0u64);
    for y in p.height / 5..p.height * 4 / 5 {
        let row = &p.luma[y * p.luma_stride..][..p.width];
        for x in p.width * 3 / 10..p.width * 7 / 10 {
            sum += u64::from(row[x]);
            edges += u64::from(row[x].abs_diff(row[x + 4]));
            count += 1;
        }
    }
    let light = sum as f64 / count as f64 - 16.0;
    (light, edges as f64 / count as f64 / light.max(1.0) * 100.0)
}

fn bmp(p: &Planes) -> Vec<u8> {
    let row = (p.width * 3).next_multiple_of(4);
    let size = 54 + row * p.height;
    let mut out = b"BM".to_vec();
    for n in [size, 0, 54, 40, p.width, p.height] {
        out.extend((n as u32).to_le_bytes());
    }
    out.extend([1, 0, 24, 0]);
    out.resize(size, 0);
    for y in 0..p.height {
        let to = &mut out[54 + (p.height - 1 - y) * row..][..p.width * 3];
        for x in 0..p.width {
            let luma = (f32::from(p.luma[y * p.luma_stride + x]) - 16.0) * 255.0 / 219.0;
            let at = y / 2 * p.chroma_stride + x / 2 * 2;
            let color = |i: usize| (f32::from(p.chroma[i]) - 128.0) * 255.0 / 224.0;
            let (b, r) = (luma + 1.8556 * color(at), luma + 1.5748 * color(at + 1));
            let g = (luma - 0.2126 * r - 0.0722 * b) / 0.7152;
            to[x * 3..x * 3 + 3].copy_from_slice(&[b as u8, g as u8, r as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use spjallapp_call::mac::PicturePool;

    /// Everything but the camera itself.
    #[test]
    fn a_picture_is_saved_as_it_was() {
        let (w, h) = (1760, 1328);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _inside = runtime.enter();
        VideoFeed::new(w as u32, h as u32, VideoKind::Camera);

        let pool = PicturePool::new(w, h).unwrap();
        // Grey above, red below.
        let luma: Vec<u8> =
            (0..h).flat_map(|y| vec![if y < h / 2 { 126 } else { 63 }; w]).collect();
        let chroma: Vec<u8> = (0..h / 2)
            .flat_map(|y| if y < h / 4 { [128, 128] } else { [102, 240] }.repeat(w / 2))
            .collect();
        let mut seen = Seen::default();
        for _ in 0..5 {
            seen.add(&pool.picture(&luma, &chroma).unwrap());
        }
        let path = std::env::temp_dir().join(format!("spjallapp-{}.bmp", std::process::id()));
        let said = seen.save(&path).unwrap();
        let bmp = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(said.starts_with("1760x1328, 5 fps"), "{said}");
        // Rows go from the bottom up, and colours are blue, green, red.
        assert!(bmp[54] < 5 && bmp[55] < 5 && bmp[56] > 250, "{:?}", &bmp[54..57]);
        assert_eq!(bmp[bmp.len() - 3..], [128, 128, 128]);
    }
}
