//! Saying things in the open chat.

use crate::account::House;
use crate::open::{Here, named};
use crate::unsent::{NAME, Together, name, one, went};
use crate::{movie, words};
use anyhow::{Context, Result, ensure};
use matrix_sdk::attachment::{
    AttachmentInfo, BaseAudioInfo, BaseFileInfo, BaseImageInfo, BaseVideoInfo,
};
use matrix_sdk::room::edit::EditedContent;
use matrix_sdk::room::reply::{EnforceThread, Reply};
use matrix_sdk::ruma::events::Mentions;
use matrix_sdk::ruma::events::room::message::{
    AddMentions, MessageType, RoomMessageEventContent, TextMessageEventContent,
};
use matrix_sdk::ruma::{OwnedEventId, RoomId, UInt, UserId};
use matrix_sdk::{ComposerDraft, ComposerDraftType, RoomState};
use matrix_sdk_ui::timeline::{
    AttachmentConfig, AttachmentSource, EventSendState, EventTimelineItem, GalleryConfig,
    GalleryItemInfo, SendTarget, TimelineItemContent,
};
use spjallapp_model::{ChatId, LineId, Member, Unsent};
use std::path::Path;
use std::time::Duration;

impl House {
    /// In the SDK's store, which is encrypted.
    pub async fn keep_draft(&self, chat: &ChatId, text: String) -> Result<()> {
        let room = self.client.get_room(&RoomId::parse(&*chat.0)?).context("no such chat")?;
        if text.is_empty() {
            return Ok(room.clear_composer_draft(None).await?);
        }
        let draft = ComposerDraft {
            plain_text: text,
            html_text: None,
            draft_type: ComposerDraftType::NewMessage,
            attachments: vec![],
        };
        Ok(room.save_composer_draft(draft, None).await?)
    }
}

impl Here {
    async fn answered(&self, reply: Option<&LineId>) -> Result<Option<OwnedEventId>> {
        let Some(line) = reply else { return Ok(None) };
        if let Some(event) = named(line) {
            return Ok(Some(event));
        }
        Ok(self.find(line).await?.event_id().map(ToOwned::to_owned))
    }

    /// Puts all of it in line to be sent, in its order, and takes it out of
    /// `what` as it goes.
    /// `number` is the one that it has on the disk.
    pub async fn send(&self, what: &mut Unsent, number: u64) -> Result<()> {
        if let (Some(line), Some(text)) = (&what.edit, &what.text) {
            return self.edit(line, text).await;
        }
        // Before the first one goes, so that not only a part of them does.
        for path in &what.files {
            let about = tokio::fs::metadata(path).await.with_context(|| unreadable(path))?;
            ensure!(about.is_file(), unreadable(path));
            self.fits(about.len())?;
        }
        // Pictures and videos go first: they are shown together.
        what.pictures.sort_by_key(|it| !is_shown(&it.name));
        what.files.sort_by_key(|path| !name(path).is_some_and(|name| is_shown(&name)));
        // Now, because the line may be gone when the first file has been read.
        let mut reply = self.answered(what.reply.as_ref()).await?;
        // Or it would be there again, or all of the files, if the app ends when it is in line.
        let house = self.house();
        while !what.pictures.is_empty() || !what.files.is_empty() {
            let together = together(what).await;
            let mut files = Vec::new();
            for it in &what.pictures[..together.0] {
                files.push(self.file(it.bytes.clone(), it.name.clone())?);
            }
            let paths = what.files[..together.1].to_vec();
            for path in &paths {
                let name = name(path).context("that is not a file")?;
                let bytes = tokio::fs::read(path).await.with_context(|| unreadable(path))?;
                files.push(self.file(bytes, name)?);
            }
            let going = house.begin(number, what, together).await?;
            self.send_files(files, what.text.as_deref(), reply.take(), going).await?;
            went(what, together);
            house.went(number, what).await?;
            paths.iter().for_each(|path| spjallapp_model::photo_is_sent(path));
        }
        if let Some(text) = &what.text {
            let going = house.begin(number, what, (0, 0)).await?;
            self.say(text, reply, going).await?;
            what.text = None;
        }
        Ok(())
    }

    async fn say(&self, text: &str, reply: Option<OwnedEventId>, going: String) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        let timeline = self.timeline();
        let content = content(text, mentioned(text, &self.members()));
        let content = match reply {
            Some(event_id) => {
                let reply = Reply {
                    event_id,
                    enforce_thread: EnforceThread::MaybeThreaded,
                    add_mentions: AddMentions::Yes,
                };
                self.room().make_reply_event(content.into(), reply).await?
            }
            None => content,
        };
        let name = serde_json::Map::from_iter([(NAME.to_owned(), going.into())]);
        timeline.send_with_extra_content(content.into(), Some(name)).await?;
        Ok(())
    }

    /// Sending it only to be refused would take as long. When the server has not said yet how much it
    /// takes, the SDK finds out before it uploads: this must not wait for a server that may be away,
    /// because until it is in line to be sent it is lost when the app is closed.
    fn fits(&self, bytes: u64) -> Result<()> {
        let house = self.house();
        let fits = house.largest.get().is_none_or(|most| bytes <= *most);
        ensure!(fits, "{}", words::too_big());
        Ok(())
    }

    /// What is said about a file, and the file without the place where it was made.
    fn file(&self, bytes: Vec<u8>, name: String) -> Result<GalleryItemInfo> {
        self.fits(bytes.len() as u64)?;
        let kind = mime_guess::from_path(&name).first_or_octet_stream();
        let mut bytes = if kind == mime_guess::mime::IMAGE_JPEG {
            crate::jpeg::without_whereabouts(bytes)
        } else {
            bytes
        };
        let film = matches!(kind.type_().as_str(), "video" | "audio");
        let about = if film { movie::without_whereabouts(&mut bytes) } else { Default::default() };
        let size = UInt::try_from(bytes.len()).ok();
        let info = if kind.type_() == "image" {
            let pixels = imagesize::blob_size(&bytes).ok();
            let number = |n: usize| UInt::try_from(n).ok();
            AttachmentInfo::Image(BaseImageInfo {
                width: pixels.and_then(|it| number(it.width)),
                height: pixels.and_then(|it| number(it.height)),
                size,
                ..Default::default()
            })
        } else if kind.type_() == "video" {
            AttachmentInfo::Video(BaseVideoInfo {
                duration: about.millis.map(Duration::from_millis),
                width: about.size.map(|(width, _)| width.into()),
                height: about.size.map(|(_, height)| height.into()),
                size,
                ..Default::default()
            })
        } else if kind.type_() == "audio" {
            AttachmentInfo::Audio(BaseAudioInfo {
                duration: about.millis.map(Duration::from_millis),
                size,
                ..Default::default()
            })
        } else {
            AttachmentInfo::File(BaseFileInfo { size })
        };
        Ok(GalleryItemInfo {
            source: AttachmentSource::Data { bytes, filename: name },
            content_type: kind,
            attachment_info: info,
            caption: None,
            thumbnail: None,
            extra_content: None,
        })
    }

    /// One, or several in one message.
    async fn send_files(
        &self,
        mut files: Vec<GalleryItemInfo>,
        caption: Option<&str>,
        reply: Option<OwnedEventId>,
        going: String,
    ) -> Result<()> {
        let caption = caption.filter(|text| !text.trim().is_empty());
        let mentions = caption.and_then(|text| mentioned(text, &self.members()));
        let caption = caption.map(TextMessageEventContent::markdown);
        if files.len() > 1 {
            let album = GalleryConfig::new()
                .txn_id(going.into())
                .caption(caption)
                .mentions(mentions)
                .in_reply_to(reply);
            let album = files.into_iter().fold(album, GalleryConfig::add_item);
            self.timeline().send_gallery(album).await?;
            return Ok(());
        }
        let file = files.pop().context("there is nothing to send")?;
        let config = AttachmentConfig {
            info: Some(file.attachment_info),
            mentions,
            caption,
            in_reply_to: reply,
            txn_id: Some(going.into()),
            ..Default::default()
        };
        let sending = self.timeline().send_attachment(file.source, file.content_type, config);
        sending.use_send_queue().await?;
        Ok(())
    }

    async fn edit(&self, line: &LineId, text: &str) -> Result<()> {
        let event = self.find(line).await?;
        let mentions = mentioned(text, &self.members());
        let new = match event.content() {
            TimelineItemContent::MsgLike(_) if has_file(event.content()) => {
                let caption = Some(text.trim())
                    .filter(|text| !text.is_empty())
                    .map(TextMessageEventContent::markdown);
                EditedContent::MediaCaption {
                    formatted_caption: caption.as_ref().and_then(|text| text.formatted.clone()),
                    caption: caption.map(|text| text.body),
                    mentions,
                }
            }
            _ => EditedContent::RoomMessage(content(text.trim(), mentions).into()),
        };
        self.timeline().edit(&event.identifier(), new).await?;
        Ok(())
    }

    /// Sends a message on to other chats. A file goes with it as it is: the server has it already, and
    /// the key to it is in the message.
    pub async fn forward(&self, line: &LineId, to: &[ChatId]) -> Result<()> {
        let event = self.find(line).await?;
        let said = event.content().as_message().context("this cannot be forwarded")?;
        // Whoever was named in it, or answered, need not be where it goes.
        let content = RoomMessageEventContent::new(said.msgtype().clone());
        let mut rooms = Vec::with_capacity(to.len());
        for chat in to {
            ensure!(
                !self.house().leaving.lock().unwrap().contains(chat),
                "{}",
                words::leaving_it()
            );
            let room = self.house().client.get_room(&RoomId::parse(&*chat.0)?);
            let room = room.context("no such chat")?;
            ensure!(room.state() == RoomState::Joined, "{}", words::not_in_it());
            // What somebody wrote to be read by few does not go where the server reads along.
            let sealed = room.latest_encryption_state().await?.is_encrypted();
            ensure!(sealed, "{}", words::goes_nowhere_open());
            rooms.push(room);
        }
        for room in rooms {
            let mark = serde_json::Map::from_iter([(FORWARDED.to_owned(), true.into())]);
            room.send_queue().send(content.clone().into()).with_extra_content(mark).await?;
        }
        Ok(())
    }

    pub async fn react(&self, line: &LineId, key: &str) -> Result<()> {
        let event = self.find(line).await?;
        self.timeline().toggle_reaction(&event.identifier(), key).await?;
        Ok(())
    }

    pub async fn delete(&self, line: &LineId) -> Result<()> {
        let event = self.find(line).await?;
        self.timeline().redact(&event.identifier(), None).await?;
        Ok(())
    }

    /// Sends what was refused once more: the message, a change of it or an answer to it.
    pub async fn again(&self, line: &LineId) -> Result<()> {
        let event = self.find(line).await?;
        for target in refused(&event, self.me()) {
            self.timeline().retry_send(&event.identifier(), target).await?;
        }
        Ok(())
    }

    /// Or lets it be, so that it does not hold up what comes after it.
    pub async fn give_up(&self, line: &LineId) -> Result<()> {
        let event = self.find(line).await?;
        for target in refused(&event, self.me()) {
            self.timeline().abort_send(&event.identifier(), target).await?;
        }
        Ok(())
    }
}

/// In a message that somebody else wrote somewhere else.
pub const FORWARDED: &str = "app.spjall.forwarded";

/// What of mine was refused on this line, and will not go by itself.
fn refused(event: &EventTimelineItem, me: &UserId) -> Vec<SendTarget> {
    let own = [
        (SendTarget::Event, event.send_state()),
        (SendTarget::Edit, event.edit_send_state()),
        (SendTarget::Redaction, event.redaction_send_state()),
    ];
    let own = own.into_iter().filter_map(|(target, state)| Some((target, state?)));
    let reactions =
        my_reactions(event, me).map(|(key, state)| (SendTarget::Reaction { key }, state));
    let refused = own.chain(reactions).filter(|(_, state)| {
        matches!(state, EventSendState::SendingFailed { is_recoverable: false, .. })
    });
    refused.map(|(target, _)| target).collect()
}

/// The reactions of mine that the server has not taken yet.
pub fn my_reactions<'a>(
    event: &'a EventTimelineItem,
    me: &'a UserId,
) -> impl Iterator<Item = (String, &'a EventSendState)> {
    event.reactions().iter().filter_map(move |(key, by)| {
        let state = by.get(me)?.send_state.as_ref()?;
        Some((key.clone(), state))
    })
}

/// As many as can be in one message: what is said about each has to fit in it.
const MOST: usize = 30;
/// All of a message is in memory when it is put in line.
const MOST_BYTES: u64 = 100 << 20;

fn is_shown(name: &str) -> bool {
    let kind = mime_guess::from_path(name).first_or_octet_stream();
    matches!(kind.type_().as_str(), "image" | "video")
}

/// How many of what is to be sent go in the next message: the pictures and videos at the front, or
/// one of anything else.
async fn together(what: &Unsent) -> Together {
    let (mut pictures, mut files, mut bytes) = (0, 0, 0);
    let fits = |count: usize, bytes: u64| count == 0 || count < MOST && bytes <= MOST_BYTES;
    for it in what.pictures.iter().take_while(|it| is_shown(&it.name)) {
        bytes += it.bytes.len() as u64;
        if !fits(pictures, bytes) {
            return (pictures, 0);
        }
        pictures += 1;
    }
    if pictures == what.pictures.len() {
        for path in &what.files {
            if !name(path).is_some_and(|name| is_shown(&name)) {
                break;
            }
            bytes += tokio::fs::metadata(path).await.map_or(0, |about| about.len());
            if !fits(pictures + files, bytes) {
                break;
            }
            files += 1;
        }
    }
    if (pictures, files) == (0, 0) { one(what) } else { (pictures, files) }
}

fn unreadable(path: &Path) -> String {
    format!("{} could not be read", path.display())
}

fn has_file(content: &TimelineItemContent) -> bool {
    content.as_message().is_some_and(|message| {
        matches!(
            message.msgtype(),
            MessageType::Image(_)
                | MessageType::Video(_)
                | MessageType::Audio(_)
                | MessageType::File(_)
                | MessageType::Gallery(_)
        )
    })
}

fn content(text: &str, mentions: Option<Mentions>) -> RoomMessageEventContent {
    let content = match text.strip_prefix("/me ") {
        Some(did) => RoomMessageEventContent::emote_markdown(did),
        None => RoomMessageEventContent::text_markdown(text),
    };
    match mentions {
        Some(mentions) => content.add_mentions(mentions),
        None => content,
    }
}

/// Who in the open chat is named in the text, as "@Anna".
fn mentioned(text: &str, members: &[Member]) -> Option<Mentions> {
    let ids: Vec<_> = members
        .iter()
        .filter(|member| names(text, &member.person.name))
        .filter_map(|member| UserId::parse(&*member.person.id.0).ok())
        .collect();
    (!ids.is_empty()).then(|| Mentions::with_user_ids(ids))
}

fn names(text: &str, name: &str) -> bool {
    !name.is_empty()
        && text.match_indices('@').any(|(at, _)| {
            text[at + 1..]
                .strip_prefix(name)
                .is_some_and(|rest| !rest.chars().next().is_some_and(char::is_alphanumeric))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_named_only_whole() {
        assert!(names("@Anna, look", "Anna"));
        assert!(names("look @Anna", "Anna"));
        assert!(names("hi @Þórdís Ósk!", "Þórdís Ósk"));
        assert!(!names("@Annabel, look", "Anna"));
        assert!(!names("Anna, look", "Anna"));
        assert!(!names("@", ""));
    }
}
