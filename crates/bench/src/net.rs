//! A made-up bad network: a UDP relay between the clients and the server that delays, loses and
//! squeezes packets.
//!
//! The server listens on this machine's LAN address and tells clients it is on 127.0.0.1, at the
//! same port. The relay is what is there.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::net::SocketAddr;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

/// One person's line to the server, the same in both directions.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    /// One way.
    pub delay: Duration,
    /// Of 1.
    pub loss: f64,
    /// Bits a second; 0 is no limit.
    pub rate: u64,
}

impl Line {
    pub const GOOD: Self = Self { delay: Duration::from_millis(1), loss: 0.0, rate: 0 };
}

/// How long a packet may wait behind others on a squeezed line before it is dropped.
const QUEUE: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Counts {
    pub bytes: AtomicU64,
    pub packets: AtomicU64,
    pub lost: AtomicU64,
    pub squeezed: AtomicU64,
}

pub struct Net {
    lines: Mutex<[Line; 2]>,
    /// The ports left to talk to the server from.
    ports: Mutex<Range<u16>>,
    /// Whose connections new ones are: the sender joins first, then the receiver.
    receiver_joining: AtomicBool,
    /// Whose each connection is, by its ICE user name. A connection may move to a new socket at
    /// any time, so when a socket appeared says nothing.
    whose: Mutex<HashMap<Vec<u8>, usize>>,
    /// By line, then to the server or from it.
    pub counts: [[Counts; 2]; 2],
}

impl Net {
    pub fn set(&self, sender: Line, receiver: Line) {
        *self.lines.lock().unwrap() = [sender, receiver];
    }

    pub fn receiver_joins_now(&self) {
        self.receiver_joining.store(true, Relaxed);
    }

    pub async fn start(
        listen: SocketAddr,
        server: SocketAddr,
        ports: Range<u16>,
    ) -> Result<Arc<Self>> {
        let net = Arc::new(Self {
            lines: Mutex::new([Line::GOOD; 2]),
            ports: Mutex::new(ports),
            receiver_joining: AtomicBool::new(false),
            whose: Mutex::default(),
            counts: Default::default(),
        });
        let front = Arc::new(UdpSocket::bind(listen).await.context("the relay's port")?);
        let relay = net.clone();
        tokio::spawn(async move {
            let mut flows: HashMap<SocketAddr, mpsc::UnboundedSender<Vec<u8>>> = HashMap::new();
            let mut buf = vec![0; 65536];
            loop {
                let Ok((n, from)) = front.recv_from(&mut buf).await else { continue };
                if let Entry::Vacant(flow) = flows.entry(from) {
                    let now = usize::from(relay.receiver_joining.load(Relaxed));
                    let who = match ice_user(&buf[..n]) {
                        Some(user) => {
                            *relay.whose.lock().unwrap().entry(user.to_vec()).or_insert(now)
                        }
                        None => now,
                    };
                    match relay.clone().flow(who, from, front.clone(), server).await {
                        Ok(up) => {
                            flow.insert(up);
                        }
                        Err(e) => {
                            log::error!("relay: {e:#}");
                            continue;
                        }
                    }
                }
                let _ = flows[&from].send(buf[..n].to_vec());
            }
        });
        Ok(net)
    }

    /// Everything one client socket sends and gets.
    async fn flow(
        self: Arc<Self>,
        who: usize,
        client: SocketAddr,
        front: Arc<UdpSocket>,
        server: SocketAddr,
    ) -> Result<mpsc::UnboundedSender<Vec<u8>>> {
        let port = self.ports.lock().unwrap().next().context("no ports left")?;
        let back = Arc::new(UdpSocket::bind((server.ip(), port)).await?);
        back.connect(server).await?;
        let up = self.clone().pipe(who, 0, Out::Server(back.clone()));
        let down = self.pipe(who, 1, Out::Client(front, client));
        tokio::spawn(async move {
            let mut buf = vec![0; 65536];
            while let Ok(n) = back.recv(&mut buf).await {
                if down.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        Ok(up)
    }

    /// One direction of a line. Packets keep their order.
    fn pipe(self: Arc<Self>, who: usize, dir: usize, out: Out) -> mpsc::UnboundedSender<Vec<u8>> {
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (late_tx, mut late_rx) = mpsc::unbounded_channel::<(Instant, Vec<u8>)>();
        tokio::spawn(async move {
            let mut dice = Dice(0x9E37_79B9 ^ ((who as u64) << 8 | dir as u64));
            let mut free_at = Instant::now();
            while let Some(packet) = rx.recv().await {
                let line = self.lines.lock().unwrap()[who];
                let counts = &self.counts[who][dir];
                counts.packets.fetch_add(1, Relaxed);
                counts.bytes.fetch_add(packet.len() as u64, Relaxed);
                if dice.roll() < line.loss {
                    counts.lost.fetch_add(1, Relaxed);
                    continue;
                }
                let now = Instant::now();
                let mut sent = now;
                if line.rate > 0 {
                    let start = free_at.max(now);
                    if start - now > QUEUE {
                        counts.squeezed.fetch_add(1, Relaxed);
                        continue;
                    }
                    // 28 bytes of IP and UDP header.
                    let bits = (packet.len() as u64 + 28) * 8;
                    free_at = start + Duration::from_nanos(bits * 1_000_000_000 / line.rate);
                    sent = free_at;
                }
                let _ = late_tx.send((sent + line.delay, packet));
            }
        });
        tokio::spawn(async move {
            while let Some((due, packet)) = late_rx.recv().await {
                if due > Instant::now() {
                    tokio::time::sleep_until(due.into()).await;
                }
                let _ = match &out {
                    Out::Server(s) => s.send(&packet).await,
                    Out::Client(s, to) => s.send_to(&packet, to).await,
                };
            }
        });
        tx
    }
}

/// The user name in a STUN binding request, which is what a new WebRTC socket sends first
/// (RFC 8489 §5 and §14.3).
fn ice_user(packet: &[u8]) -> Option<&[u8]> {
    if packet.get(..2)? != [0, 1] || packet.get(4..8)? != [0x21, 0x12, 0xA4, 0x42] {
        return None;
    }
    let mut rest = packet.get(20..)?;
    while let [k0, k1, n0, n1, after @ ..] = rest {
        let len = usize::from(u16::from_be_bytes([*n0, *n1]));
        if [*k0, *k1] == [0, 6] {
            return after.get(..len);
        }
        rest = after.get(len.next_multiple_of(4)..)?;
    }
    None
}

enum Out {
    Server(Arc<UdpSocket>),
    Client(Arc<UdpSocket>, SocketAddr),
}

/// xorshift: the same losses each run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn relay(line: Line, ports: Range<u16>) -> (Arc<Net>, UdpSocket, UdpSocket) {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let probe = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let listen = probe.local_addr().unwrap();
        drop(probe);
        let net = Net::start(listen, server.local_addr().unwrap(), ports).await.unwrap();
        net.set(line, line);
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client.connect(listen).await.unwrap();
        (net, client, server)
    }

    #[test]
    fn finds_the_ice_user() {
        let mut p = vec![0, 1, 0, 20, 0x21, 0x12, 0xA4, 0x42];
        p.extend([9; 12]);
        // Three bytes of something else, padded to four, then the name.
        p.extend([0x80, 0x22, 0, 3, 1, 2, 3, 0]);
        p.extend([0, 6, 0, 5, b'a', b'b', b':', b'c', b'd', 0, 0, 0]);
        assert_eq!(ice_user(&p), Some(&b"ab:cd"[..]));
        assert_eq!(ice_user(&p[..30]), None, "cut short");
        assert_eq!(ice_user(&[0x80; 40]), None, "not STUN");
    }

    #[tokio::test]
    async fn delays_both_ways() {
        let line = Line { delay: Duration::from_millis(30), ..Line::GOOD };
        let (_net, client, server) = relay(line, 18200..18210).await;
        let mut buf = [0; 16];
        let start = Instant::now();
        client.send(b"ping").await.unwrap();
        let (n, from) = server.recv_from(&mut buf).await.unwrap();
        server.send_to(&buf[..n], from).await.unwrap();
        client.recv(&mut buf).await.unwrap();
        let took = start.elapsed().as_millis();
        assert!((60..90).contains(&took), "{took} ms");
    }

    #[tokio::test]
    async fn loses_about_what_it_is_told() {
        let line = Line { loss: 0.1, delay: Duration::ZERO, rate: 0 };
        let (net, client, _server) = relay(line, 18210..18220).await;
        for i in 0..2000 {
            client.send(b"x").await.unwrap();
            if i % 50 == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (got, lost) =
            (net.counts[0][0].packets.load(Relaxed), net.counts[0][0].lost.load(Relaxed));
        let share = lost as f64 / got as f64;
        assert!(got > 1500 && (0.07..0.13).contains(&share), "{lost} of {got}");
    }
}
