//! Shares a made-up screen from one participant to another on this machine, over a made-up bad
//! network, and measures what arrives.
//!
//! Late is from when a frame was made to when the other side has it decoded. It leaves out
//! capturing before that, and drawing after.

mod net;
mod server;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use futures_util::StreamExt;
use livekit::options::VideoCodec;
use livekit::prelude::RemoteTrack;
use livekit::webrtc::audio_source::native::NativeAudioSource;
use livekit::webrtc::prelude::*;
use livekit::webrtc::stats::RtcStats;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use spjallapp_call::mac::{Picture, PicturePool};
use spjallapp_call::{Call, CallEvent, Join, Profile, VideoFeed, VideoKind, now_us};
use tokio::sync::mpsc::UnboundedReceiver;

use net::{Line, Net};
use spjallapp_call::test_screen::Screen;

#[derive(Clone, Copy, ValueEnum, Debug)]
enum Codec {
    /// LiveKit's defaults.
    Stock,
    H264,
    H265,
    /// Both in software, as on Windows.
    Av1,
    Vp9,
}

#[derive(Clone, Copy, ValueEnum, Debug, PartialEq)]
enum Network {
    /// 2 ms there and back.
    Good,
    /// The sender's line loses packets and takes 80 ms there and back.
    BadUp,
    /// The same, of the receiver's.
    BadDown,
    /// The sender's line has 20, then `--narrow`, then 15 Mbit/s.
    Squeeze,
    /// The same, of the receiver's.
    SqueezeDown,
}

impl Network {
    /// The sender's line and the receiver's, `at` of 1 through the run.
    fn lines(self, at: f64, loss: f64, narrow: f64) -> (Line, Line) {
        let bad = Line { delay: Duration::from_millis(40), loss: loss / 100.0, rate: 0 };
        match self {
            Self::Good => (Line::GOOD, Line::GOOD),
            Self::BadUp => (bad, Line::GOOD),
            Self::BadDown => (Line::GOOD, bad),
            Self::Squeeze | Self::SqueezeDown => {
                let rate =
                    [20_000_000, (narrow * 1e6) as u64, 15_000_000][(at * 3.0).min(2.0) as usize];
                let line = Line { delay: Duration::from_millis(10), loss: 0.0, rate };
                if self == Self::Squeeze { (line, Line::GOOD) } else { (Line::GOOD, line) }
            }
        }
    }
}

#[derive(Parser)]
struct Args {
    #[arg(long, value_enum, default_value = "h265")]
    codec: Codec,
    #[arg(long, value_enum, default_value = "good")]
    net: Network,
    /// Which call server is between them.
    #[arg(long, value_enum, default_value = "ours")]
    server: server::Which,
    /// How much a bad line loses, in percent.
    #[arg(long, default_value_t = 3.0)]
    loss: f64,
    /// The least that `squeeze` lets through, in Mbit/s.
    #[arg(long, default_value_t = 4.0)]
    narrow: f64,
    /// How long to measure, after the call has settled.
    #[arg(long, default_value_t = 16)]
    secs: u64,
    #[arg(long, default_value_t = 1920)]
    width: usize,
    #[arg(long, default_value_t = 1080)]
    height: usize,
    #[arg(long, default_value_t = 60)]
    fps: u32,
    /// Keep WebRTC's playback buffer in the tuned profiles too.
    #[arg(long)]
    buffered: bool,
    /// Tells of every second from the first picture, not only of the whole.
    #[arg(long)]
    trace: bool,
    /// Writes a piece of one scrolling frame here, as sent and as it arrived, side by side (PGM).
    #[arg(long)]
    save: Option<std::path::PathBuf>,
    /// Have the server repair lost packets (FlexFEC).
    #[arg(long)]
    repair: bool,
    /// The receiver has another key: nothing may be seen.
    #[arg(long)]
    wrong_key: bool,
    /// How many others are in the call as well and get everything, to see what the server does.
    #[arg(long, default_value_t = 0)]
    others: usize,
    #[arg(long, default_value_t = 17880)]
    port: u16,
}

#[derive(Clone, Copy)]
struct Seen {
    id: u32,
    at: Instant,
    late_ms: f64,
    sharp: Option<f64>,
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::init();
    let args = Args::parse();
    let profile = match args.codec {
        Codec::Stock => Profile::Stock,
        Codec::H264 => Profile::Tuned(VideoCodec::H264),
        Codec::H265 => Profile::Tuned(VideoCodec::H265),
        Codec::Av1 => Profile::Tuned(VideoCodec::AV1),
        Codec::Vp9 => Profile::Tuned(VideoCodec::VP9),
    };
    if profile != Profile::Stock && !args.buffered {
        livekit::webrtc::enable_zero_playout_delay().context("playback without a buffer")?;
    }

    let udp = args.port + 2;
    let server = server::Server::start(args.server, args.port, udp, args.repair).await?;
    let net =
        Net::start(([127, 0, 0, 1], udp).into(), server.media, server::relay_ports(udp)).await?;

    let join = |name: &str, key: &str| -> Result<Join> {
        let token =
            spjallapp_relay::permission(server::API_KEY, server::API_SECRET, "bench", name)?;
        Ok(Join { url: server.url.clone(), token, key: key.into() })
    };
    let key = "one key that both of them have";
    let (sender, _sender_events) = Call::join(join("sender", key)?).await?;

    let feed = VideoFeed::new(args.width as u32, args.height as u32, VideoKind::Screen);
    let sent = sender.send_video(&feed, VideoKind::Screen, profile).await?;
    voice(&sender).await?;
    let running = Arc::new(AtomicBool::new(true));
    let made = Arc::new(AtomicU32::new(0));
    let screen = Arc::new(Screen::new(args.width, args.height));
    let painter = std::thread::spawn({
        let (running, made, screen) = (running.clone(), made.clone(), screen.clone());
        move || {
            let pool = PicturePool::new(args.width, args.height).expect("a pool of pictures");
            screen.play(args.fps, &running, |id, luma, chroma| {
                let picture = pool.picture(luma, chroma).expect("a picture");
                feed.push_as(picture.to_native(), now_us(), id);
                made.store(id, Relaxed);
            });
        }
    });

    // Whoever's socket is new after this counts as the receiver's, so the sender's must be there.
    let sending = async {
        while net.counts[0][0].bytes.load(Relaxed) < 100_000 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), sending)
        .await
        .context("the sender's video did not reach the relay")?;
    net.receiver_joins_now();
    let theirs = if args.wrong_key { "a key that is not the same" } else { key };
    let (receiver, mut events) = Call::join(join("receiver", theirs)?).await?;
    let mut others = Vec::new();
    for number in 0..args.others {
        others.push(Call::join(join(&format!("other {number}"), key)?).await?);
    }
    let stages = args.trace.then(|| tokio::spawn(stages(sent.clone())));
    let video = remote_video(&mut events).await?;
    let (mut frames, track) = (NativeVideoStream::new(video.track.rtc_track()), video.track);

    let seen = Arc::new(Mutex::new(Vec::<Seen>::new()));
    let watcher = tokio::spawn({
        let (seen, screen, mut save) = (seen.clone(), screen.clone(), args.save.clone());
        async move {
            while let Some(frame) = frames.next().await {
                let (at, now) = (Instant::now(), now_us());
                let Some((id, made)) = frame
                    .frame_metadata
                    .as_ref()
                    .and_then(|m| Some((m.frame_id?, m.user_timestamp?)))
                else {
                    continue;
                };
                // Comparing every picture would take the time that is being measured.
                let sharp = (id % 15 == 0).then(|| sharpness(&screen, id, &frame.buffer)).flatten();
                if id > 600
                    && id % 240 == 200
                    && let Some(path) = save.take()
                {
                    side_by_side(&screen, id, &frame.buffer, &path);
                }
                let late_ms = now.saturating_sub(made) as f64 / 1000.0;
                seen.lock().unwrap().push(Seen { id, at, late_ms, sharp });
            }
        }
    });

    if args.wrong_key {
        tokio::time::sleep(Duration::from_secs(8)).await;
        let count = seen.lock().unwrap().len();
        let mut failed = false;
        while let Ok(event) = events.try_recv() {
            failed |= matches!(event, CallEvent::Encryption { ok: false, .. });
        }
        println!("wrong key: {count} frames seen, told that decryption fails: {failed}");
        let through = net.counts[1][1].bytes.load(Relaxed);
        println!("encrypted bytes that reached the receiver: {through}");
        running.store(false, Relaxed);
        if count > 0 || through < 100_000 {
            bail!("someone without the key saw the call, or nothing was sent at all");
        }
        return Ok(());
    }

    // The bandwidth estimate starts low; a call lives longer than that. The line is what it will be
    // from here on: if it became slower in one step, much would depend on whether the picture moved
    // in that moment, which is not the same for both servers.
    let (sender_line, receiver_line) = args.net.lines(0.0, args.loss, args.narrow);
    net.set(sender_line, receiver_line);
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (sent_before, cpu_before) = (made.load(Relaxed), cpu_seconds());
    let down_before = net.counts[1][1].bytes.load(Relaxed);
    let up = || {
        let line = &net.counts[0][0];
        (line.bytes.load(Relaxed), line.packets.load(Relaxed), line.lost.load(Relaxed))
    };
    let up_before = up();
    let inbound_before = inbound(&track).await.unwrap_or_default();
    let heard_before = heard(&receiver).await.context("no voice arrives")?;
    let server_before = server.used()?;
    let start = Instant::now();
    let whole = Duration::from_secs(args.secs);
    while start.elapsed() < whole {
        let (a, b) = args.net.lines(
            start.elapsed().as_secs_f64() / whole.as_secs_f64(),
            args.loss,
            args.narrow,
        );
        net.set(a, b);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let took = start.elapsed().as_secs_f64();
    let cpu = (cpu_seconds() - cpu_before) / took * 100.0;
    let server_after = server.used()?;
    let heard_after = heard(&receiver).await.context("the voice is gone")?;
    let sent_after = made.load(Relaxed);
    let down = net.counts[1][1].bytes.load(Relaxed) - down_before;
    let encoder = outbound(&sent).await;
    let inbound = inbound(&track).await.unwrap_or_default();

    if let Some(stages) = stages {
        stages.abort();
        trace(&seen.lock().unwrap(), start);
    }
    let seen: Vec<Seen> = seen.lock().unwrap().iter().filter(|s| s.at >= start).copied().collect();
    let through = down as f64 / (inbound.bytes - inbound_before.bytes).max(1) as f64;
    if through < 0.95 {
        bail!(
            "only {:.0}% of the video went through the relay: these numbers mean nothing",
            through * 100.0
        );
    }
    let up = (up().0 - up_before.0, up().1 - up_before.1, up().2 - up_before.2);
    let lost = up.2 as f64 / up.1.max(1) as f64 * 100.0;
    let meant = args.net.lines(0.0, args.loss, args.narrow).0.loss * 100.0;
    if up.0 < down / (args.others as u64 + 1) / 2 || (lost - meant).abs() > 1.0 {
        bail!(
            "the sender's line took {} bytes and lost {lost:.1}%, not {meant}%: these numbers mean nothing",
            up.0
        );
    }
    report(&args, &seen, sent_before..sent_after, start, took);
    println!(
        "  sender's line lost {lost:.1}%; {:.1} Mbit/s, this process {cpu:.0}% CPU (both ends)",
        down as f64 * 8.0 / took / 1e6
    );
    let samples = heard_after.samples - heard_before.samples;
    println!(
        "  voice: {:.2}% of it was missing and made up, {:.0} ms late in the receiver",
        (heard_after.made_up - heard_before.made_up) as f64 / samples.max(1) as f64 * 100.0,
        (heard_after.waited - heard_before.waited)
            / (heard_after.played - heard_before.played).max(1) as f64
            * 1e3
    );
    println!(
        "  server {:?}: {:.1}% CPU, {:.0} MB",
        args.server,
        (server_after.0 - server_before.0) / took * 100.0,
        server_after.1
    );
    println!(
        "  encoder {encoder}, decoder {} ({}x{}), {} asked for a new picture",
        inbound.decoder,
        inbound.size.0,
        inbound.size.1,
        inbound.plis - inbound_before.plis
    );

    running.store(false, Relaxed);
    let _ = painter.join();
    for (other, _) in others {
        other.leave().await;
    }
    receiver.leave().await;
    sender.leave().await;
    watcher.abort();
    Ok(())
}

async fn remote_video(
    events: &mut UnboundedReceiver<CallEvent>,
) -> Result<spjallapp_call::RemoteVideo> {
    let wait = async {
        while let Some(event) = events.recv().await {
            if let CallEvent::Video(video) = event {
                return Ok(video);
            }
        }
        bail!("the call ended before any video")
    };
    tokio::time::timeout(Duration::from_secs(15), wait).await.context("no video after 15 s")?
}

/// Only of a picture at the size it was sent in: a smaller one has already lost its letters.
fn sharpness(screen: &Screen, id: u32, buffer: &BoxVideoBuffer) -> Option<f64> {
    if (buffer.width() as usize, buffer.height() as usize) != (screen.width, screen.height) {
        return Some(0.0);
    }
    if let Some(picture) = buffer.as_native().and_then(Picture::of) {
        let full = picture.is_full_range();
        return picture.with_luma(|luma, stride| screen.sharpness(id, luma, stride, full));
    }
    let i420 = buffer.to_i420();
    Some(screen.sharpness(id, i420.data().0, i420.strides().0 as usize, false))
}

fn side_by_side(screen: &Screen, id: u32, buffer: &BoxVideoBuffer, path: &std::path::Path) {
    let i420 = buffer.to_i420();
    let (got, stride) = (i420.data().0, i420.strides().0 as usize);
    let (w, h) = (480.min(screen.width), 270.min(screen.height));
    let mut out = format!("P5 {} {h} 255\n", w * 2).into_bytes();
    for y in 0..h {
        out.extend(&screen.frame(id).0[y * screen.width..][..w]);
        out.extend(&got[y * stride..][..w]);
    }
    if let Err(e) = std::fs::write(path, out) {
        log::error!("{}: {e}", path.display());
    }
}

/// How the sender's stages do, all the time.
async fn stages(sent: livekit::publication::LocalTrackPublication) {
    let start = Instant::now();
    loop {
        if let Some(track) = sent.track() {
            for stat in track.get_stats().await.unwrap_or_default() {
                if let RtcStats::CandidatePair(p) = &stat
                    && p.candidate_pair.nominated
                {
                    let estimate = p.candidate_pair.available_outgoing_bitrate / 1e6;
                    println!("  line is thought to carry {estimate:.1} Mbit/s");
                }
                let RtcStats::OutboundRtp(r) = stat else { continue };
                println!(
                    "  sender {:.1} s: encoded {}, {} of them whole, sent {}, encoding took {:.0} ms and waiting to be sent {:.0} ms in all, {} kB, {} packets again of {} asked for",
                    start.elapsed().as_secs_f64(),
                    r.outbound.frames_encoded,
                    r.outbound.key_frames_encoded,
                    r.outbound.frames_sent,
                    r.outbound.total_encode_time * 1e3,
                    r.outbound.total_packet_send_delay * 1e3,
                    r.sent.bytes_sent / 1000,
                    r.outbound.retransmitted_packets_sent,
                    r.outbound.nack_count,
                );
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn trace(seen: &[Seen], start: Instant) {
    let Some(first) = seen.first().map(|s| s.at) else { return };
    println!("  first picture {:.1} s before measuring", (start - first).as_secs_f64());
    for second in seen.chunk_by(|a, b| (a.at - first).as_secs() == (b.at - first).as_secs()) {
        let mut late: Vec<f64> = second.iter().map(|s| s.late_ms).collect();
        late.sort_by(f64::total_cmp);
        println!(
            "  {:>3} s: {:>3} pictures, late p50 {:>5.0} max {:>5.0} ms",
            (second[0].at - first).as_secs(),
            late.len(),
            at(&late, 0.5),
            at(&late, 1.0)
        );
    }
}

fn report(args: &Args, seen: &[Seen], sent: std::ops::Range<u32>, start: Instant, took: f64) {
    let mut late: Vec<f64> = seen.iter().map(|s| s.late_ms).collect();
    late.sort_by(f64::total_cmp);
    let mut gaps: Vec<f64> =
        seen.windows(2).map(|w| (w[1].at - w[0].at).as_secs_f64() * 1000.0).collect();
    // It may have stopped for good.
    let end = start + Duration::from_secs(args.secs);
    gaps.extend(seen.last().map(|s| end.saturating_duration_since(s.at).as_secs_f64() * 1000.0));
    gaps.sort_by(f64::total_cmp);
    let frozen: f64 = gaps.iter().filter(|g| **g > 200.0).sum();
    // Moving and still pictures apart: the encoder has time to polish a still one.
    let sharp = |scrolling: bool| {
        let mut all: Vec<f64> = seen
            .iter()
            .filter(|s| (s.id % 240 >= 120) == scrolling)
            .filter_map(|s| s.sharp)
            .collect();
        all.sort_by(f64::total_cmp);
        at(&all, 0.5)
    };
    println!(
        "{:?} {:?} {}% {}x{}@{}{}",
        args.codec,
        args.net,
        args.loss,
        args.width,
        args.height,
        args.fps,
        [(args.buffered, " buffered"), (args.repair, " repair")]
            .iter()
            .filter_map(|(on, name)| on.then_some(*name))
            .collect::<String>()
    );
    println!(
        "  {:.1} fps of {:.1} made; late p50 {:.0} p95 {:.0} p99 {:.0} ms; longest gap {:.0} ms, frozen {:.1} s",
        seen.len() as f64 / took,
        f64::from(sent.end - sent.start) / took,
        at(&late, 0.5),
        at(&late, 0.95),
        at(&late, 0.99),
        gaps.last().copied().unwrap_or(f64::NAN),
        frozen.abs() / 1000.0,
    );
    println!("  sharpness {:.1} dB still, {:.1} dB scrolling", sharp(false), sharp(true));
}

fn at(sorted: &[f64], share: f64) -> f64 {
    let last = sorted.len().saturating_sub(1);
    sorted.get((last as f64 * share).round() as usize).copied().unwrap_or(f64::NAN)
}

#[derive(Default)]
struct Inbound {
    bytes: u64,
    plis: u32,
    decoder: String,
    size: (u32, u32),
}

async fn inbound(track: &livekit::track::RemoteVideoTrack) -> Option<Inbound> {
    track.get_stats().await.ok()?.into_iter().find_map(|s| match s {
        RtcStats::InboundRtp(r) => Some(Inbound {
            bytes: r.inbound.bytes_received,
            plis: r.inbound.pli_count,
            decoder: r.inbound.decoder_implementation,
            size: (r.inbound.frame_width, r.inbound.frame_height),
        }),
        _ => None,
    })
}

/// A tone that comes and goes, as speech does, for as long as the program runs.
async fn voice(call: &Call) -> Result<()> {
    const RATE: u32 = 48_000;
    let source = NativeAudioSource::new(AudioSourceOptions::default(), RATE, 1, 100);
    call.send(&spjallapp_call::Track::microphone(RtcAudioSource::Native(source.clone()))).await?;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(10));
        for part in 0u32.. {
            tick.tick().await;
            let data: Vec<i16> = (0..RATE / 100)
                .map(|i| {
                    let at = f64::from((part % 1000) * (RATE / 100) + i) / f64::from(RATE);
                    let loud = 0.2 + 0.8 * (at * 3.0 * std::f64::consts::TAU).sin().abs();
                    ((at * 220.0 * std::f64::consts::TAU).sin() * loud * 9000.0) as i16
                })
                .collect();
            let frame = AudioFrame {
                data: data.into(),
                sample_rate: RATE,
                num_channels: 1,
                samples_per_channel: RATE / 100,
            };
            let _ = source.capture_frame(&frame).await;
        }
    });
    Ok(())
}

struct Heard {
    samples: u64,
    made_up: u64,
    /// In seconds, of all that were played.
    waited: f64,
    played: u64,
}

async fn heard(call: &Call) -> Option<Heard> {
    let people = call.room().remote_participants().into_values();
    let track =
        people.flat_map(|one| one.track_publications().into_values()).find_map(|one| match one
            .track()
        {
            Some(RemoteTrack::Audio(track)) => Some(track),
            _ => None,
        })?;
    track.get_stats().await.ok()?.into_iter().find_map(|one| match one {
        RtcStats::InboundRtp(one) => Some(Heard {
            samples: one.inbound.total_samples_received,
            made_up: one.inbound.concealed_samples - one.inbound.silent_concealed_samples,
            waited: one.inbound.jitter_buffer_delay,
            played: one.inbound.jitter_buffer_emitted_count,
        }),
        _ => None,
    })
}

async fn outbound(sent: &livekit::publication::LocalTrackPublication) -> String {
    let Some(track) = sent.track() else { return "none".into() };
    let stats = track.get_stats().await.unwrap_or_default();
    let each: Vec<String> = stats
        .into_iter()
        .filter_map(|s| match s {
            RtcStats::OutboundRtp(r) => Some(format!(
                "{} {}x{} {:.0} fps, wants {:.1} Mbit/s, QP {:.0}, held back by {:?}",
                r.outbound.encoder_implementation,
                r.outbound.frame_width,
                r.outbound.frame_height,
                r.outbound.frames_per_second,
                r.outbound.target_bitrate / 1e6,
                r.outbound.qp_sum as f64 / f64::from(r.outbound.frames_encoded.max(1)),
                r.outbound.quality_limitation_reason,
            )),
            _ => None,
        })
        .collect();
    each.join(" + ")
}

/// What this process has used of all cores.
fn cpu_seconds() -> f64 {
    // SAFETY: getrusage fills the struct it is given.
    let usage = unsafe {
        let mut usage = std::mem::zeroed::<libc::rusage>();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let of = |t: libc::timeval| t.tv_sec as f64 + f64::from(t.tv_usec) / 1e6;
    of(usage.ru_utime) + of(usage.ru_stime)
}
