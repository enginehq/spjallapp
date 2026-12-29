//! Joining a room, and what happens in it.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use livekit::e2ee::{
    E2eeOptions, EncryptionType,
    key_provider::{KeyProvider, KeyProviderOptions},
};
use livekit::prelude::*;
use livekit_api::access_token::{AccessToken, VideoGrants};
use tokio::sync::mpsc;

use crate::keyed::Keyed;
use crate::publish::VideoKind;

/// Who joins what, and with which key.
#[derive(Clone)]
pub struct Join {
    pub url: String,
    pub room: String,
    pub name: String,
    /// The call's secret. It never goes to the server: it is shared between the people.
    pub key: String,
    /// The server's API key and secret. Only the spike signs its own tokens; a real app gets
    /// them from a server that knows who may join.
    pub api_key: String,
    pub api_secret: String,
}

/// Someone else's camera or screen.
#[derive(Clone)]
pub struct RemoteVideo {
    pub who: String,
    pub kind: VideoKind,
    pub track: RemoteVideoTrack,
}

/// The same track of the same publication. After it was given up and taken again the publication
/// has another track, and the old one gives no more pictures.
impl PartialEq for RemoteVideo {
    fn eq(&self, other: &Self) -> bool {
        (&self.who, self.kind, self.id()) == (&other.who, other.kind, other.id())
    }
}

impl std::fmt::Debug for RemoteVideo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} of {} ({})", self.kind, self.who, self.id())
    }
}

impl RemoteVideo {
    /// Another one whenever the pictures come from another track.
    pub fn id(&self) -> String {
        format!("{}/{}", self.track.sid(), self.track.number())
    }

    /// How much of the video has come, whether or not it could be decrypted.
    pub async fn bytes(&self) -> u64 {
        let stats = self.track.get_stats().await.unwrap_or_default();
        let bytes = stats.into_iter().map(|s| match s {
            livekit::webrtc::stats::RtcStats::InboundRtp(r) => r.inbound.bytes_received,
            _ => 0,
        });
        bytes.sum()
    }
}

pub enum CallEvent {
    Joined(String),
    Left(String),
    Video(RemoteVideo),
    VideoEnded {
        who: String,
        kind: VideoKind,
    },
    /// Whether what `who` sends could be decrypted.
    Encryption {
        who: String,
        ok: bool,
    },
    Ended(String),
}

pub struct Call {
    pub(crate) room: Arc<Room>,
    /// Only with a key per person: see [`Call::sit`].
    pub(crate) keyed: Option<Arc<Keyed>>,
}

impl Call {
    pub async fn join(join: Join) -> Result<(Self, mpsc::UnboundedReceiver<CallEvent>)> {
        if join.key.len() < 16 {
            bail!("the call's key must have at least 16 characters");
        }
        let token = AccessToken::with_api_key(&join.api_key, &join.api_secret)
            .with_identity(&join.name)
            .with_name(&join.name)
            .with_grants(VideoGrants { room_join: true, room: join.room, ..Default::default() })
            .to_jwt()
            .context("signing the token")?;

        let mut options = RoomOptions::default();
        // Send only what someone watches.
        options.dynacast = true;
        options.encryption = Some(E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider: KeyProvider::with_shared_key(
                KeyProviderOptions::default(),
                join.key.into_bytes(),
            ),
        });

        let (room, mut room_events) =
            Room::connect(&join.url, &token, options).await.context("joining the call")?;
        room.e2ee_manager().set_enabled(true);

        let (tx, rx) = mpsc::unbounded_channel();
        for person in room.remote_participants().into_values() {
            let _ = tx.send(CallEvent::Joined(person.identity().to_string()));
        }
        tokio::spawn(async move {
            while let Some(event) = room_events.recv().await {
                if let Some(event) = translate(event)
                    && tx.send(event).is_err()
                {
                    break;
                }
            }
        });
        Ok((Self { room: Arc::new(room), keyed: None }, rx))
    }

    pub fn room(&self) -> &Room {
        &self.room
    }

    pub fn local(&self) -> LocalParticipant {
        self.room.local_participant()
    }

    pub async fn leave(&self) {
        if let Err(e) = self.room.close().await {
            log::warn!("leaving: {e}");
        }
    }
}

fn translate(event: RoomEvent) -> Option<CallEvent> {
    Some(match event {
        RoomEvent::ParticipantConnected(p) => CallEvent::Joined(p.identity().to_string()),
        RoomEvent::ParticipantDisconnected(p) => CallEvent::Left(p.identity().to_string()),
        RoomEvent::TrackSubscribed {
            track: RemoteTrack::Video(track),
            publication,
            participant,
        } => CallEvent::Video(RemoteVideo {
            who: participant.identity().to_string(),
            kind: VideoKind::of(publication.source()),
            track,
        }),
        RoomEvent::TrackUnsubscribed { track: RemoteTrack::Video(_), publication, participant } => {
            CallEvent::VideoEnded {
                who: participant.identity().to_string(),
                kind: VideoKind::of(publication.source()),
            }
        }
        RoomEvent::E2eeStateChanged { participant, state } => {
            use livekit::webrtc::native::frame_cryptor::EncryptionState as S;
            log::debug!("encryption of {}: {state:?}", participant.identity());
            match state {
                S::Ok => {
                    CallEvent::Encryption { who: participant.identity().to_string(), ok: true }
                }
                S::DecryptionFailed | S::MissingKey | S::InternalError | S::EncryptionFailed => {
                    CallEvent::Encryption { who: participant.identity().to_string(), ok: false }
                }
                _ => return None,
            }
        }
        RoomEvent::Disconnected { reason } => CallEvent::Ended(format!("{reason:?}")),
        _ => return None,
    })
}
