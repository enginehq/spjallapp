//! A tone and a page of code that scrolls, in place of the microphone, the camera and the screen:
//! for tests, and for trying a call without being heard or seen.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::Result;
use spjallapp_call::test_screen::Screen;
use spjallapp_call::webrtc::audio_frame::AudioFrame;
use spjallapp_call::webrtc::audio_source::native::NativeAudioSource;
use spjallapp_call::webrtc::audio_source::{AudioSourceOptions, RtcAudioSource};
use spjallapp_call::webrtc::video_frame::I420Buffer;
use spjallapp_call::{VideoFeed, VideoKind, now_us};

use crate::{Captured, Chosen, Device, Found, Media, Sound};

/// There are two of each. The pictures of the second camera are negatives.
#[derive(Default)]
pub struct MadeUp {
    chosen: Mutex<Chosen>,
}

const OTHER: &str = "2";

const SIZE: (usize, usize) = (1280, 720);

struct Until(Arc<AtomicBool>);

impl Drop for Until {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl Media for MadeUp {
    fn sound(&self) -> Result<Sound> {
        const RATE: u32 = 48_000;
        let source = NativeAudioSource::new(AudioSourceOptions::default(), RATE, 1, 100);
        let running = Arc::new(AtomicBool::new(true));
        let (to, on) = (source.clone(), running.clone());
        tokio::spawn(async move {
            let turn = |i| (i as f32 / 480.0 * std::f32::consts::TAU * 4.0).sin();
            let tone: Vec<i16> = (0..480).map(|i| (turn(i) * 9000.0) as i16).collect();
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            while on.load(Ordering::Relaxed) {
                tick.tick().await;
                let frame = AudioFrame {
                    data: tone.as_slice().into(),
                    sample_rate: RATE,
                    num_channels: 1,
                    samples_per_channel: 480,
                };
                let _ = to.capture_frame(&frame).await;
            }
        });
        let source = RtcAudioSource::Native(source);
        Ok(Sound { source, missing: None, keep: Box::new(Until(running)) })
    }

    fn video(&self, kind: VideoKind) -> Result<Captured> {
        static SCREEN: OnceLock<Screen> = OnceLock::new();
        let (w, h) = SIZE;
        let camera = self.chosen.lock().unwrap().camera.clone();
        let negative = kind == VideoKind::Camera && camera.as_deref() == Some(OTHER);
        let feed = Arc::new(VideoFeed::new(w as u32, h as u32, kind));
        let running = Arc::new(AtomicBool::new(true));
        let (to, on) = (feed.clone(), running.clone());
        std::thread::spawn(move || {
            let screen = SCREEN.get_or_init(|| Screen::new(w, h));
            screen.play(15, &on, |id, luma, chroma| {
                // Not as NV12, which is what it is: that can be sent, but the wrapper around WebRTC
                // does not know it again when it is watched here, and ends the app.
                let mut picture = I420Buffer::new(w as u32, h as u32);
                let (to_luma, to_u, to_v) = picture.data_mut();
                to_luma.copy_from_slice(luma);
                if negative {
                    // Black at 16 and white at 235 change places.
                    to_luma.iter_mut().for_each(|luma| *luma = 251 - *luma);
                }
                for ((uv, u), v) in chroma.chunks_exact(2).zip(to_u).zip(to_v) {
                    (*u, *v) = (uv[0], uv[1]);
                }
                to.push_as(picture, now_us(), id);
            });
        });
        Ok(Captured::new(feed, Box::new(Until(running))))
    }

    fn found(&self) -> Found {
        let two = |what: &str| {
            let one = |id: &str, name: String| Device { id: id.into(), name: name.into() };
            vec![one("1", format!("Made-up {what}")), one(OTHER, format!("Other made-up {what}"))]
        };
        Found { microphones: two("microphone"), speakers: two("speaker"), cameras: two("camera") }
    }

    fn choose(&self, chosen: Chosen) {
        *self.chosen.lock().unwrap() = chosen;
    }
}
