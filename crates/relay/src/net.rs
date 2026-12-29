//! Voice and video on the network: one UDP port for everybody, and TCP for whoever is somewhere
//! that lets nothing else out. Finds out who a packet is from and hands it to their room.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use str0m::Candidate;
use str0m::net::TcpType;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

/// Somebody who is in a room, for as long as they are.
pub type PeerId = u64;

/// Larger than anything that WebRTC sends.
const PACKET: usize = 2048;
/// How many people may be at one address, or say so.
const AT_ONE_PLACE: usize = 4;
/// How long somebody who connects with TCP has for showing that they are in a call.
const PATIENCE: Duration = Duration::from_secs(10);
/// At 1200 bytes and 30 Mbit/s, what comes in 300 ms.
const WAITING: usize = 1024;

pub struct Arrived {
    pub peer: PeerId,
    pub path: Path,
    pub at: Instant,
    pub data: Vec<u8>,
}

/// Where somebody is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Path {
    pub tcp: bool,
    pub address: SocketAddr,
}

/// An address that everybody reaches this machine under. With a port when somebody before it gives
/// that to our own.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
pub enum Reached {
    Ip(IpAddr),
    Port(SocketAddr),
}

impl Reached {
    fn ip(&self) -> IpAddr {
        match self {
            Self::Ip(ip) => *ip,
            Self::Port(at) => at.ip(),
        }
    }
}

#[derive(Clone)]
struct Route {
    room: mpsc::Sender<Arrived>,
    peer: PeerId,
}

pub struct Net {
    sockets: Vec<UdpSocket>,
    /// Where others are told to send UDP to, and where to connect to with TCP.
    udp: Vec<SocketAddr>,
    tcp: Vec<SocketAddr>,
    /// By the name that their first packet has in it, which they were told over the web.
    names: RwLock<HashMap<String, Route>>,
    /// By where they were seen, once a packet from there was signed as it should be.
    /// Somebody can say that they are where somebody else is. Both get what comes from there then,
    /// and can only read what is theirs.
    paths: RwLock<HashMap<Path, Vec<Route>>>,
    lines: RwLock<HashMap<SocketAddr, mpsc::Sender<Vec<u8>>>>,
}

impl Net {
    /// `listen` is one address of each kind, `reached` how the outside gets to them.
    pub fn new(listen: &[SocketAddr], reached: &[Reached], tcp: Option<u16>) -> Result<Self> {
        ensure!(!listen.is_empty(), "the call server has no address to listen on");
        ensure!(!reached.is_empty(), "nobody is told the address of the call server");
        let sockets = listen.iter().map(|at| open(*at)).collect::<Result<Vec<_>>>()?;
        let mut udp = Vec::new();
        for reached in reached {
            let ip = reached.ip();
            let ours = sockets
                .iter()
                .filter_map(|socket| socket.local_addr().ok())
                .find(|at| at.is_ipv4() == ip.is_ipv4())
                .with_context(|| format!("{ip} is of a kind that it does not listen on"))?;
            udp.push(match reached {
                Reached::Ip(ip) => SocketAddr::new(*ip, ours.port()),
                Reached::Port(at) => *at,
            });
        }
        let tcp = tcp.map(|port| udp.iter().map(|at| SocketAddr::new(at.ip(), port)).collect());
        Ok(Self {
            sockets,
            udp,
            tcp: tcp.unwrap_or_default(),
            names: RwLock::default(),
            paths: RwLock::default(),
            lines: RwLock::default(),
        })
    }

    /// What everybody is told of how to reach this server.
    pub fn candidates(&self) -> Vec<Candidate> {
        let udp = self.udp.iter().filter_map(|at| Candidate::host(*at, "udp").ok());
        let tcp = self.tcp.iter().filter_map(|at| {
            Candidate::builder().tcp().host(*at).tcptype(TcpType::Passive).build().ok()
        });
        udp.chain(tcp).collect()
    }

    /// Which of our addresses somebody at `path` thinks they are talking to.
    pub fn ours(&self, path: Path) -> SocketAddr {
        let ours = if path.tcp { &self.tcp } else { &self.udp };
        let same = ours.iter().find(|at| at.is_ipv4() == path.address.is_ipv4());
        *same.or(ours.first()).unwrap_or(&self.udp[0])
    }

    pub fn name(&self, name: &str, room: &mpsc::Sender<Arrived>, peer: PeerId) {
        self.names.write().unwrap().insert(name.into(), Route { room: room.clone(), peer });
    }

    pub fn forget_name(&self, name: &str) {
        self.names.write().unwrap().remove(name);
    }

    pub fn path(&self, path: Path, room: &mpsc::Sender<Arrived>, peer: PeerId) {
        let there = |routes: &Vec<Route>| routes.iter().any(|route| route.peer == peer);
        if self.paths.read().unwrap().get(&path).is_some_and(there) {
            return;
        }
        let mut paths = self.paths.write().unwrap();
        let routes = paths.entry(path).or_default();
        if routes.len() >= AT_ONE_PLACE {
            routes.remove(0);
        }
        routes.push(Route { room: room.clone(), peer });
    }

    pub fn forget_path(&self, path: Path, peer: PeerId) {
        let mut paths = self.paths.write().unwrap();
        let Some(routes) = paths.get_mut(&path) else { return };
        routes.retain(|route| route.peer != peer);
        if routes.is_empty() {
            paths.remove(&path);
        }
    }

    pub fn send(&self, path: Path, data: &[u8]) {
        if path.tcp {
            let line = self.lines.read().unwrap().get(&path.address).cloned();
            if let Some(line) = line {
                // A line that is full loses packets, as any other.
                let _ = line.try_send(framed(data));
            }
            return;
        }
        let socket = self.sockets.iter().find(|socket| {
            socket.local_addr().is_ok_and(|at| at.is_ipv4() == path.address.is_ipv4())
        });
        if let Some(socket) = socket {
            // Nor does UDP promise anything.
            let _ = socket.try_send_to(data, path.address);
        }
    }

    pub async fn run(self: Arc<Self>) -> io::Result<()> {
        let mut all = tokio::task::JoinSet::new();
        for index in 0..self.sockets.len() {
            let net = self.clone();
            all.spawn(async move { net.listen(index).await });
        }
        all.join_next().await.map_or(Ok(()), |done| done.map_err(io::Error::other)?)
    }

    async fn listen(&self, index: usize) -> io::Result<()> {
        let mut buffer = [0; PACKET];
        loop {
            let (length, address) = match self.sockets[index].recv_from(&mut buffer).await {
                Ok(got) => got,
                // Told by some systems when somebody we sent to is no longer there.
                Err(error) if error.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(error) => {
                    log::error!("the port for calls: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            self.arrived(Path { tcp: false, address }, &buffer[..length]);
        }
    }

    fn arrived(&self, path: Path, data: &[u8]) {
        let at = Instant::now();
        let pass = |route: &Route| {
            // A room that is behind loses packets here instead of getting further behind.
            let _ = route.room.try_send(Arrived { peer: route.peer, path, at, data: data.into() });
        };
        match stun_name(data) {
            Some(name) => self.names.read().unwrap().get(name).into_iter().for_each(pass),
            None => self.paths.read().unwrap().get(&path).into_iter().flatten().for_each(pass),
        }
    }

    /// Voice and video over TCP (RFC 4571), from a connection that began like it.
    pub async fn serve_tcp<S>(&self, stream: S, address: SocketAddr)
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let path = Path { tcp: true, address };
        let (mut from, mut to) = tokio::io::split(stream);
        let first = tokio::time::timeout(PATIENCE, frame(&mut from)).await;
        let Ok(Ok(first)) = first else { return };
        // It says whose it is before anything is kept for it.
        let known =
            stun_name(&first).is_some_and(|name| self.names.read().unwrap().contains_key(name));
        if !known {
            return;
        }
        let (line, mut outgoing) = mpsc::channel::<Vec<u8>>(WAITING);
        self.lines.write().unwrap().insert(address, line);
        self.arrived(path, &first);
        let start = Instant::now();
        let reading = async {
            // Everybody says something every few seconds.
            while let Ok(Ok(data)) =
                tokio::time::timeout(Duration::from_secs(30), frame(&mut from)).await
            {
                // Not after whoever it was left, nor for somebody who only knows a name.
                let known = self.paths.read().unwrap().contains_key(&path);
                if !known && start.elapsed() > PATIENCE {
                    break;
                }
                self.arrived(path, &data);
            }
        };
        let writing = async {
            while let Some(data) = outgoing.recv().await {
                if to.write_all(&data).await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            () = reading => {}
            () = writing => {}
        }
        self.lines.write().unwrap().remove(&address);
    }
}

fn open(at: SocketAddr) -> Result<UdpSocket> {
    let kind = if at.is_ipv4() { socket2::Domain::IPV4 } else { socket2::Domain::IPV6 };
    let socket = socket2::Socket::new(kind, socket2::Type::DGRAM, None)?;
    if at.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    // What a few shared screens send at once. The system may give less.
    for size in [8 << 20, 4 << 20, 1 << 20] {
        if socket.set_recv_buffer_size(size).is_ok() {
            break;
        }
    }
    for size in [8 << 20, 4 << 20, 1 << 20] {
        if socket.set_send_buffer_size(size).is_ok() {
            break;
        }
    }
    socket.set_nonblocking(true)?;
    socket.bind(&at.into()).with_context(|| format!("listening for calls on {at}"))?;
    Ok(UdpSocket::from_std(socket.into())?)
}

fn framed(data: &[u8]) -> Vec<u8> {
    let mut framed = Vec::with_capacity(data.len() + 2);
    framed.extend((data.len() as u16).to_be_bytes());
    framed.extend(data);
    framed
}

async fn frame(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
    let length = from.read_u16().await? as usize;
    if length == 0 || length > PACKET {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; length];
    from.read_exact(&mut data).await?;
    Ok(data)
}

/// Whether somebody shows with it that they are where it comes from.
pub fn is_stun(data: &[u8]) -> bool {
    stun_name(data).is_some()
}

/// Of a STUN request, the part of its user name that we gave out.
fn stun_name(data: &[u8]) -> Option<&str> {
    const MAGIC: [u8; 4] = 0x2112_A442_u32.to_be_bytes();
    const USERNAME: u16 = 6;
    let head = data.get(..20)?;
    if head[0] >= 4 || head[4..8] != MAGIC {
        return None;
    }
    let mut rest = &data[20..];
    loop {
        let kind = u16::from_be_bytes([*rest.first()?, *rest.get(1)?]);
        let length = u16::from_be_bytes([*rest.get(2)?, *rest.get(3)?]) as usize;
        let value = rest.get(4..4 + length)?;
        if kind == USERNAME {
            return std::str::from_utf8(value).ok()?.split(':').next();
        }
        rest = rest.get(4 + length.next_multiple_of(4)..)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(attributes: &[(u16, &[u8])]) -> Vec<u8> {
        let mut data = vec![0, 1, 0, 0, 0x21, 0x12, 0xA4, 0x42];
        data.extend([7; 12]);
        for (kind, value) in attributes {
            data.extend(kind.to_be_bytes());
            data.extend((value.len() as u16).to_be_bytes());
            data.extend(*value);
            data.resize(data.len().next_multiple_of(4), 0);
        }
        data
    }

    #[tokio::test]
    async fn nobody_takes_the_place_of_somebody_else() {
        let ip = Reached::Ip([127, 0, 0, 1].into());
        let net = Net::new(&["127.0.0.1:0".parse().unwrap()], &[ip], None).unwrap();
        let path = Path { tcp: false, address: "198.51.100.1:5".parse().unwrap() };
        let (room, mut arrived) = mpsc::channel::<Arrived>(99);
        let mut who = || {
            net.arrived(path, &[0x80; 40]);
            std::iter::from_fn(|| arrived.try_recv().ok()).map(|one| one.peer).collect::<Vec<_>>()
        };
        net.path(path, &room, 1);
        net.path(path, &room, 2);
        net.path(path, &room, 1);
        assert_eq!(who(), [1, 2]);
        (3..20).for_each(|peer| net.path(path, &room, peer));
        assert_eq!(who().len(), AT_ONE_PLACE);
        // They say something every few seconds.
        net.path(path, &room, 1);
        assert!(who().contains(&1));
        (1..20).for_each(|peer| net.forget_path(path, peer));
        assert!(who().is_empty() && net.paths.read().unwrap().is_empty());
    }

    #[test]
    fn the_name_in_a_request_is_found() {
        assert_eq!(stun_name(&request(&[(6, b"ours:theirs")])), Some("ours"));
        assert_eq!(stun_name(&request(&[(0x24, &[1; 5]), (6, b"ours:t")])), Some("ours"));
        assert_eq!(stun_name(&request(&[(0x24, &[1; 4])])), None);
        assert_eq!(stun_name(&[0x80; 40]), None, "voice and video begin with something else");
        // Anything that anybody can send, cut off anywhere.
        let whole = request(&[(0x24, &[1; 5]), (6, b"ours:theirs")]);
        for length in 0..whole.len() - 1 {
            stun_name(&whole[..length]);
        }
        let mut lies = request(&[(6, b"ours:theirs")]);
        lies[23] = 200;
        assert_eq!(stun_name(&lies), None);
    }
}
