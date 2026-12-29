//! Joining a room, and what happens in it.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use livekit::e2ee::{
    E2eeOptions, EncryptionType,
    key_provider::{KeyProvider, KeyProviderOptions},
};
use livekit::prelude::*;
use tokio::sync::mpsc;

use crate::keyed::Keyed;
use crate::publish::VideoKind;

/// Who joins what, and with which key.
#[derive(Clone)]
pub struct Join {
    pub url: String,
    /// The permission to be in one room under one name, from a server that knows who may join.
    pub token: String,
    /// The call's secret. It never goes to the server: it is shared between the people.
    pub key: String,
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

/// Every call begins with this.
pub(crate) async fn connect(
    url: &str,
    token: &str,
    options: RoomOptions,
) -> Result<(Room, mpsc::UnboundedReceiver<RoomEvent>)> {
    // Matrix brings one library that encrypts and LiveKit another, and with two of them rustls
    // panics at the first `wss://` until somebody says which. This one is Matrix's. An error means
    // that it was said already.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    Room::connect(url, token, options).await.context("joining the call")
}

impl Call {
    pub async fn join(join: Join) -> Result<(Self, mpsc::UnboundedReceiver<CallEvent>)> {
        if join.key.len() < 16 {
            bail!("the call's key must have at least 16 characters");
        }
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

        let (room, mut room_events) = connect(&join.url, &join.token, options).await?;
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
