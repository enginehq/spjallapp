//! New versions of the app on Windows, Linux and Android, from spjall.app: found, checked and put in
//! place by the app itself. A Mac has Sparkle for it, see `updates.rs`, and an iPhone the App Store.
//!
//! The site only passes on what the key that is in every copy has signed. What a new version is
//! called, how large it is and what it consists of are all part of what is signed. Whoever has the
//! site can keep new versions from people, and nothing worse.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

/// Which of the builds this is. A copy that somebody builds at home has none, and looks for nothing.
const BUILD: Option<&str> = option_env!("SPJALLAPP_BUILD");
const SITE: &str = "https://spjall.app";
/// The same that signs the Mac app's.
const KEY: &str = include_str!("../../../release/update-key.pub");
/// What the signed lines begin with, so that nothing else that the key signs passes for them.
const WHAT: &str = "spjallapp";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// More than any version of the app will ever be.
const LARGEST: u64 = 1 << 30;

/// What it is built for, as it is called on the site.
pub const SYSTEM: &str = if cfg!(target_os = "android") {
    "android"
} else if cfg!(windows) {
    "windows"
} else if cfg!(target_arch = "aarch64") {
    "linux-aarch64"
} else {
    "linux-x86_64"
};

pub fn build() -> Option<u32> {
    BUILD?.parse().ok()
}

/// A version there is.
#[derive(Clone, Debug, PartialEq)]
pub struct Newer {
    pub version: String,
    pub build: u32,
    size: u64,
    /// SHA-256.
    hash: String,
    file: String,
    pub notes: String,
}

/// Reads what the site says there is for `system`. The first line signs all the others:
///
/// ```text
/// <signature, in base64>
/// spjallapp linux-x86_64
/// 1.0.0 15
/// <size> <sha256, in hexadecimal>
/// Spjallapp-1.0.0-15-linux-x86_64
/// What has changed, in as many lines as it takes.
/// ```
fn read(all: &str, key: &str, system: &str) -> Result<Newer> {
    let (signature, said) = all.split_once('\n').context("there is no signature")?;
    let bytes = |words: &str| BASE64_STANDARD.decode(words.trim());
    let key: [u8; 32] = bytes(key)?.try_into().ok().context("the key is of another length")?;
    let signature: [u8; 64] =
        bytes(signature)?.try_into().ok().context("the signature is of another length")?;
    VerifyingKey::from_bytes(&key)?
        .verify_strict(said.as_bytes(), &Signature::from_bytes(&signature))
        .context("somebody else has signed it")?;
    let mut lines = said.splitn(5, '\n');
    let mut line = || lines.next().context("a line is missing");
    ensure!(line()? == format!("{WHAT} {system}"), "it is for another system");
    let (version, build) = line()?.split_once(' ').context("it has no number")?;
    let (size, hash) = line()?.split_once(' ').context("it has no size")?;
    let file = line()?;
    let fine = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
    ensure!(file.chars().all(fine) && !file.starts_with('.'), "its name is not one");
    let size = size.parse()?;
    ensure!(size <= LARGEST, "it is too large");
    Ok(Newer {
        version: version.into(),
        build: build.parse()?,
        size,
        hash: hash.into(),
        file: file.into(),
        notes: line().unwrap_or_default().trim().into(),
    })
}

/// Where new versions are looked for. Another one in tests.
#[derive(Clone)]
pub struct Site {
    address: String,
    key: String,
    client: reqwest::Client,
}

impl Site {
    pub fn new() -> Result<Self> {
        Self::at(SITE, KEY)
    }

    fn at(address: &str, key: &str) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent("Spjallapp")
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .build()?;
        Ok(Self { address: address.into(), key: key.into(), client })
    }

    /// The newest there is, if it is newer than `mine`.
    pub async fn look(&self, mine: u32) -> Result<Option<Newer>> {
        let address = format!("{}/{SYSTEM}/latest.txt", self.address);
        let said = self.client.get(address).send().await?;
        // Nothing was ever published for this system.
        if said.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let mut said = said.error_for_status()?;
        let mut all = Vec::new();
        while let Some(part) = said.chunk().await? {
            all.extend_from_slice(&part);
            ensure!(all.len() <= 64 * 1024, "the site says too much");
        }
        let newest = read(std::str::from_utf8(&all)?, &self.key, SYSTEM)?;
        Ok(Some(newest).filter(|newest| newest.build > mine))
    }

    /// Writes it to `to`, which is only there afterwards when it is what was signed.
    pub async fn fetch(&self, newer: &Newer, to: &Path, went: impl Fn(u8)) -> Result<()> {
        let done = self.fetch_all(newer, to, went).await;
        if done.is_err() {
            let _ = std::fs::remove_file(to);
        }
        done
    }

    async fn fetch_all(&self, newer: &Newer, to: &Path, went: impl Fn(u8)) -> Result<()> {
        let address = format!("{}/{SYSTEM}/releases/{}", self.address, newer.file);
        let mut said = self.client.get(address).send().await?.error_for_status()?;
        let mut file = tokio::fs::File::create(to).await?;
        let (mut there, mut hash, mut told) = (0u64, Sha256::new(), 0);
        while let Some(part) = said.chunk().await? {
            there += part.len() as u64;
            ensure!(there <= newer.size, "it is larger than was said");
            hash.update(&part);
            file.write_all(&part).await?;
            let now = (there * 100 / newer.size.max(1)) as u8;
            if now != told {
                told = now;
                went(now);
            }
        }
        file.sync_all().await?;
        let hash: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        if there != newer.size || hash != newer.hash {
            bail!("it is not what was signed");
        }
        Ok(())
    }
}

/// What the window is told.
pub type Tell = Arc<dyn Fn(spjallapp_ui::Newer) + Send + Sync>;

/// Looks for new versions, now and then or when somebody asks.
pub struct Looks {
    site: Site,
    mine: u32,
    tell: Tell,
    runtime: tokio::runtime::Handle,
    /// What was found last, to be put in place when somebody says so.
    found: Arc<std::sync::Mutex<Option<Newer>>>,
}

impl Looks {
    /// Nothing for a copy that brings no new versions: built at home, or put where somebody else
    /// looks after it.
    pub fn new(runtime: tokio::runtime::Handle, tell: Tell) -> Option<Arc<Self>> {
        let mine = build()?;
        if !can_be_replaced() {
            return None;
        }
        let site =
            Site::new().inspect_err(|error| log::warn!("no new versions: {error:#}")).ok()?;
        let looks = Arc::new(Self { site, mine, tell, runtime, found: Arc::default() });
        let every = Arc::downgrade(&looks);
        looks.runtime.spawn(async move {
            // Whoever has just opened the app wants to see something else first.
            tokio::time::sleep(Duration::from_secs(20)).await;
            while let Some(looks) = every.upgrade() {
                looks.look_once(false).await;
                drop(looks);
                tokio::time::sleep(DAY).await;
            }
        });
        Some(looks)
    }

    /// Somebody asks, and is told also when there is nothing.
    pub fn look(self: &Arc<Self>) {
        (self.tell)(spjallapp_ui::Newer::Looking);
        let looks = self.clone();
        self.runtime.spawn(async move { looks.look_once(true).await });
    }

    async fn look_once(&self, asked: bool) {
        let said = match self.site.look(self.mine).await {
            Ok(Some(newer)) => {
                let name = format!("{} ({})", newer.version, newer.build);
                let notes = newer.notes.clone();
                *self.found.lock().unwrap() = Some(newer);
                Some(spjallapp_ui::Newer::There { name, notes })
            }
            Ok(None) => asked.then_some(spjallapp_ui::Newer::Nothing),
            Err(error) => {
                log::warn!("looking for a new version: {error:#}");
                asked.then_some(spjallapp_ui::Newer::Failed)
            }
        };
        if let Some(said) = said {
            (self.tell)(said);
        }
    }

    /// Fetches what was found and puts it in place. `again` has the app end, for the new one to
    /// begin.
    pub fn put_in_place(self: &Arc<Self>, again: impl Fn() + Send + 'static) {
        let Some(newer) = self.found.lock().unwrap().clone() else { return };
        (self.tell)(spjallapp_ui::Newer::Coming(0));
        let looks = self.clone();
        self.runtime.spawn(async move {
            let tell = looks.tell.clone();
            let went = move |now| tell(spjallapp_ui::Newer::Coming(now));
            let done = async {
                let to = beside()?;
                looks.site.fetch(&newer, &to, went).await?;
                tokio::task::spawn_blocking(move || replace(&to)).await??;
                anyhow::Ok(())
            };
            match done.await {
                Ok(()) => again(),
                Err(error) => {
                    log::error!("the new version is not in place: {error:#}");
                    (looks.tell)(spjallapp_ui::Newer::Failed);
                }
            }
        });
    }
}

#[cfg(target_os = "android")]
mod place {
    use super::*;

    /// Android asks them itself, and takes nothing that another key has signed.
    pub fn can_be_replaced() -> bool {
        true
    }

    pub fn beside() -> Result<PathBuf> {
        Ok(rune::android::cache_dir().context("there is no place for it")?.join("newer.apk"))
    }

    pub fn replace(with: &Path) -> Result<()> {
        crate::android::install(with)
    }
}

#[cfg(not(target_os = "android"))]
mod place {
    use std::sync::OnceLock;

    use super::*;

    /// Where the app is. Asked before anything is moved: afterwards the system would name what it
    /// was moved to.
    fn app() -> Option<&'static Path> {
        static APP: OnceLock<Option<PathBuf>> = OnceLock::new();
        let app = APP.get_or_init(|| std::env::current_exe().ok()?.canonicalize().ok());
        app.as_deref()
    }

    /// Not where somebody else looks after it, as a system's own packages do.
    pub fn can_be_replaced() -> bool {
        let Some(folder) = app().and_then(Path::parent) else { return false };
        // From before this one was put in place.
        let _ = std::fs::remove_file(folder.join(OLD));
        let _ = std::fs::remove_file(folder.join(NEW));
        let probe = folder.join(".spjallapp-may-write");
        let may = std::fs::write(&probe, "").is_ok();
        let _ = std::fs::remove_file(probe);
        may
    }

    const NEW: &str = "spjallapp.new.exe";
    const OLD: &str = "spjallapp.old.exe";

    /// In the same folder, or it could not be moved into place at once.
    pub fn beside() -> Result<PathBuf> {
        let folder = app().and_then(Path::parent).context("the app is nowhere")?;
        Ok(folder.join(NEW))
    }

    pub fn replace(with: &Path) -> Result<()> {
        put(with, app().context("the app is nowhere")?)
    }

    /// There is always one of them under the app's name, also when this is cut short. On Windows a
    /// program that runs can be moved, but not written over.
    pub(super) fn put(with: &Path, app: &Path) -> Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(with, std::fs::Permissions::from_mode(0o755))?;
            std::fs::rename(with, app)?;
        }
        #[cfg(windows)]
        {
            let old = app.with_file_name(OLD);
            let _ = std::fs::remove_file(&old);
            std::fs::rename(app, &old)?;
            if let Err(error) = std::fs::rename(with, app) {
                std::fs::rename(&old, app)?;
                return Err(error.into());
            }
        }
        Ok(())
    }

    /// Told to the new one, which waits until this one is gone.
    pub const AFTER: &str = "--after-another";

    /// Starts what is under the app's name now, as this one was started.
    pub fn begin_again() -> Result<()> {
        let app = app().context("the app is nowhere")?;
        let how = std::env::args_os().skip(1).filter(|word| word != AFTER);
        let mut new = std::process::Command::new(app)
            .args(how)
            .arg(AFTER)
            .stdin(std::process::Stdio::piped())
            .spawn()?;
        // It hears that this process has ended when its input does.
        std::mem::forget(new.stdin.take());
        Ok(())
    }

    /// Waits for the one before to be gone.
    pub fn wait_for_the_other() {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
    }
}

pub use place::*;

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    fn signed(said: &str) -> (String, String) {
        let key = SigningKey::from_bytes(&[7; 32]);
        let signature = BASE64_STANDARD.encode(key.sign(said.as_bytes()).to_bytes());
        (format!("{signature}\n{said}"), BASE64_STANDARD.encode(key.verifying_key().as_bytes()))
    }

    fn hash(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn only_what_we_signed_for_this_system_is_read() {
        let said =
            "spjallapp windows\n1.2.0 15\n3 abc\nSpjallapp-1.2.0-15.exe\nOne thing.\nAnother.\n";
        let (all, key) = signed(said);
        let newer = read(&all, &key, "windows").unwrap();
        assert_eq!((&*newer.version, newer.build, newer.size), ("1.2.0", 15, 3));
        assert_eq!(newer.notes, "One thing.\nAnother.");
        assert!(read(&all, &key, "android").is_err());
        assert!(read(&all.replace("1.2.0 15", "1.2.0 16"), &key, "windows").is_err());
        assert!(read(&all, KEY, "windows").is_err());
        assert!(read(said, &key, "windows").is_err());
        for file in ["../spjallapp", "a/b", ".hidden", "a b"] {
            let (all, key) = signed(&format!("spjallapp windows\n1 1\n3 abc\n{file}\n"));
            assert!(read(&all, &key, "windows").is_err(), "{file}");
        }
    }

    /// A site with these pages, for as many visits as there are.
    fn site(pages: Vec<(String, Vec<u8>)>) -> String {
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", door.local_addr().unwrap());
        std::thread::spawn(move || {
            for visit in door.incoming() {
                let mut visit = visit.unwrap();
                let mut asked = [0; 2048];
                let got = visit.read(&mut asked).unwrap();
                let asked = String::from_utf8_lossy(&asked[..got]).into_owned();
                let path = asked.split(' ').nth(1).unwrap_or_default();
                let page = pages.iter().find(|(name, _)| name == path);
                let status = if page.is_some() { "200 OK" } else { "404 Not Found" };
                let body = page.map_or(&[][..], |(_, body)| body);
                let head = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = visit.write_all(head.as_bytes()).and_then(|()| visit.write_all(body));
            }
        });
        address
    }

    #[tokio::test]
    async fn a_new_version_is_found_checked_and_put_in_place() {
        let new = b"the new one".repeat(5000);
        let said = |hash: &str| {
            format!("spjallapp {SYSTEM}\n1.2.0 15\n{} {hash}\nnew\nBetter.\n", new.len())
        };
        let (all, key) = signed(&said(&hash(&new)));
        let pages = |all: String| {
            vec![
                (format!("/{SYSTEM}/latest.txt"), all.into_bytes()),
                (format!("/{SYSTEM}/releases/new"), new.clone()),
            ]
        };
        let there = Site::at(&site(pages(all)), &key).unwrap();
        assert_eq!(there.look(15).await.unwrap(), None);
        let newer = there.look(14).await.unwrap().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let (to, app) = (folder.path().join("fetched"), folder.path().join("app"));
        std::fs::write(&app, "the old one").unwrap();
        there.fetch(&newer, &to, |_| ()).await.unwrap();
        place::put(&to, &app).unwrap();
        assert_eq!(std::fs::read(&app).unwrap(), new);

        // Signed, but the file is another one.
        let (all, key) = signed(&said(&hash(b"something else")));
        let there = Site::at(&site(pages(all)), &key).unwrap();
        let newer = there.look(14).await.unwrap().unwrap();
        assert!(there.fetch(&newer, &to, |_| ()).await.is_err());
        assert!(!to.exists());

        let nothing = Site::at(&site(vec![]), &key).unwrap();
        assert_eq!(nothing.look(14).await.unwrap(), None);
    }
}
