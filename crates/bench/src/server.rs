//! A call server for one run, which can only be reached through the relay: it answers whoever calls
//! it, at the address that it told them, which is the relay's.

use std::net::SocketAddr;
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
    process: Child,
    pub url: String,
    pub media: SocketAddr,
}

impl Server {
    /// crates/relay, built with `cargo build --release -p spjallapp-relay`. One UDP port and no TCP
    /// to fall back on: everything goes through the relay.
    pub async fn start(http: u16, udp: u16) -> Result<Self> {
        let settings = std::env::temp_dir().join(format!("spjallapp-bench-{http}.toml"));
        let media = SocketAddr::from(([127, 0, 0, 1], udp + 1));
        let text = format!(
            "listen = \"127.0.0.1:{http}\"\nmedia = [\"{media}\"]\n\
             addresses = [\"127.0.0.1:{udp}\"]\napi_key = \"{API_KEY}\"\n\
             api_secret = \"{API_SECRET}\"\nauto_create = true\n"
        );
        std::fs::write(&settings, text)?;
        // It says nothing unless something is wrong, or RUST_LOG asks for more.
        let process = Command::new(ours()?)
            .arg(&settings)
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("starting the call server")?;
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(("127.0.0.1", http)).await.is_ok() {
                return Ok(Self { process, url: format!("ws://127.0.0.1:{http}"), media });
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        bail!("the call server did not start on port {http}")
    }

    /// The time it used until now in seconds, and its memory in MB.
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
