//! Which links there are. One small file, written anew whenever something changes. What could not be
//! written stays noted as such, and is written later.
//!
//! It has a hash of each link's id and not the id, so that whoever reads the file or a backup of
//! it cannot join anything.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::Limits;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Kept {
    links: BTreeMap<String, Link>,
    /// Goes up with each change.
    #[serde(skip)]
    changes: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct Link {
    /// Whoever made it, and may end it.
    who: String,
    /// In milliseconds since 1970.
    until: u64,
    /// Ended by hand. It is kept until the call server has put everybody out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    over: bool,
}

impl Link {
    fn is_good(&self) -> bool {
        !self.over && self.until > now()
    }
}

pub struct Book {
    file: PathBuf,
    kept: Mutex<Kept>,
    /// Up to which change the file is. Whoever has this is the one who writes.
    written: Arc<tokio::sync::Mutex<u64>>,
}

pub enum Refused {
    /// This person has as many links as one can have, or everybody together has.
    TooMany,
    NotWritten(anyhow::Error),
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64)
}

impl Book {
    pub fn open(file: PathBuf) -> Result<Self> {
        let kept: Kept = match std::fs::read(&file) {
            // Starting empty here would leave calls open that nobody can end.
            Ok(text) => serde_json::from_slice(&text)
                .with_context(|| format!("{file:?} is damaged; without it all links are over"))?,
            Err(error) if error.kind() == ErrorKind::NotFound => Kept::default(),
            Err(error) => return Err(error).with_context(|| format!("reading {file:?}")),
        };
        // Better now than when somebody makes the first link.
        write(&file, &serde_json::to_vec(&kept)?)?;
        Ok(Self { file, kept: Mutex::new(kept), written: Arc::default() })
    }

    /// Notes a new link, and returns until when it lasts, once it is written.
    pub async fn add(
        &self,
        room: String,
        who: &str,
        lasts: Duration,
        limits: &Limits,
    ) -> Result<u64, Refused> {
        let until = now() + lasts.as_millis() as u64;
        {
            let mut kept = self.lock();
            let good = kept.links.values().filter(|link| link.is_good());
            if kept.links.len() >= limits.links
                || good.filter(|link| link.who == who).count() >= limits.links_each
            {
                return Err(Refused::TooMany);
            }
            kept.links.insert(room.clone(), Link { who: who.to_owned(), until, over: false });
            kept.changes += 1;
        }
        if let Err(error) = self.save().await {
            let mut kept = self.lock();
            kept.links.remove(&room);
            kept.changes += 1;
            return Err(Refused::NotWritten(error));
        }
        Ok(until)
    }

    /// Until when a link lasts; nothing when there is none, or when it is over.
    pub fn until(&self, room: &str) -> Option<u64> {
        self.lock().links.get(room).filter(|link| link.is_good()).map(|link| link.until)
    }

    /// Ends one link of `who`, or all of them, and returns how many. They are over from now on, but
    /// after a restart only once [`Book::save`] has worked.
    pub fn end(&self, who: &str, room: Option<&str>) -> usize {
        let mut kept = self.lock();
        let mut ended = 0;
        for (name, link) in &mut kept.links {
            if link.who == who && room.is_none_or(|room| room == name) {
                link.over = true;
                ended += 1;
            }
        }
        kept.changes += u64::from(ended > 0);
        ended
    }

    /// At most `most` of the rooms nobody may be in any more: those with a lower `turn` first, and
    /// none that has no turn now. Among those, whoever ended a link waits for it, and whose link
    /// has just run out may still be in the call.
    pub fn over(&self, most: usize, turn: impl Fn(&str) -> Option<u8>) -> Vec<String> {
        let kept = self.lock();
        let over = kept.links.iter().filter(|(_, link)| !link.is_good());
        let mut over: Vec<_> = over
            .filter_map(|(room, link)| Some((turn(room)?, !link.over, Reverse(link.until), room)))
            .collect();
        over.sort();
        over.into_iter().take(most).map(|(.., room)| room.clone()).collect()
    }

    /// The call server has put everybody out of these.
    pub fn forget(&self, rooms: &[String]) {
        let mut kept = self.lock();
        for room in rooms {
            kept.links.remove(room);
        }
        kept.changes += u64::from(!rooms.is_empty());
    }

    /// Waits until the file has everything that was changed until now. What several people change
    /// at once is written at once.
    pub async fn save(&self) -> Result<()> {
        let wanted = self.lock().changes;
        let mut written = self.written.clone().lock_owned().await;
        if *written >= wanted {
            return Ok(());
        }
        let (now, text) = {
            let kept = self.lock();
            (kept.changes, serde_json::to_vec(&*kept)?)
        };
        let file = self.file.clone();
        // A slow disk holds up nobody else. It keeps its turn until it is done, also when whoever
        // asked for it has gone meanwhile: two at once would write into each other.
        let write = tokio::task::spawn_blocking(move || {
            write(&file, &text)?;
            *written = now;
            Ok(())
        });
        write.await?
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The new file takes the old one's place in one step, so that a full disk loses nothing.
fn write(file: &Path, text: &[u8]) -> Result<()> {
    let write = || -> Result<()> {
        let new = file.with_extension("new");
        let mut options = File::options();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut open = options.open(&new)?;
        open.write_all(text)?;
        open.sync_all()?;
        std::fs::rename(&new, file)?;
        // Or the old one could be there again after a power cut. Windows has no such thing.
        #[cfg(unix)]
        if let Some(folder) = file.parent().filter(|folder| !folder.as_os_str().is_empty()) {
            File::open(folder)?.sync_all()?;
        }
        Ok(())
    };
    write().with_context(|| format!("writing {file:?}"))
}
