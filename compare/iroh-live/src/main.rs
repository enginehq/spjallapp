//! The same made-up screen over the same made-up bad network as `spjallapp-bench`, but straight from
//! one to the other with iroh-live (QUIC with BBR3) in place of LiveKit (WebRTC).
//!
//! No outside server is used: no relay, no address lookup, everything on 127.0.0.1.

#[path = "../../../crates/bench/src/net.rs"]
#[allow(dead_code)]
mod net;
#[path = "../../../crates/call/src/test_screen.rs"]
mod test_screen;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, ValueEnum};
use iroh::address_lookup::MemoryLookup;
use iroh::protocol::Router;
use iroh::{Endpoint, EndpointAddr, RelayMode};
use iroh_live::media::video::{Frame, FrameRate, Size, Surface};
use iroh_live::media::{
    LocalBroadcast,
    Delay, IMMEDIATE_LATENCY, PlayerConfig, SubscriptionExt, VideoEncoding, VideoFormat, VideoRendition,
    VideoSource,
};
use iroh_live::{Node, layout::LiveLayout};
use iroh_live_node::Congestion;
use moq_video::frame::I420;

use net::{Line, Net};
use test_screen::Screen;

const W: usize = 1920;
const H: usize = 1080;
const FPS: u32 = 60;
const FRAME_US: u64 = 1_000_000 / FPS as u64;
/// The frame's number is written in its corner as black and white squares.
const BITS: usize = 20;
const SQUARE: usize = 16;

#[derive(Clone, Copy, ValueEnum, Debug, PartialEq)]
enum Network {
    Good,
    /// 3% lost and 80 ms there and back.
    Bad,
    /// 20, then 4, then 15 Mbit/s.
    Squeeze,
}

#[derive(Parser)]
struct Args {
    #[arg(long, value_enum, default_value = "good")]
    net: Network,
    /// BBR3, CUBIC or NewReno.
    #[arg(long, default_value = "BBR3")]
    congestion: String,
    #[arg(long, default_value_t = 16)]
    secs: u64,
    #[arg(long)]
    h264: bool,
    /// How much a bad line loses, in percent.
    #[arg(long, default_value_t = 3.0)]
    loss: f64,
    /// The player skips what is later than this.
    #[arg(long, default_value_t = 150)]
    patience_ms: u64,
    /// Between whole pictures. After a skip nothing is seen until the next one.
    #[arg(long, default_value_t = 2000)]
    whole_every_ms: u64,
    #[arg(long, default_value_t = 17900)]
    port: u16,
}

struct Seen {
    id: u32,
    at: Instant,
    late_ms: f64,
    sharp: Option<f64>,
}

async fn endpoint(port: u16, congestion: Congestion, known: MemoryLookup) -> Result<Endpoint> {
    Endpoint::builder(iroh_live_node::MinimalPreset)
        .relay_mode(RelayMode::Disabled)
        .address_lookup(known)
        .transport_config(congestion.transport_config())
        .clear_ip_transports()
        .bind_addr(format!("127.0.0.1:{port}"))
        .map_err(|e| anyhow!("{e}"))?
        .bind()
        .await
        .map_err(|e| anyhow!("{e}"))
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let congestion: Congestion =
        args.congestion.parse().map_err(|e| anyhow!("{}: {e}", args.congestion))?;
    let (relay, publisher_at) = (args.port, args.port + 1);
    let net = Net::start(
        ([127, 0, 0, 1], relay).into(),
        ([127, 0, 0, 1], publisher_at).into(),
        args.port + 10..args.port + 60,
    )
    .await?;

    let publisher =
        Node::new(endpoint(publisher_at, congestion, MemoryLookup::new()).await?, LiveLayout::default().config());
    let router = Router::builder(publisher.endpoint().clone());
    let _router = publisher.mount(router).spawn();
    let broadcast: LocalBroadcast = LiveLayout::default().publish(&publisher, "bench").map_err(|e| anyhow!("{e}"))?;
    let (frames, source) = VideoSource::push(VideoFormat {
        size: Size::new(W as u32, H as u32),
        rate: FrameRate::new(FPS, 1).context("the rate")?,
    });
    let mut rendition = VideoRendition::new("video");
    rendition.config.codec = match args.h264 {
        true => moq_video::encode::Codec::H264,
        false => moq_video::encode::Codec::H265,
    };
    rendition.config.backend = moq_video::encode::Backend::Hardware;
    // As the tuned LiveKit profile.
    rendition.config.bitrate = Some(moq_net::bandwidth::Rate::from_kbps(12_000));
    rendition.config.join = Duration::from_millis(args.whole_every_ms);
    broadcast.set_video(source, VideoEncoding::single(rendition)).map_err(|e| anyhow!("{e}"))?;

    let screen = Arc::new(Screen::new(W, H));
    let running = Arc::new(AtomicBool::new(true));
    let made = Arc::new(Mutex::new(HashMap::<u32, Instant>::new()));
    std::thread::spawn({
        let (screen, running, made) = (screen.clone(), running.clone(), made.clone());
        move || {
            screen.play(FPS, &running, |id, luma, chroma| {
                let mut data = luma.to_vec();
                for bit in 0..BITS {
                    let ink = if id >> bit & 1 == 1 { 235 } else { 16 };
                    for y in 0..SQUARE {
                        data[y * W + bit * SQUARE..][..SQUARE].fill(ink);
                    }
                }
                data.extend(chroma.iter().step_by(2));
                data.extend(chroma.iter().skip(1).step_by(2));
                let image = I420::new(Size::new(W as u32, H as u32), data).expect("a picture");
                let at = moq_net::Timestamp::from_micros(u64::from(id) * FRAME_US).expect("a time");
                made.lock().unwrap().insert(id, Instant::now());
                let _ = frames.push(Frame::new(at, Surface::I420(image)));
            })
        }
    });

    // The only address the watcher is told of is the relay's.
    let known = MemoryLookup::new();
    known.add_endpoint_info(
        EndpointAddr::new(publisher.id()).with_ip_addr(([127, 0, 0, 1], relay).into()),
    );
    let subscriber =
        Node::new(endpoint(args.port + 2, congestion, known).await?, LiveLayout::default().config());
    let ticket = LiveLayout::default().ticket(publisher.id(), "bench").map_err(|e| anyhow!("{e}"))?;
    let subscription = subscriber.subscribe_ticket(&ticket).await.map_err(|e| anyhow!("{e}"))?;
    let player = subscription
        .remote_broadcast()
        .play(PlayerConfig::default().with_latency(Delay {
            max: Some(Duration::from_millis(args.patience_ms)),
            ..IMMEDIATE_LATENCY
        }))
        .map_err(|e| anyhow!("{e}"))?;
    let mut video = player.video_frames();

    let seen = Arc::new(Mutex::new(Vec::<Seen>::new()));
    tokio::spawn({
        let (seen, screen) = (seen.clone(), screen.clone());
        async move {
            // The publisher moves all times by one amount, which the first frame's number tells.
            let mut moved: Option<i64> = None;
            while let Some(frame) = video.next().await {
                let at = Instant::now();
                let time = frame.timestamp.as_micros().unwrap_or_default() as i64;
                let from_time = moved.map(|m| ((time - m) as f64 / FRAME_US as f64).round() as u32);
                let read = match from_time {
                    Some(id) if id % 15 != 0 => None,
                    _ => frame.surface.to_i420().ok().map(|p| p.into_owned().into_data()),
                };
                let mut sharp = None;
                let mut id = from_time.unwrap_or_default();
                if let Some(mut luma) = read {
                    let square = |bit: usize| luma[SQUARE / 2 * W + bit * SQUARE + SQUARE / 2];
                    id = (0..BITS).map(|bit| u32::from(square(bit) > 128) << bit).sum();
                    if from_time.is_some_and(|t| t != id) {
                        eprintln!("frame {id} came with the time of {from_time:?}");
                    }
                    moved = Some(time - i64::from(id) * FRAME_US as i64);
                    let best = [false, true].map(|full| {
                        // The squares are not the screen's.
                        let want = screen.frame(id).0;
                        for y in 0..SQUARE {
                            let row = y * W..y * W + BITS * SQUARE;
                            for (to, from) in luma[row.clone()].iter_mut().zip(&want[row]) {
                                let wide = (f64::from(*from) - 16.0) * 255.0 / 219.0;
                                *to = if full { wide.round() as u8 } else { *from };
                            }
                        }
                        screen.sharpness(id, &luma, W, full)
                    });
                    sharp = Some(best[0].max(best[1]));
                }
                let Some(handed) = made.lock().unwrap().get(&id).copied() else { continue };
                let late_ms = (at - handed).as_secs_f64() * 1000.0;
                seen.lock().unwrap().push(Seen { id, at, late_ms, sharp });
            }
        }
    });

    tokio::time::sleep(Duration::from_secs(5)).await;
    let bytes = |dir: usize| net.counts[0][dir].bytes.load(Relaxed);
    let (start, before, cpu) = (Instant::now(), bytes(1), cpu_seconds());
    let whole = Duration::from_secs(args.secs);
    while start.elapsed() < whole {
        let third = (start.elapsed().as_secs_f64() / whole.as_secs_f64() * 3.0).min(2.0) as usize;
        let line = match args.net {
            Network::Good => Line::GOOD,
            Network::Bad => Line { delay: Duration::from_millis(40), loss: args.loss / 100.0, rate: 0 },
            Network::Squeeze => Line {
                delay: Duration::from_millis(10),
                loss: 0.0,
                rate: [20_000_000, 4_000_000, 15_000_000][third],
            },
        };
        net.set(line, Line::GOOD);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let took = start.elapsed().as_secs_f64();
    let cpu = (cpu_seconds() - cpu) / took * 100.0;
    let down = bytes(1) - before;
    running.store(false, Relaxed);

    let seen = seen.lock().unwrap();
    let seen: Vec<&Seen> = seen.iter().filter(|s| s.at >= start).collect();
    println!("iroh {congestion} {:?} {}% patience {} whole every {} ms {}", args.net, args.loss, args.patience_ms, args.whole_every_ms, if args.h264 { "H264" } else { "H265" });
    if seen.is_empty() {
        bail!("nothing was seen; {down} bytes came");
    }
    // An encoded second of this screen is far above this; less means that it went another way.
    if down < 50_000 * args.secs {
        bail!("only {down} bytes went through the relay: these numbers mean nothing");
    }
    let mut late: Vec<f64> = seen.iter().map(|s| s.late_ms).collect();
    late.sort_by(f64::total_cmp);
    let mut gaps: Vec<f64> =
        seen.windows(2).map(|w| (w[1].at - w[0].at).as_secs_f64() * 1000.0).collect();
    // It may have stopped for good.
    gaps.extend(seen.last().map(|s| (start + whole).saturating_duration_since(s.at).as_secs_f64() * 1000.0));
    gaps.sort_by(f64::total_cmp);
    let frozen: f64 = gaps.iter().filter(|g| **g > 200.0).sum();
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
        "  {:.1} fps; late p50 {:.0} p95 {:.0} p99 {:.0} ms; longest gap {:.0} ms, frozen {:.1} s",
        seen.len() as f64 / took,
        at(&late, 0.5), at(&late, 0.95), at(&late, 0.99),
        gaps.last().copied().unwrap_or(f64::NAN),
        frozen / 1000.0,
    );
    println!("  sharpness {:.1} dB still, {:.1} dB scrolling", sharp(false), sharp(true));
    println!("  {:.1} Mbit/s, this process {cpu:.0}% CPU (both ends)", down as f64 * 8.0 / took / 1e6);
    std::process::exit(0);
}

fn at(sorted: &[f64], share: f64) -> f64 {
    let last = sorted.len().saturating_sub(1);
    sorted.get((last as f64 * share).round() as usize).copied().unwrap_or(f64::NAN)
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
