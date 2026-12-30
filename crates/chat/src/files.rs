//! Pictures and files in messages: fetching, showing and sending them.

use crate::account::House;
use crate::words;
use anyhow::{Context, Result};
use matrix_sdk::media::{MediaFormat, MediaRequestParameters};
use matrix_sdk::ruma::OwnedMxcUri;
use matrix_sdk::ruma::events::room::MediaSource;
use spjallapp_model::{Media, MediaId};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

pub struct Files {
    /// Where each picture and file is, and the key to it.
    known: Mutex<HashMap<MediaId, MediaSource>>,
    /// Who may fetch a picture now.
    places: Semaphore,
}

/// How many pictures are fetched at the same time: a long list of chats has many.
const AT_ONCE: usize = 8;

impl Default for Files {
    fn default() -> Self {
        Self { known: Mutex::default(), places: Semaphore::new(AT_ONCE) }
    }
}

/// What is kept in memory of pictures that have been fetched. A window that
/// needs one that is gone asks for it again.
const IN_MEMORY: usize = 256 << 20;

impl Files {
    /// Remembers where a file is.
    pub fn note(&self, source: &MediaSource) -> MediaId {
        let uri = match source {
            MediaSource::Plain(uri) => uri,
            MediaSource::Encrypted(file) => &file.url,
        };
        let id = MediaId::from(uri.as_str());
        self.known.lock().unwrap().entry(id.clone()).or_insert_with(|| source.clone());
        id
    }

    /// A picture that everybody may see, such as the one of a person.
    pub fn plain(&self, uri: OwnedMxcUri) -> MediaId {
        self.note(&MediaSource::Plain(uri))
    }

    fn find(&self, id: &MediaId) -> Option<MediaSource> {
        self.known.lock().unwrap().get(id).cloned()
    }
}

impl House {
    /// `again` when what came before could not be read.
    pub async fn fetch(&self, id: MediaId, again: bool) {
        let loading = self.desk.change(|view| {
            let media = Arc::make_mut(&mut view.media);
            matches!(media.insert(id.clone(), Media::Loading), Some(Media::Loading))
        });
        if loading {
            return;
        }
        // It is never closed, so there is always a place in the end.
        let _place = self.files.places.acquire().await;
        let bytes = match again {
            true => self.fresh_bytes(&id).await,
            false => self.bytes(&id).await,
        };
        let got = match bytes {
            Ok(bytes) => Media::Ready(bytes.into()),
            Err(error) => {
                log::warn!("fetching {id}: {error:#}");
                Media::Failed(words::error(&error))
            }
        };
        self.desk.change(|view| {
            let media = Arc::make_mut(&mut view.media);
            make_room(media, &got);
            media.insert(id, got);
        });
    }

    fn request(&self, id: &MediaId) -> Result<MediaRequestParameters> {
        Ok(MediaRequestParameters {
            source: self.files.find(id).context("no such file")?,
            format: MediaFormat::File,
        })
    }

    /// From the server, whatever is on the disk.
    async fn fresh_bytes(&self, id: &MediaId) -> Result<Vec<u8>> {
        let request = self.request(id)?;
        let media = self.client.media();
        let bytes = media.get_media_content(&request, false).await?;
        // It is there, so the copy can go if that is what is broken.
        if !media.get_media_content(&request, true).await.is_ok_and(|copy| copy == bytes) {
            media.remove_media_content(&request).await?;
        }
        Ok(bytes)
    }

    async fn bytes(&self, id: &MediaId) -> Result<Vec<u8>> {
        let request = self.request(id)?;
        // The copy on disk is encrypted like everything else in the store.
        Ok(self.client.media().get_media_content(&request, true).await?)
    }

    pub async fn save(&self, id: &MediaId, to: PathBuf) -> Result<()> {
        let bytes = self.bytes(id).await?;
        tokio::fs::write(&to, bytes)
            .await
            .with_context(|| format!("{} could not be written", to.display()))
    }
}

/// Forgets pictures until `new` fits.
fn make_room(media: &mut HashMap<MediaId, Media>, new: &Media) {
    let size = |media: &Media| match media {
        Media::Ready(bytes) => bytes.len(),
        _ => 0,
    };
    let mut total = size(new) + media.values().map(size).sum::<usize>();
    if total <= IN_MEMORY {
        return;
    }
    media.retain(|_, media| {
        let keep = total <= IN_MEMORY || size(media) == 0;
        if !keep {
            total -= size(media);
        }
        keep
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_pictures_make_room_for_a_new_one() {
        let half: Media = Media::Ready(vec![0; IN_MEMORY / 2 + 1].into());
        let mut media = HashMap::from([("a".into(), half.clone()), ("b".into(), Media::Loading)]);
        make_room(&mut media, &half);
        assert!(!media.contains_key(&"a".into()));
        assert!(media.contains_key(&"b".into()));
    }
}
