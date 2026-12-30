//! A call server for one run, ours or LiveKit's, which can only be reached through the relay.
//!
//! WebRTC looks for the shortest way, and on one machine that is around the relay: LiveKit's
//! server would answer the clients' own addresses. So it runs in macOS's sandbox, where it may
//! send media to the relay's ports and nowhere else. Ours only answers whoever calls it, at the
//! address that it told them, which is the relay's.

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

#[derive(Clone, Copy, clap::ValueEnum, Debug, PartialEq)]
pub enum Which {
    /// crates/relay, built with `cargo build --release -p spjallapp-relay`.
    Ours,
    Livekit,
}

pub struct Server {
    process: Child,
    pub url: String,
    pub media: SocketAddr,
}

impl Server {
    /// With `repair`, lost packets are made again from extra ones, which LiveKit leaves off.
    pub async fn start(which: Which, http: u16, udp: u16, repair: bool) -> Result<Self> {
        let lan = lan_address()?;
        let relay: String =
            relay_ports(udp).map(|port| format!("(remote udp \"*:{port}\")")).collect();
        let sandbox = format!(
            "(version 1)(allow default)(deny network-outbound (remote udp \"*:*\"))\
             (allow network-outbound {relay})"
        );
        let settings = std::env::temp_dir().join(format!("spjallapp-bench-{http}.toml"));
        // One UDP port, no TCP to fall back on: everything goes through the relay.
        let config = format!(
            "port: {http}\nbind_addresses: [\"127.0.0.1\"]\nkeys: {{{API_KEY}: {API_SECRET}}}\n\
             logging: {{level: warn}}\nrtc:\n  udp_port: {udp}\n  tcp_port: 0\n  \
             use_external_ip: false\n  node_ip: 127.0.0.1\n  use_ice_lite: true\n  \
             ips: {{includes: [\"{lan}/32\"]}}\n  \
             stun_servers: [\"127.0.0.1:9\"]\n  \
             flexfec: {{upstream_enabled: {repair}, downstream_enabled: {repair}}}\n"
        );
        let mut media = SocketAddr::new(lan, udp);
        let mut command = match which {
            Which::Livekit => {
                let mut command = Command::new("sandbox-exec");
                command.args(["-p", &sandbox, "livekit-server", "--config-body", &config]);
                command
            }
            Which::Ours => {
                media = ([127, 0, 0, 1], udp + 1).into();
                let text = format!(
                    "listen = \"127.0.0.1:{http}\"\nmedia = [\"{media}\"]\n\
                     addresses = [\"127.0.0.1:{udp}\"]\napi_key = \"{API_KEY}\"\n\
                     api_secret = \"{API_SECRET}\"\nauto_create = true\n"
                );
                std::fs::write(&settings, text)?;
                let mut command = Command::new(ours()?);
                command.arg(&settings);
                command
            }
        };
        let process = command
            .stdout(Stdio::null())
            // Ours says nothing unless something is wrong, or RUST_LOG asks for more.
            .stderr(if which == Which::Ours { Stdio::inherit() } else { Stdio::null() })
            .kill_on_drop(true)
            .spawn()
            .context("starting the call server (LiveKit: brew install livekit)")?;
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(("127.0.0.1", http)).await.is_ok() {
                return Ok(Self { process, url: format!("ws://127.0.0.1:{http}"), media });
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        bail!("the call server did not start on port {http}")
    }

    /// The time it used until now in seconds, and its memory in MB. `sandbox-exec` becomes the
    /// server, so it is the same process.
    pub fn used(&self) -> Result<(f64, f64)> {
        let id = self.process.id().context("the call server is gone")?.to_string();
        let told =
            std::process::Command::new("ps").args(["-o", "time=,rss=", "-p", &id]).output()?;
        let told = String::from_utf8(told.stdout)?;
        let (time, memory) = told.trim().split_once(' ').context("the call server is gone")?;
        let time = time
            .split(':')
            .try_fold(0.0, |all, part| part.parse::<f64>().map(|part| all * 60.0 + part))?;
        Ok((time, memory.trim().parse::<f64>()? / 1024.0))
    }
}

fn ours() -> Result<std::path::PathBuf> {
    if let Some(program) = std::env::var_os("SPJALLAPP_RELAY") {
        return Ok(program.into());
    }
    let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/release/spjallapp-relay");
    if !built.exists() {
        bail!("there is no call server of ours: cargo build --release -p spjallapp-relay");
    }
    Ok(built)
}

/// The address this machine would reach the internet from. Nothing is sent.
fn lan_address() -> Result<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect("192.0.2.1:9").context("this machine has no network")?;
    Ok(socket.local_addr()?.ip())
}
