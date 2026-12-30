//! A real browser without a window, with a camera and a microphone that it makes up, and no sound.
//! It is told what to do over its own debugging line, which needs no other program.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use matrix_sdk::reqwest;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

/// Chrome asks the Mac about its real microphone even when it is told to make one up, and macOS then
/// asks whoever sits there for permission, and Chrome waits. Without a way to the Mac's sound and
/// cameras it can do neither.
#[cfg(target_os = "macos")]
const NO_DEVICES: &str = r##"(version 1)(allow default)
(deny mach-lookup (global-name-regex #"^com\.apple\.(audio\.|tccd|coremedia|cmio)"))"##;

/// The browser, kept from the devices of this machine.
fn cut_off(program: PathBuf) -> Command {
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("/usr/bin/sandbox-exec");
        // Its own sandbox does not start inside another one. It only ever opens our page.
        command.args(["-p", NO_DEVICES]).arg(program).arg("--no-sandbox");
        command
    }
    #[cfg(not(target_os = "macos"))]
    Command::new(program)
}

const PATIENCE: Duration = Duration::from_secs(40);

pub struct Browser {
    process: Child,
    port: u16,
    _home: TempDir,
}

fn program() -> Option<PathBuf> {
    if let Some(program) = std::env::var_os("SPJALLAPP_BROWSER") {
        return Some(program.into());
    }
    // The one Playwright brings: it cannot open a window even if it wanted to.
    let caches = PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches/ms-playwright");
    let there = std::fs::read_dir(caches).into_iter().flatten().flatten();
    let mut found: Vec<_> = there.map(|entry| entry.path()).collect();
    found.sort();
    let shells =
        found.iter().rev().filter(|path| path.to_string_lossy().contains("headless_shell"));
    let mut programs = shells
        .flat_map(|path| std::fs::read_dir(path).into_iter().flatten().flatten())
        .map(|folder| folder.path().join("chrome-headless-shell"));
    let chrome = PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    programs.find(|program| program.exists()).or(chrome.exists().then_some(chrome))
}

impl Browser {
    /// Nothing, with a word about it, when there is none.
    pub async fn start() -> Option<Self> {
        let Some(program) = program() else {
            eprintln!("skipped: there is no browser; SPJALLAPP_BROWSER can name one");
            return None;
        };
        let home = tempfile::tempdir().unwrap();
        let process = cut_off(program)
            .arg(format!("--user-data-dir={}", home.path().display()))
            .args([
                "--headless",
                "--remote-debugging-port=0",
                "--use-fake-device-for-media-stream",
                "--use-fake-ui-for-media-stream",
                "--mute-audio",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-component-update",
                "--disable-sync",
                "about:blank",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the browser");
        let file = home.path().join("DevToolsActivePort");
        let start = Instant::now();
        let port = loop {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if let Some(port) = text.lines().next().and_then(|line| line.parse().ok()) {
                break port;
            }
            assert!(start.elapsed() < PATIENCE, "the browser did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        Some(Self { process, port, _home: home })
    }

    pub async fn page(&self) -> Page {
        let url = format!("http://127.0.0.1:{}/json/new?about:blank", self.port);
        let made = reqwest::Client::new().put(url).send().await.unwrap().bytes().await.unwrap();
        let made: Value = serde_json::from_slice(&made).unwrap();
        let line = connect_async(made["webSocketDebuggerUrl"].as_str().unwrap()).await.unwrap().0;
        let mut page = Page { line, last: 0, asked: Vec::new(), complaints: Vec::new() };
        for what in ["Page.enable", "Runtime.enable", "Network.enable", "Log.enable"] {
            page.tell(what, json!({})).await;
        }
        // Several are open at once, and newer browsers take all but the last one for hidden. A page
        // that nobody sees asks for no videos.
        page.tell("Emulation.setFocusEmulationEnabled", json!({ "enabled": true })).await;
        page
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

pub struct Page {
    line: WebSocketStream<MaybeTlsStream<TcpStream>>,
    last: u64,
    /// Every address the page has asked for something.
    pub asked: Vec<String>,
    /// What the browser had to say about it: errors, and what its rules did not allow.
    pub complaints: Vec<String>,
}

impl Page {
    pub async fn tell(&mut self, what: &str, how: Value) -> Value {
        self.last += 1;
        let id = self.last;
        let message = json!({ "id": id, "method": what, "params": how }).to_string();
        self.line.send(Message::text(message)).await.unwrap();
        let answer = async {
            loop {
                let Some(Ok(message)) = self.line.next().await else { panic!("the page is gone") };
                let Message::Text(text) = message else { continue };
                let said: Value = serde_json::from_str(&text).unwrap();
                if said["id"] == id {
                    return said;
                }
                self.note(&said);
            }
        };
        let answer = tokio::time::timeout(PATIENCE, answer).await;
        let answer = answer.unwrap_or_else(|_| panic!("the page does not answer to {what}"));
        assert!(answer["error"].is_null(), "{what}: {}", answer["error"]);
        answer["result"].clone()
    }

    fn note(&mut self, said: &Value) {
        let how = &said["params"];
        match said["method"].as_str().unwrap_or_default() {
            "Network.requestWillBeSent" => {
                self.asked.push(how["request"]["url"].as_str().unwrap().into())
            }
            "Network.webSocketCreated" => self.asked.push(how["url"].as_str().unwrap().into()),
            "Log.entryAdded" => self.complaints.push(how["entry"]["text"].to_string()),
            "Runtime.exceptionThrown" => self.complaints.push(how["exceptionDetails"].to_string()),
            "Runtime.consoleAPICalled" if how["type"] == "error" || how["type"] == "warning" => {
                self.complaints.push(how["args"].to_string());
            }
            _ => {}
        }
    }

    /// Runs something in the page, as if somebody had pressed there.
    pub async fn run(&mut self, script: &str) -> Value {
        let how = json!({
            "expression": script,
            "awaitPromise": true,
            "returnByValue": true,
            "userGesture": true,
        });
        let answer = self.tell("Runtime.evaluate", how).await;
        assert!(answer["exceptionDetails"].is_null(), "{script}: {}", answer["exceptionDetails"]);
        answer["result"]["value"].clone()
    }

    /// Waits until something in the page is so, and returns it.
    pub async fn until(&mut self, what: &str, script: &str) -> Value {
        let start = Instant::now();
        loop {
            let found = self.run(script).await;
            if !matches!(&found, Value::Null | Value::Bool(false)) && found != "" {
                return found;
            }
            if start.elapsed() > PATIENCE {
                let text = self.run("document.body.innerText").await;
                panic!("the page waited in vain for {what}: {text}\n{:#?}", self.complaints);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub async fn open(&mut self, address: &str) {
        // From an empty page, so that the same address is loaded anew.
        self.tell("Page.navigate", json!({ "url": "about:blank" })).await;
        self.tell("Page.navigate", json!({ "url": address })).await;
        self.until(
            "the page",
            "location.href !== 'about:blank' && document.readyState === 'complete'",
        )
        .await;
    }

    pub async fn write(&mut self, text: &str) {
        self.tell("Input.insertText", json!({ "text": text })).await;
    }

    pub async fn enter(&mut self) {
        for kind in ["keyDown", "keyUp"] {
            let key = json!({ "type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": "\r" });
            self.tell("Input.dispatchKeyEvent", key).await;
        }
    }

    /// Presses the button with this name, as a screen reader says it.
    pub async fn press(&mut self, name: &str) {
        let find = format!(
            "[...document.querySelectorAll('button')].find((b) => !b.hidden && !b.disabled && \
             (b.getAttribute('aria-label') ?? b.textContent) === {name:?})"
        );
        self.until(name, &format!("!!{find}")).await;
        self.run(&format!("{find}.click()")).await;
    }

    pub async fn looks(&mut self, width: u32, height: u32, language: &str, scheme: &str) {
        let size = json!({ "width": width, "height": height, "deviceScaleFactor": 2, "mobile": width < 600 });
        self.tell("Emulation.setDeviceMetricsOverride", size).await;
        let feature = json!({ "features": [{ "name": "prefers-color-scheme", "value": scheme }] });
        self.tell("Emulation.setEmulatedMedia", feature).await;
        let agent = self.run("navigator.userAgent").await;
        let agent = json!({ "userAgent": agent, "acceptLanguage": language });
        self.tell("Emulation.setUserAgentOverride", agent).await;
    }

    /// Keeps a picture of the page in `out/guests`, when `SPJALLAPP_PICTURES` is set.
    pub async fn picture(&mut self, name: &str) {
        if std::env::var_os("SPJALLAPP_PICTURES").is_none() {
            return;
        }
        let picture = self.tell("Page.captureScreenshot", json!({ "format": "png" })).await;
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/guests");
        std::fs::create_dir_all(&folder).unwrap();
        let bytes = base64::Engine::decode(
            &base64::prelude::BASE64_STANDARD,
            picture["data"].as_str().unwrap(),
        );
        std::fs::write(folder.join(format!("{name}.png")), bytes.unwrap()).unwrap();
    }
}
