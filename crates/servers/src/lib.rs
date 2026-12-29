//! The servers Spjalla needs, on this machine and only for this machine: a
//! Matrix server (Tuwunel) and a call server (LiveKit). For tests, and for
//! trying things. What they keep is gone when they stop.

use anyhow::{Context, Result, bail};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// What an account on [`Servers`] is made with.
pub const INVITE: &str = "only-for-tests";
const NAME: &str = "spjalla.test";

pub struct Servers {
    /// For the sign-in window: `http://127.0.0.1:…`.
    pub chat: String,
    /// `ws://127.0.0.1:…`
    pub calls: String,
    chat_port: u16,
    chat_process: Option<Child>,
    calls_process: Option<Child>,
    folder: TempDir,
}

impl Servers {
    /// Nothing, with a word about it, when the server has not been built:
    /// `scripts/get-server.sh`.
    pub fn start() -> Result<Option<Self>> {
        let Some(program) = tuwunel() else {
            eprintln!("skipped: there is no Matrix server; scripts/get-server.sh makes one");
            return Ok(None);
        };
        let folder = tempfile::Builder::new().prefix("spjalla-").tempdir()?;
        let (chat_port, calls_port, media_port) = (free_tcp()?, free_tcp()?, free_udp()?);
        let calls = format!("ws://127.0.0.1:{calls_port}");
        let log = |name: &str| std::fs::File::create(folder.path().join(name));

        std::fs::write(
            folder.path().join("tuwunel.toml"),
            chat_settings(folder.path(), chat_port, &calls),
        )?;
        std::fs::write(
            folder.path().join("livekit.yaml"),
            calls_settings(calls_port, media_port, chat_port),
        )?;
        let calls_process = Command::new("livekit-server")
            .arg("--config")
            .arg(folder.path().join("livekit.yaml"))
            .stdout(log("livekit.log")?)
            .stderr(log("livekit.err")?)
            .stdin(Stdio::null())
            .spawn()
            .context("starting livekit-server (brew install livekit)")?;
        let mut servers = Self {
            chat: format!("http://127.0.0.1:{chat_port}"),
            calls,
            chat_port,
            chat_process: None,
            calls_process: Some(calls_process),
            folder,
        };
        servers.start_chat_with(&program)?;
        servers.wait(calls_port, "livekit-server")?;
        Ok(Some(servers))
    }

    /// The Matrix server goes away, as when the network is gone.
    pub fn stop_chat(&mut self) {
        end(&mut self.chat_process);
    }

    /// It comes back, with everything it knew.
    pub fn start_chat(&mut self) -> Result<()> {
        let program = tuwunel().context("the server is gone")?;
        self.start_chat_with(&program)
    }

    fn start_chat_with(&mut self, program: &Path) -> Result<()> {
        let log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.folder.path().join("tuwunel.log"))?;
        self.chat_process = Some(
            Command::new(program)
                .arg("--config")
                .arg(self.folder.path().join("tuwunel.toml"))
                .stdout(log.try_clone()?)
                .stderr(log)
                .stdin(Stdio::null())
                .spawn()
                .context("starting tuwunel")?,
        );
        self.wait(self.chat_port, "tuwunel")
    }

    fn wait(&mut self, port: u16, name: &str) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(20) {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        bail!("{name} did not start:\n{}", self.log())
    }

    /// What the Matrix server had to say.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("tuwunel.log")).unwrap_or_default()
    }

    /// Everything the Matrix server keeps, to look for things it must not
    /// know.
    pub fn kept(&self) -> PathBuf {
        self.folder.path().join("db")
    }
}

impl Drop for Servers {
    fn drop(&mut self) {
        end(&mut self.chat_process);
        end(&mut self.calls_process);
    }
}

fn end(process: &mut Option<Child>) {
    if let Some(mut process) = process.take() {
        let _ = process.kill();
        let _ = process.wait();
    }
}

fn tuwunel() -> Option<PathBuf> {
    if let Some(program) = std::env::var_os("SPJALLA_TUWUNEL") {
        return Some(program.into());
    }
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/server/tuwunel");
    built.exists().then_some(built)
}

fn free_tcp() -> Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn free_udp() -> Result<u16> {
    Ok(UdpSocket::bind("127.0.0.1:0")?.local_addr()?.port())
}

const CALL_KEY: &str = "devkey";
const CALL_SECRET: &str = "only-for-a-server-on-this-machine";

fn chat_settings(folder: &Path, port: u16, calls: &str) -> String {
    let database = folder.join("db");
    format!(
        r#"[global]
server_name = "{NAME}"
database_path = {database:?}
address = ["127.0.0.1"]
port = {port}

[global.registration]
enable = true
token = "{INVITE}"
displayname_suffix = ""
# It would put a chat about running the server in somebody's list.
grant_admin_to_first_user = false

[global.directory.users]
show_all_local = true

[global.federation]
enable = false

[global.livekit]
url = "{calls}"
api_key = "{CALL_KEY}"
api_secret = "{CALL_SECRET}"

# Many people sign in from one address here.
[global.rate_limiting.login.address]
burst_count = 1000

[global.logging]
filter = "warn"
"#
    )
}

fn calls_settings(port: u16, media: u16, chat: u16) -> String {
    format!(
        r#"port: {port}
bind_addresses: ["127.0.0.1"]
keys: {{ {CALL_KEY}: {CALL_SECRET} }}
logging: {{ level: warn }}
webhook:
  api_key: {CALL_KEY}
  urls: ["http://127.0.0.1:{chat}/_tuwunel/livekit/webhook"]
rtc:
  udp_port: {media}
  tcp_port: 0
  use_external_ip: false
  node_ip: 127.0.0.1
  enable_loopback_candidate: true
  stun_servers: ["127.0.0.1:9"]
"#
    )
}
