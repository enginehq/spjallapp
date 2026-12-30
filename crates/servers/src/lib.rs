//! The servers Spjallapp needs, on this machine and only for this machine: a
//! Matrix server (Tuwunel), our call server and the one for call links. For
//! tests, and for trying things. What they keep is gone when they stop.
//!
//! With `SPJALLAPP_CALLS=livekit` the call server is LiveKit's, to see whether
//! something is the fault of ours.

use anyhow::{Context, Result, bail};
use spjallapp_guests::{Guests, Limits, Settings};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// What an account on [`Servers`] is made with.
pub const INVITE: &str = "only-for-tests";
const LIVEKIT: &str = "livekit-server";
const NAME: &str = "spjallapp.test";
const PATIENCE: Duration = Duration::from_secs(20);

pub struct Servers {
    /// For the sign-in window: `http://127.0.0.1:…`.
    pub chat: String,
    /// `ws://127.0.0.1:…`
    pub calls: String,
    /// Where call links are made and opened: `http://127.0.0.1:…`. Its page is
    /// only there after `npm run build` in `web`.
    pub links: String,
    chat_port: u16,
    chat_process: Option<Child>,
    call_server: CallServer,
    guests: Option<Guests>,
    guests_settings: Settings,
    folder: TempDir,
}

impl Servers {
    /// Nothing, with a word about it, when a server is missing.
    pub fn start() -> Result<Option<Self>> {
        let Some(program) = tuwunel() else {
            eprintln!("skipped: there is no Matrix server; scripts/get-server.sh makes one");
            return Ok(None);
        };
        // The servers only take ports by number. Between finding a free one and a
        // server having it, nobody else who starts servers here may look for one.
        let turn = std::fs::File::create(std::env::temp_dir().join("spjallapp-servers.lock"))?;
        turn.lock()?;
        let mut tries = 1;
        loop {
            match Self::start_all(&program) {
                // Some other program may have been faster. The next ports are others.
                Err(error) if tries < 3 => eprintln!("trying again: {error:#}"),
                done => return done.map(Some),
            }
            tries += 1;
        }
    }

    fn start_all(program: &Path) -> Result<Self> {
        let folder = tempfile::Builder::new().prefix("spjallapp-").tempdir()?;
        let chat_port = free_tcp()?;
        let livekit = std::env::var_os("SPJALLAPP_CALLS").is_some_and(|which| which == "livekit");
        let (call_server, calls_port) = match livekit {
            true => CallServer::livekit(folder.path(), chat_port)?,
            false => CallServer::ours(chat_port)?,
        };
        let calls = format!("ws://127.0.0.1:{calls_port}");

        std::fs::write(
            folder.path().join("tuwunel.toml"),
            chat_settings(folder.path(), chat_port, &calls),
        )?;
        let chat = format!("http://127.0.0.1:{chat_port}");
        let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist");
        let guests_settings = Settings {
            listen: ([127, 0, 0, 1], 0).into(),
            page: page.exists().then_some(page),
            state: folder.path().join("links.json"),
            calls: calls.clone(),
            calls_inside: format!("http://127.0.0.1:{calls_port}"),
            chat_inside: chat.clone(),
            server_name: NAME.into(),
            api_key: CALL_KEY.into(),
            api_secret: CALL_SECRET.into(),
            behind_proxy: false,
            // Everybody asks from one address here.
            limits: Limits { shortest: 1, joins: 1000, changes: 1000, ..Default::default() },
        };
        let mut servers = Self {
            chat,
            calls,
            links: String::new(),
            chat_port,
            chat_process: None,
            call_server,
            guests: None,
            guests_settings,
            folder,
        };
        servers.start_chat_with(program)?;
        servers.start_links()?;
        Ok(servers)
    }

    /// The server for call links goes away.
    pub fn stop_links(&mut self) {
        self.guests = None;
    }

    /// It comes back, with everything it knew.
    pub fn start_links(&mut self) -> Result<()> {
        let guests = Guests::start(self.guests_settings.clone())?;
        // Any port will do the first time, and after that it stays.
        self.guests_settings.listen = guests.address;
        self.links = format!("http://{}", guests.address);
        self.guests = Some(guests);
        Ok(())
    }

    /// The call server does not get to anything for a while, as on a machine that has too much to
    /// do. What is sent to it waits.
    pub fn pause_calls(&mut self) {
        self.call_server.pause(true);
    }

    pub fn resume_calls(&mut self) {
        self.call_server.pause(false);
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
        is_up(&mut self.chat_process, self.chat_port, "/_matrix/client/versions")
            .map_err(|error| anyhow::anyhow!("tuwunel: {error:#}:\n{}", self.log()))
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
    }
}

enum CallServer {
    Ours {
        /// Runs it, on a thread of its own. It ends when `stop` is gone.
        runtime: tokio::runtime::Handle,
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        thread: Option<std::thread::JoinHandle<()>>,
        paused: Option<mpsc::Sender<()>>,
    },
    LiveKit(Option<Child>),
}

impl CallServer {
    /// With the port of its web part.
    fn ours(chat: u16) -> Result<(Self, u16)> {
        let here = |port| std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let settings = spjallapp_relay::Settings {
            listen: here(0),
            media: vec![here(0)],
            addresses: vec![spjallapp_relay::Reached::Ip(here(0).ip())],
            media_tcp: None,
            media_tcp_elsewhere: false,
            api_key: CALL_KEY.into(),
            api_secret: CALL_SECRET.into(),
            tell: Some(format!("http://127.0.0.1:{chat}/_tuwunel/livekit/webhook")),
            // As in server/host: the chat server and the one for call links make the rooms.
            auto_create: false,
            before_first: 300,
            after_last: 120,
        };
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let (tell, started) = mpsc::channel();
        // All of it over there, as whoever starts this may be in a runtime already.
        let thread = std::thread::Builder::new().name("calls".into()).spawn(move || {
            let start = || -> Result<_> {
                let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
                let relay = runtime.block_on(spjallapp_relay::Relay::start(settings))?;
                Ok((runtime, relay))
            };
            match start() {
                Ok((runtime, relay)) => {
                    let _ = tell.send(Ok((runtime.handle().clone(), relay.address.port())));
                    let _ = runtime.block_on(stopped);
                    drop(relay);
                    runtime.shutdown_timeout(Duration::from_millis(100));
                }
                Err(error) => drop(tell.send(Err(error))),
            }
        })?;
        let (runtime, port) = started.recv()??;
        let ours = Self::Ours { runtime, stop: Some(stop), thread: Some(thread), paused: None };
        Ok((ours, port))
    }

    fn livekit(folder: &Path, chat: u16) -> Result<(Self, u16)> {
        let (port, media) = (free_tcp()?, free_udp()?);
        let log = |name: &str| std::fs::File::create(folder.join(name));
        std::fs::write(folder.join("livekit.yaml"), livekit_settings(port, media, chat))?;
        let mut process = Some(
            Command::new(LIVEKIT)
                .arg("--config")
                .arg(folder.join("livekit.yaml"))
                .stdout(log("livekit.log")?)
                .stderr(log("livekit.err")?)
                .stdin(Stdio::null())
                .spawn()
                .context("starting livekit-server (brew install livekit)")?,
        );
        let up = is_up(&mut process, port, "/");
        // From here on it is ended with it.
        let livekit = Self::LiveKit(process);
        up.map_err(|error| {
            let said = std::fs::read_to_string(folder.join("livekit.err")).unwrap_or_default();
            anyhow::anyhow!("livekit-server: {error:#}:\n{said}")
        })?;
        Ok((livekit, port))
    }

    fn pause(&mut self, pause: bool) {
        match self {
            Self::Ours { runtime, paused, .. } => {
                *paused = pause.then(|| {
                    let (go_on, wait) = mpsc::channel();
                    // Holds up the only thread that it has.
                    runtime.spawn(async move { wait.recv() });
                    go_on
                });
            }
            Self::LiveKit(process) => {
                let signal = if pause { "-STOP" } else { "-CONT" };
                let process = process.as_ref().map(|process| process.id().to_string());
                let _ = Command::new("kill").arg(signal).args(process).status();
            }
        }
    }
}

impl Drop for CallServer {
    fn drop(&mut self) {
        match self {
            Self::Ours { stop, thread, paused, .. } => {
                paused.take();
                stop.take();
                if let Some(thread) = thread.take() {
                    let _ = thread.join();
                }
            }
            Self::LiveKit(process) => end(process),
        }
    }
}

/// Waits until a server answers as it should. When it has ended, whoever answers
/// is somebody else.
fn is_up(process: &mut Option<Child>, port: u16, path: &str) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        let well = answers(port, path);
        let process = process.as_mut().context("it was never started")?;
        if let Some(status) = process.try_wait()? {
            bail!("it ended with {status}");
        }
        if well {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!("it did not start")
}

fn answers(port: u16, path: &str) -> bool {
    let ask = || -> std::io::Result<String> {
        let mut line = TcpStream::connect(("127.0.0.1", port))?;
        line.set_read_timeout(Some(Duration::from_secs(2)))?;
        write!(line, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
        let mut answer = [0; 12];
        line.read_exact(&mut answer)?;
        Ok(String::from_utf8_lossy(&answer).into_owned())
    };
    ask().is_ok_and(|answer| answer == "HTTP/1.1 200")
}

fn end(process: &mut Option<Child>) {
    if let Some(mut process) = process.take() {
        let _ = process.kill();
        let _ = process.wait();
    }
}

fn tuwunel() -> Option<PathBuf> {
    if let Some(program) = std::env::var_os("SPJALLAPP_TUWUNEL") {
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

fn livekit_settings(port: u16, media: u16, chat: u16) -> String {
    format!(
        r#"port: {port}
bind_addresses: ["127.0.0.1"]
keys: {{ {CALL_KEY}: {CALL_SECRET} }}
logging: {{ level: warn }}
webhook:
  api_key: {CALL_KEY}
  urls: ["http://127.0.0.1:{chat}/_tuwunel/livekit/webhook"]
# As in server/host: the chat server and the one for call links make the rooms.
room:
  auto_create: false
rtc:
  udp_port: {media}
  tcp_port: 0
  use_external_ip: false
  node_ip: 127.0.0.1
  enable_loopback_candidate: true
  stun_servers: ["127.0.0.1:9"]
  # Otherwise it calls every network of this machine 127.0.0.1 and keeps one of them by chance.
  ips:
    includes: ["127.0.0.1/32"]
"#
    )
}
