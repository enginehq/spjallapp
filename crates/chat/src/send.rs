//! Saying things in the open chat.

use crate::account::House;
use anyhow::{Context, Result, ensure};
use matrix_sdk::attachment::{AttachmentInfo, BaseFileInfo, BaseImageInfo};
use matrix_sdk::room::edit::EditedContent;
use matrix_sdk::ruma::events::Mentions;
use matrix_sdk::ruma::events::room::message::{
    MessageType, RoomMessageEventContent, RoomMessageEventContentWithoutRelation,
    TextMessageEventContent,
};
use matrix_sdk::ruma::{OwnedEventId, UInt, UserId};
use matrix_sdk_ui::timeline::{
    AttachmentConfig, AttachmentSource, SendTarget, TimelineItemContent,
};
use spjalla_model::{LineId, View};
use std::path::PathBuf;

impl House {
    async fn event_on(&self, line: &LineId) -> Result<matrix_sdk_ui::timeline::EventTimelineItem> {
        let open = self.open.lock().await;
        open.as_ref().context("no chat is open")?.find(line)
    }

    async fn answered(&self, reply: Option<LineId>) -> Result<Option<OwnedEventId>> {
        let Some(line) = reply else { return Ok(None) };
        let event = self.event_on(&line).await?;
        Ok(event.event_id().map(ToOwned::to_owned))
    }

    pub async fn say(&self, text: &str, reply: Option<LineId>) -> Result<()> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        let timeline = self.timeline().await?;
        let content = content(text, mentioned(text, &self.desk.view.lock().unwrap()));
        match self.answered(reply).await? {
            Some(event) => {
                timeline
                    .send_reply(RoomMessageEventContentWithoutRelation::from(content), event)
                    .await?
            }
            None => timeline.send(content.into()).await?,
        };
        Ok(())
    }

    pub async fn send_files(
        &self,
        paths: Vec<PathBuf>,
        caption: Option<String>,
        reply: Option<LineId>,
    ) -> Result<()> {
        let mut caption = caption;
        let mut reply = reply;
        for path in paths {
            let name = path
                .file_name()
                .context("that is not a file")?
                .to_string_lossy()
                .into_owned();
            let bytes = tokio::fs::read(&path)
                .await
                .with_context(|| format!("{} could not be read", path.display()))?;
            // The words and the answer belong to the first one.
            self.send_bytes(bytes, name, caption.take(), reply.take())
                .await?;
        }
        Ok(())
    }

    pub async fn send_bytes(
        &self,
        bytes: Vec<u8>,
        name: String,
        caption: Option<String>,
        reply: Option<LineId>,
    ) -> Result<()> {
        // Sending it only to be refused would take as long.
        if let Ok(most) = self.client.load_or_fetch_max_upload_size().await {
            ensure!(
                bytes.len() as u64 <= u64::from(most),
                "{}",
                self.desk.words.too_big()
            );
        }
        let kind = mime_guess::from_path(&name).first_or_octet_stream();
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
        } else {
            AttachmentInfo::File(BaseFileInfo { size })
        };
        let bytes = if kind == mime_guess::mime::IMAGE_JPEG {
            crate::jpeg::without_whereabouts(bytes)
        } else {
            bytes
        };
        let caption = caption.filter(|text| !text.trim().is_empty());
        let config = AttachmentConfig {
            info: Some(info),
            mentions: caption
                .as_ref()
                .and_then(|text| mentioned(text, &self.desk.view.lock().unwrap())),
            caption: caption.map(TextMessageEventContent::markdown),
            in_reply_to: self.answered(reply).await?,
            ..Default::default()
        };
        let source = AttachmentSource::Data {
            bytes,
            filename: name,
        };
        self.timeline()
            .await?
            .send_attachment(source, kind, config)
            .use_send_queue()
            .await?;
        Ok(())
    }

    pub async fn edit(&self, line: &LineId, text: &str) -> Result<()> {
        let event = self.event_on(line).await?;
        let mentions = mentioned(text, &self.desk.view.lock().unwrap());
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
        self.timeline()
            .await?
            .edit(&event.identifier(), new)
            .await?;
        Ok(())
    }

    pub async fn react(&self, line: &LineId, key: &str) -> Result<()> {
        let event = self.event_on(line).await?;
        self.timeline()
            .await?
            .toggle_reaction(&event.identifier(), key)
            .await?;
        Ok(())
    }

    pub async fn delete(&self, line: &LineId) -> Result<()> {
        let event = self.event_on(line).await?;
        self.timeline()
            .await?
            .redact(&event.identifier(), None)
            .await?;
        Ok(())
    }

    pub async fn again(&self, line: &LineId) -> Result<()> {
        let event = self.event_on(line).await?;
        let timeline = self.timeline().await?;
        for target in [SendTarget::Event, SendTarget::Edit, SendTarget::Redaction] {
            timeline.retry_send(&event.identifier(), target).await?;
        }
        Ok(())
    }
}

fn has_file(content: &TimelineItemContent) -> bool {
    content.as_message().is_some_and(|message| {
        matches!(
            message.msgtype(),
            MessageType::Image(_)
                | MessageType::Video(_)
                | MessageType::Audio(_)
                | MessageType::File(_)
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
fn mentioned(text: &str, view: &View) -> Option<Mentions> {
    let open = view.open.as_ref()?;
    let ids: Vec<_> = open
        .members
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
        assert!(names("hæ @Þórdís Ósk!", "Þórdís Ósk"));
        assert!(!names("@Annabel, look", "Anna"));
        assert!(!names("Anna, look", "Anna"));
        assert!(!names("@", ""));
    }
}
