//! A LiveKit server for one run, which can only be reached through the relay.
//!
//! WebRTC looks for the shortest way, and on one machine that is around the relay: the server
//! would answer the clients' own addresses. So it runs in macOS's sandbox, where it may send
//! media to the relay's ports and nowhere else.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::process::{Child, Command};

pub const API_KEY: &str = "bench";
pub const API_SECRET: &str = "bench-secret-bench-secret-bench-secret";

/// The relay's ports on the server's side, one for each socket of a client.
pub fn relay_ports(udp: u16) -> std::ops::Range<u16> {
    udp + 10..udp + 74
}

pub struct Server {
    _process: Child,
    pub url: String,
    pub media: SocketAddr,
}

impl Server {
    /// With `repair`, lost packets are made again from extra ones, which LiveKit leaves off.
    pub async fn start(http: u16, udp: u16, repair: bool) -> Result<Self> {
        let lan = lan_address()?;
        // One UDP port, no TCP to fall back on: everything goes through the relay.
        let config = format!(
            "port: {http}\nbind_addresses: [\"127.0.0.1\"]\nkeys: {{{API_KEY}: {API_SECRET}}}\n\
             logging: {{level: warn}}\nrtc:\n  udp_port: {udp}\n  tcp_port: 0\n  \
             use_external_ip: false\n  node_ip: 127.0.0.1\n  use_ice_lite: true\n  \
             ips: {{includes: [\"{lan}/32\"]}}\n  \
             stun_servers: [\"127.0.0.1:9\"]\n  \
             flexfec: {{upstream_enabled: {repair}, downstream_enabled: {repair}}}\n"
        );
        let relay: String =
            relay_ports(udp).map(|port| format!("(remote udp \"*:{port}\")")).collect();
        let sandbox = format!(
            "(version 1)(allow default)(deny network-outbound (remote udp \"*:*\"))\
             (allow network-outbound {relay})"
        );
        let process = Command::new("sandbox-exec")
            .args(["-p", &sandbox, "livekit-server", "--config-body", &config])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("starting livekit-server (brew install livekit)")?;
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(("127.0.0.1", http)).await.is_ok() {
                return Ok(Self {
                    _process: process,
                    url: format!("ws://127.0.0.1:{http}"),
                    media: SocketAddr::new(lan, udp),
                });
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        bail!("livekit-server did not start on port {http}")
    }
}

/// The address this machine would reach the internet from. Nothing is sent.
fn lan_address() -> Result<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect("192.0.2.1:9").context("this machine has no network")?;
    Ok(socket.local_addr()?.ip())
}
