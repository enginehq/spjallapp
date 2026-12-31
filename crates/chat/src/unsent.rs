//! What was written and is not in line to be sent yet. It is kept from the moment it is asked for, so
//! that it is there again however the app ends. What could not be sent stays until somebody tries
//! again with success or lets it be.

use crate::account::House;
use crate::lines::alone;
use crate::words;
use anyhow::{Context, Result};
use matrix_sdk::Room;
use matrix_sdk::media::{MediaFormat, MediaRequestParameters};
use matrix_sdk::ruma::events::AnyMessageLikeEventContent;
use matrix_sdk::ruma::events::room::MediaSource;
use matrix_sdk::ruma::events::room::message::{MessageType, Relation, RoomMessageEventContent};
use matrix_sdk::ruma::{MilliSecondsSinceUnixEpoch, RoomId, TransactionId};
use matrix_sdk::store::{
    ChildTransactionId, DependentQueuedRequest, DependentQueuedRequestKind, QueuedRequest,
    QueuedRequestKind, SentMediaInfo, SentRequestKey,
};
use serde::{Deserialize, Serialize};
use spjallapp_model::{ChatId, LineId, Pasted, Unsent};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The numbers of all there is, each of which has a place of its own.
const ALL: &str = "spjallapp.unsent";

static NUMBER: AtomicU64 = AtomicU64::new(1);

/// The numbers that are on the disk, once that is known.
#[derive(Default)]
pub struct Kept(tokio::sync::Mutex<Option<BTreeSet<u64>>>);

#[derive(Serialize, Deserialize)]
struct Note {
    /// What goes next, when it began to be put in line: the name that it has there.
    #[serde(default)]
    going: Option<String>,
    /// What it was in line as, when it came back from there.
    #[serde(default)]
    was: Option<String>,
    /// How many of the pictures and of the files are in what goes next.
    #[serde(default)]
    together: Option<Together>,
    chat: String,
    text: Option<String>,
    reply: Option<String>,
    edit: Option<String>,
    files: Vec<PathBuf>,
    #[serde(default)]
    pictures: Vec<Picture>,
    /// From when there could be only one.
    #[serde(default, with = "serde_bytes", skip_serializing_if = "Option::is_none")]
    picture: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    called: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Picture {
    name: String,
    #[serde(with = "serde_bytes")]
    bytes: Vec<u8>,
}

/// How many of the pictures, and then of the files, go in one message.
pub type Together = (usize, usize);

impl From<&Unsent> for Note {
    fn from(what: &Unsent) -> Self {
        let line = |id: &Option<LineId>| id.as_ref().map(|id| id.0.to_string());
        Self {
            going: None,
            was: None,
            together: None,
            chat: what.chat.0.to_string(),
            text: what.text.clone(),
            reply: line(&what.reply),
            edit: line(&what.edit),
            files: what.files.clone(),
            pictures: (what.pictures.iter())
                .map(|it| Picture { name: it.name.clone(), bytes: it.bytes.clone() })
                .collect(),
            picture: None,
            called: None,
        }
    }
}

impl From<Note> for Unsent {
    fn from(note: Note) -> Self {
        let line = |id: Option<String>| id.as_deref().map(LineId::from);
        let called = note.called.unwrap_or_else(|| PICTURE.into());
        let only = note.picture.map(|bytes| Picture { name: called, bytes });
        let pictures = only.into_iter().chain(note.pictures);
        Self {
            chat: note.chat.as_str().into(),
            text: note.text,
            reply: line(note.reply),
            edit: line(note.edit),
            files: note.files,
            pictures: pictures.map(|it| Pasted { name: it.name, bytes: it.bytes }).collect(),
        }
    }
}

fn now() -> u64 {
    MilliSecondsSinceUnixEpoch::now().get().into()
}

/// What a pasted picture is called.
pub const PICTURE: &str = "picture.png";

pub fn name(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_string_lossy().into_owned())
}

/// Takes out what goes next, when it is in line.
pub fn went(what: &mut Unsent, (pictures, files): Together) {
    what.pictures.drain(..pictures.min(what.pictures.len()));
    what.files.drain(..files.min(what.files.len()));
    // The words and the answer belong to the first one.
    (what.text, what.reply) = (None, None);
}

/// What goes next by itself.
pub fn one(what: &Unsent) -> Together {
    match (what.pictures.is_empty(), what.files.is_empty()) {
        (false, _) => (1, 0),
        (true, false) => (0, 1),
        (true, true) => (0, 0),
    }
}

fn is_over(what: &Unsent) -> bool {
    what.pictures.is_empty() && what.files.is_empty() && what.text.is_none()
}

/// The name that a message has in line. It is among what is encrypted, so that the message can be told
/// from every other one that says the same.
pub const NAME: &str = "app.spjall.name";

/// Whether this is a message that I sent under that name. A file has it as its number.
fn is(request: &QueuedRequest, name: &str) -> bool {
    let named = || request.as_event()?.raw().0.get_field::<String>(NAME).ok()?;
    *request.transaction_id == *name || named().as_deref() == Some(name)
}

/// A message that is not a change of another one.
fn message(request: &QueuedRequest) -> Option<RoomMessageEventContent> {
    match request.as_event()?.deserialize().ok()? {
        AnyMessageLikeEventContent::RoomMessage(message)
            if !matches!(message.relates_to, Some(Relation::Replacement(_))) =>
        {
            Some(message)
        }
        _ => None,
    }
}

/// The files in a message, where they are and what they are called, and what is said with them.
/// Nothing for one that is only words.
fn files(message: &MessageType) -> Option<(Vec<(MediaSource, String)>, Option<String>)> {
    use MessageType::*;
    let one = |source: &MediaSource, name: &str, caption: Option<&str>| {
        Some((vec![(source.clone(), name.to_owned())], caption.map(ToOwned::to_owned)))
    };
    match message {
        Image(it) => one(&it.source, it.filename(), it.caption()),
        Video(it) => one(&it.source, it.filename(), it.caption()),
        Audio(it) => one(&it.source, it.filename(), it.caption()),
        File(it) => one(&it.source, it.filename(), it.caption()),
        Gallery(it) => {
            let all = it.itemtypes.iter().filter_map(|one| Some(files(&alone(one)?)?.0));
            let words = Some(it.body.clone()).filter(|words| !words.is_empty());
            Some((all.flatten().collect(), words))
        }
        _ => None,
    }
}

/// Where the first pictures of an album have been uploaded, whose message has this name. Each waits
/// for the one before it, and is told of all that were.
fn uploaded(
    waits: &[DependentQueuedRequest],
    line: &[QueuedRequest],
    name: &TransactionId,
) -> Vec<MediaSource> {
    let of = |media: &SentMediaInfo| {
        let before = media.accumulated.iter().map(|one| one.file.clone());
        before.chain([media.file.clone()]).collect::<Vec<_>>()
    };
    let next = waits.iter().filter(|it| match &it.kind {
        DependentQueuedRequestKind::FinishGallery { .. } => *it.own_transaction_id == *name,
        DependentQueuedRequestKind::UploadFileOrThumbnail { related_to, .. } => related_to == name,
        _ => false,
    });
    let waiting = next.filter_map(|it| match &it.parent_key {
        Some(SentRequestKey::Media(media)) => Some(of(media)),
        _ => None,
    });
    let going = line.iter().filter_map(|it| match &it.kind {
        QueuedRequestKind::MediaUpload { related_to, accumulated, .. } if related_to == name => {
            Some(accumulated.iter().map(|one| one.file.clone()).collect())
        }
        _ => None,
    });
    waiting.chain(going).max_by_key(Vec::len).unwrap_or_default()
}

fn place(number: u64) -> String {
    format!("{ALL}.{number}")
}

impl House {
    /// From the last time.
    pub async fn find_unsent(&self) {
        let mut kept = self.unsent.0.lock().await;
        let Some(numbers) = self.numbers(&mut kept).await else { return };
        let mut all = vec![];
        let mut over = vec![];
        for number in numbers.iter() {
            // One that cannot be read now is left where it is.
            let note = match self.get::<Note>(&place(*number)).await {
                Ok(Some(note)) => note,
                Ok(None) => {
                    log::error!("something that was not sent is gone");
                    continue;
                }
                Err(error) => {
                    log::error!("something that was not sent: {error:#}");
                    continue;
                }
            };
            let (going, together) = (note.going.clone(), note.together);
            let mut what = Unsent::from(note);
            // The app may have ended when it was in line and this was not known here yet. Nothing
            // is sent before this is done, so it is still there.
            if let Some(name) = going
                && self.in_line(&what.chat, &name).await
            {
                let together = together.unwrap_or_else(|| one(&what));
                went(&mut what, together);
                if is_over(&what) {
                    over.push(*number);
                    continue;
                }
                // It will not be in line the next time.
                if let Err(error) = self.put(&place(*number), &Note::from(&what)).await {
                    log::error!("keeping the rest of what is to be sent: {error:#}");
                }
            }
            all.push((*number, what));
        }
        self.desk.change(|view| view.unsent = Arc::new(all));
        drop(kept);
        for number in over {
            self.desk.check(self.let_go(number).await);
        }
    }

    async fn in_line(&self, chat: &ChatId, name: &str) -> bool {
        let store = self.client.state_store();
        let read = async {
            let chat = RoomId::parse(&*chat.0)?;
            let line = store.load_send_queue_requests(&chat).await?;
            let waits = store.load_dependent_queued_requests(&chat).await?;
            anyhow::Ok(
                line.iter().any(|request| is(request, name))
                    || waits.iter().any(|request| *request.own_transaction_id == *name),
            )
        };
        read.await.unwrap_or_else(|error| {
            log::warn!("what is in line: {error:#}");
            false
        })
    }

    /// The next part of it is put in line now, under the name that this gives. What was before that
    /// is in line.
    pub async fn begin(&self, number: u64, what: &Unsent, together: Together) -> Result<String> {
        let name = TransactionId::new().to_string();
        let (going, together) = (Some(name.clone()), Some(together));
        let note = Note { going, together, ..Note::from(what) };
        self.put(&place(number), &note).await.context("it could not be written down")?;
        Ok(name)
    }

    /// The last part of it is in line. Written down at once: it may have been sent, and be in line no
    /// more, before the next one begins.
    pub async fn went(&self, number: u64, what: &Unsent) -> Result<()> {
        if is_over(what) {
            return Ok(());
        }
        self.put(&place(number), &Note::from(what)).await
    }

    /// What I wrote in a chat that I am not in, and that is not sent any more, comes back.
    pub async fn rescue(&self, room: &Room) -> Result<()> {
        let store = self.client.state_store();
        let chat = room.room_id();
        // In this order, because the message of a file goes from these to those.
        let waits = store.load_dependent_queued_requests(chat).await?;
        let line = store.load_send_queue_requests(chat).await?;
        let messages = line
            .iter()
            .filter_map(|it| Some((it.created_at, message(it)?, &*it.transaction_id, vec![])));
        // Files that have not been uploaded yet.
        let files = waits.iter().filter_map(|it| match &it.kind {
            DependentQueuedRequestKind::FinishUpload { local_echo, .. } => {
                let there = match &it.parent_key {
                    Some(SentRequestKey::Media(media)) => vec![media.file.clone()],
                    _ => vec![],
                };
                let name: &TransactionId = &it.own_transaction_id;
                Some((it.created_at, (**local_echo).clone(), name, there))
            }
            DependentQueuedRequestKind::FinishGallery { local_echo, .. } => {
                let name: &TransactionId = &it.own_transaction_id;
                Some((it.created_at, (**local_echo).clone(), name, uploaded(&waits, &line, name)))
            }
            _ => None,
        });
        let mut all: Vec<_> = messages.chain(files).collect();
        all.sort_by_key(|(at, ..)| *at);
        for (_, message, name, there) in all {
            let back = self.come_back(chat, message, name.as_str(), there).await?;
            // Before anybody sees it, or it would be there again after they let it be.
            let waits = ChildTransactionId::from(name.to_owned());
            store.remove_dependent_queued_request(chat, &waits).await?;
            store.remove_send_queue_request(chat, name).await?;
            self.desk.change(|view| {
                // It is, when it was found at the start.
                if !view.unsent.iter().any(|(number, _)| *number == back.0) {
                    Arc::make_mut(&mut view.unsent).push(back);
                }
            });
        }
        // What is left are files to be uploaded for those, and changes to what is there.
        for request in &waits {
            store.remove_dependent_queued_request(chat, &request.own_transaction_id).await?;
        }
        for request in &line {
            store.remove_send_queue_request(chat, &request.transaction_id).await?;
        }
        Ok(())
    }

    /// Writes down again what was in line under this name. `there` is where its files have been
    /// uploaded, as far as they were.
    async fn come_back(
        &self,
        chat: &RoomId,
        message: RoomMessageEventContent,
        name: &str,
        there: Vec<MediaSource>,
    ) -> Result<(u64, Unsent)> {
        let mut what = Unsent {
            chat: chat.as_str().into(),
            text: None,
            reply: None,
            edit: None,
            files: vec![],
            pictures: vec![],
        };
        // It may have been here before, when the app ended before it was out of the line.
        if let Some(back) = self.has_come_back(name).await? {
            return Ok(back);
        }
        if let Some((files, words)) = files(&message.msgtype) {
            // From the disk: whoever pasted it has no other copy. It is kept under the place it was
            // uploaded to from then on, which is before the message knows of that.
            let get = async |source| {
                let request = MediaRequestParameters { source, format: MediaFormat::File };
                self.client.media().get_media_content(&request, true).await
            };
            let mut there = there.into_iter();
            for (source, name) in files {
                let bytes = match (get(source).await, there.next()) {
                    (Err(_), Some(there)) => get(there).await?,
                    (bytes, _) => bytes?,
                };
                what.pictures.push(Pasted { name, bytes });
            }
            what.text = words;
        } else {
            what.text = Some(match &message.msgtype {
                MessageType::Emote(it) => format!("/me {}", it.body),
                _ => message.body().to_owned(),
            });
        }
        let note = Note { was: Some(name.to_owned()), ..Note::from(&what) };
        let number = self.write_down(&note, None).await?;
        Ok((number, what))
    }

    async fn has_come_back(&self, name: &str) -> Result<Option<(u64, Unsent)>> {
        let numbers = {
            let mut kept = self.unsent.0.lock().await;
            self.numbers(&mut kept).await.context("there is no list of them")?.clone()
        };
        for number in numbers {
            let note = self.get::<Note>(&place(number)).await?;
            if let Some(note) = note.filter(|note| note.was.as_deref() == Some(name)) {
                return Ok(Some((number, note.into())));
            }
        }
        Ok(None)
    }

    /// Which there are. While that cannot be read nothing is written either, or it would take the
    /// place of what is there.
    async fn numbers<'a>(
        &self,
        kept: &'a mut Option<BTreeSet<u64>>,
    ) -> Option<&'a mut BTreeSet<u64>> {
        if kept.is_none() {
            match self.get::<BTreeSet<u64>>(ALL).await {
                Ok(numbers) => {
                    let numbers = numbers.unwrap_or_default();
                    let next = numbers.last().map_or(1, |last| last + 1);
                    NUMBER.fetch_max(next, Ordering::Relaxed);
                    *kept = Some(numbers);
                }
                Err(error) => log::error!("what was not sent: {error:#}"),
            }
        }
        kept.as_mut()
    }

    /// Writes it down, in the place of the one with the number `before`.
    async fn write_down(&self, note: &Note, before: Option<u64>) -> Result<u64> {
        let mut kept = self.unsent.0.lock().await;
        let numbers = self.numbers(&mut kept).await.context("there is no list of them")?;
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        self.put(&place(number), note).await?;
        let mut with = numbers.clone();
        with.insert(number);
        if let Some(before) = before {
            with.remove(&before);
        }
        self.put(ALL, &with).await?;
        *numbers = with;
        if let Some(before) = before
            && let Err(error) = self.remove(&place(before)).await
        {
            log::warn!("removing what is written down elsewhere: {error:#}");
        }
        Ok(number)
    }

    /// The same, or says that it could not be done. It is still sent, but is lost if the app ends
    /// before that.
    pub async fn note(&self, what: &Unsent, before: Option<u64>) -> u64 {
        self.write_down(&Note::from(what), before).await.unwrap_or_else(|error| {
            log::error!("keeping what is to be sent: {error:#}");
            self.desk.trouble(words::error(&error));
            // What is there is still under that, and goes when this one does.
            if let Some(before) = before {
                return before;
            }
            // One that nothing on the disk has, also when it is not known what is there.
            NUMBER.fetch_max(now() * 1000, Ordering::Relaxed);
            NUMBER.fetch_add(1, Ordering::Relaxed)
        })
    }

    /// It is in line, or somebody let it be.
    pub async fn let_go(&self, number: u64) -> Result<()> {
        let mut kept = self.unsent.0.lock().await;
        let numbers = self.numbers(&mut kept).await.context("there is no list of them")?;
        let mut without = numbers.clone();
        if without.remove(&number) {
            self.put(ALL, &without).await?;
            *numbers = without;
            self.remove(&place(number)).await?;
        }
        Ok(())
    }

    /// Goes back to whoever wrote it. `before` is the number it has on the disk.
    pub async fn give_back(&self, what: Unsent, before: u64) {
        // First, or it could be let go of before it is there.
        let number = self.note(&what, Some(before)).await;
        self.desk.change(|view| Arc::make_mut(&mut view.unsent).push((number, what)));
    }

    /// Takes something out of what could not be sent. It is on the disk until [`House::let_go`].
    pub fn take_unsent(&self, number: u64) -> Option<Unsent> {
        self.desk.change(|view| {
            let at = view.unsent.iter().position(|(other, _)| *other == number)?;
            Some(Arc::make_mut(&mut view.unsent).remove(at).1)
        })
    }

    /// Whether something that was written in this chat came back.
    pub fn has_unsent(&self, chat: &ChatId) -> bool {
        let view = self.desk.view.lock().unwrap();
        view.unsent.iter().any(|(_, what)| what.chat == *chat)
    }

    /// Whether nothing at all is left of it, also nothing that cannot be read.
    pub async fn none_unsent(&self) -> bool {
        let mut kept = self.unsent.0.lock().await;
        let none = self.numbers(&mut kept).await.is_some_and(|numbers| numbers.is_empty());
        none && self.desk.view.lock().unwrap().unsent.is_empty()
    }
}
