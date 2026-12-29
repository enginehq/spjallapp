//! The part of LiveKit's signalling that our app and our page use, written by hand: about a fifth
//! of it. Fields that nobody reads are left out, which protobuf allows. The tests compare it with
//! LiveKit's own.

use prost::{Enumeration, Message, Oneof};
use std::collections::HashMap;

#[derive(Clone, PartialEq, Message)]
pub struct WrappedJoinRequest {
    /// 1 is gzip.
    #[prost(int32, tag = "1")]
    pub compression: i32,
    #[prost(bytes = "vec", tag = "2")]
    pub join_request: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct JoinRequest {
    #[prost(message, optional, tag = "2")]
    pub connection_settings: Option<ConnectionSettings>,
    #[prost(message, repeated, tag = "5")]
    pub add_track_requests: Vec<AddTrackRequest>,
    #[prost(message, optional, tag = "6")]
    pub publisher_offer: Option<SessionDescription>,
    #[prost(bool, tag = "7")]
    pub reconnect: bool,
    #[prost(string, tag = "9")]
    pub participant_sid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct ConnectionSettings {
    #[prost(bool, tag = "1")]
    pub auto_subscribe: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct SignalRequest {
    #[prost(oneof = "Request", tags = "1, 3, 4, 5, 6, 7, 8, 14, 16")]
    pub message: Option<Request>,
}

#[derive(Clone, PartialEq, Oneof)]
pub enum Request {
    #[prost(message, tag = "1")]
    Offer(SessionDescription),
    #[prost(message, tag = "3")]
    Trickle(TrickleRequest),
    #[prost(message, tag = "4")]
    AddTrack(AddTrackRequest),
    #[prost(message, tag = "5")]
    Mute(MuteTrackRequest),
    #[prost(message, tag = "6")]
    Subscription(UpdateSubscription),
    #[prost(message, tag = "7")]
    TrackSetting(UpdateTrackSettings),
    #[prost(message, tag = "8")]
    Leave(LeaveRequest),
    #[prost(int64, tag = "14")]
    Ping(i64),
    #[prost(message, tag = "16")]
    PingReq(Ping),
}

#[derive(Clone, PartialEq, Message)]
pub struct SignalResponse {
    #[prost(
        oneof = "Response",
        tags = "1, 2, 4, 5, 6, 8, 9, 10, 14, 16, 17, 18, 19, 20, 22, 23, 25"
    )]
    pub message: Option<Response>,
}

#[derive(Clone, PartialEq, Oneof)]
pub enum Response {
    #[prost(message, tag = "1")]
    Join(JoinResponse),
    #[prost(message, tag = "2")]
    Answer(SessionDescription),
    #[prost(message, tag = "4")]
    Trickle(TrickleRequest),
    #[prost(message, tag = "5")]
    Update(ParticipantUpdate),
    #[prost(message, tag = "6")]
    TrackPublished(TrackPublishedResponse),
    #[prost(message, tag = "8")]
    Leave(LeaveRequest),
    #[prost(message, tag = "9")]
    Mute(MuteTrackRequest),
    #[prost(message, tag = "10")]
    SpeakersChanged(SpeakersChanged),
    #[prost(message, tag = "14")]
    SubscribedQuality(SubscribedQualityUpdate),
    #[prost(string, tag = "16")]
    RefreshToken(String),
    #[prost(message, tag = "17")]
    TrackUnpublished(TrackUnpublishedResponse),
    #[prost(int64, tag = "18")]
    Pong(i64),
    #[prost(message, tag = "19")]
    Reconnect(ReconnectResponse),
    #[prost(message, tag = "20")]
    PongResp(Pong),
    #[prost(message, tag = "22")]
    Refused(RequestResponse),
    #[prost(message, tag = "23")]
    TrackSubscribed(TrackSubscribed),
    #[prost(message, tag = "25")]
    MediaSections(MediaSectionsRequirement),
}

/// Why something that was asked is not done.
#[derive(Clone, PartialEq, Message)]
pub struct RequestResponse {
    #[prost(int32, tag = "2")]
    pub reason: i32,
    #[prost(message, optional, tag = "5")]
    pub add_track: Option<AddTrackRequest>,
}

pub const NOT_ALLOWED: i32 = 2;
pub const LIMIT_EXCEEDED: i32 = 3;

#[derive(Clone, PartialEq, Message)]
pub struct JoinResponse {
    #[prost(message, optional, tag = "1")]
    pub room: Option<Room>,
    #[prost(message, optional, tag = "2")]
    pub participant: Option<ParticipantInfo>,
    #[prost(message, repeated, tag = "3")]
    pub other_participants: Vec<ParticipantInfo>,
    #[prost(string, tag = "4")]
    pub server_version: String,
    #[prost(int32, tag = "10")]
    pub ping_timeout: i32,
    #[prost(int32, tag = "11")]
    pub ping_interval: i32,
    #[prost(message, optional, tag = "12")]
    pub server_info: Option<ServerInfo>,
    #[prost(bool, tag = "15")]
    pub fast_publish: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct ReconnectResponse {
    #[prost(message, optional, tag = "3")]
    pub server_info: Option<ServerInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ServerInfo {
    #[prost(string, tag = "2")]
    pub version: String,
    #[prost(int32, tag = "3")]
    pub protocol: i32,
}

#[derive(Clone, PartialEq, Message)]
pub struct Room {
    #[prost(string, tag = "1")]
    pub sid: String,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(uint32, tag = "4")]
    pub max_participants: u32,
    #[prost(int64, tag = "5")]
    pub creation_time: i64,
    #[prost(uint32, tag = "9")]
    pub num_participants: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct ParticipantInfo {
    #[prost(string, tag = "1")]
    pub sid: String,
    #[prost(string, tag = "2")]
    pub identity: String,
    #[prost(enumeration = "State", tag = "3")]
    pub state: i32,
    #[prost(message, repeated, tag = "4")]
    pub tracks: Vec<TrackInfo>,
    #[prost(string, tag = "5")]
    pub metadata: String,
    #[prost(int64, tag = "6")]
    pub joined_at: i64,
    #[prost(string, tag = "9")]
    pub name: String,
    #[prost(uint32, tag = "10")]
    pub version: u32,
    #[prost(message, optional, tag = "11")]
    pub permission: Option<Permission>,
    #[prost(bool, tag = "13")]
    pub is_publisher: bool,
    #[prost(map = "string, string", tag = "15")]
    pub attributes: HashMap<String, String>,
    #[prost(enumeration = "Reason", tag = "16")]
    pub disconnect_reason: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Enumeration)]
#[repr(i32)]
pub enum State {
    Joining = 0,
    Joined = 1,
    Active = 2,
    Disconnected = 3,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Joining => "JOINING",
            Self::Joined => "JOINED",
            Self::Active => "ACTIVE",
            Self::Disconnected => "DISCONNECTED",
        }
    }
}

#[derive(Clone, PartialEq, Message)]
pub struct Permission {
    #[prost(bool, tag = "1")]
    pub can_subscribe: bool,
    #[prost(bool, tag = "2")]
    pub can_publish: bool,
    #[prost(bool, tag = "3")]
    pub can_publish_data: bool,
    #[prost(enumeration = "Source", repeated, tag = "9")]
    pub can_publish_sources: Vec<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Enumeration)]
#[repr(i32)]
pub enum Source {
    Unknown = 0,
    Camera = 1,
    Microphone = 2,
    ScreenShare = 3,
    ScreenShareAudio = 4,
}

pub const AUDIO: i32 = 0;

#[derive(Clone, PartialEq, Message)]
pub struct TrackInfo {
    #[prost(string, tag = "1")]
    pub sid: String,
    #[prost(int32, tag = "2")]
    pub kind: i32,
    #[prost(string, tag = "3")]
    pub name: String,
    #[prost(bool, tag = "4")]
    pub muted: bool,
    #[prost(uint32, tag = "5")]
    pub width: u32,
    #[prost(uint32, tag = "6")]
    pub height: u32,
    #[prost(bool, tag = "7")]
    pub simulcast: bool,
    #[prost(bool, tag = "8")]
    pub disable_dtx: bool,
    #[prost(int32, tag = "9")]
    pub source: i32,
    #[prost(message, repeated, tag = "10")]
    pub layers: Vec<VideoLayer>,
    #[prost(string, tag = "11")]
    pub mime_type: String,
    #[prost(string, tag = "12")]
    pub mid: String,
    #[prost(message, repeated, tag = "13")]
    pub codecs: Vec<CodecInfo>,
    #[prost(bool, tag = "14")]
    pub stereo: bool,
    #[prost(bool, tag = "15")]
    pub disable_red: bool,
    #[prost(int32, tag = "16")]
    pub encryption: i32,
    #[prost(string, tag = "17")]
    pub stream: String,
    #[prost(int32, repeated, tag = "19")]
    pub audio_features: Vec<i32>,
    #[prost(int32, tag = "20")]
    pub backup_codec_policy: i32,
    #[prost(int32, repeated, tag = "21")]
    pub packet_trailer_features: Vec<i32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct CodecInfo {
    #[prost(string, tag = "1")]
    pub mime_type: String,
    #[prost(string, tag = "2")]
    pub mid: String,
    #[prost(string, tag = "3")]
    pub cid: String,
    #[prost(message, repeated, tag = "4")]
    pub layers: Vec<VideoLayer>,
}

#[derive(Clone, PartialEq, Message)]
pub struct VideoLayer {
    /// 0 is low, 1 medium and 2 high.
    #[prost(int32, tag = "1")]
    pub quality: i32,
    #[prost(uint32, tag = "2")]
    pub width: u32,
    #[prost(uint32, tag = "3")]
    pub height: u32,
    #[prost(uint32, tag = "4")]
    pub bitrate: u32,
    #[prost(uint32, tag = "5")]
    pub ssrc: u32,
    #[prost(int32, tag = "6")]
    pub spatial_layer: i32,
    #[prost(string, tag = "7")]
    pub rid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct AddTrackRequest {
    #[prost(string, tag = "1")]
    pub cid: String,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(int32, tag = "3")]
    pub kind: i32,
    #[prost(uint32, tag = "4")]
    pub width: u32,
    #[prost(uint32, tag = "5")]
    pub height: u32,
    #[prost(bool, tag = "6")]
    pub muted: bool,
    #[prost(bool, tag = "7")]
    pub disable_dtx: bool,
    #[prost(int32, tag = "8")]
    pub source: i32,
    #[prost(message, repeated, tag = "9")]
    pub layers: Vec<VideoLayer>,
    #[prost(message, repeated, tag = "10")]
    pub simulcast_codecs: Vec<WantedCodec>,
    #[prost(bool, tag = "12")]
    pub stereo: bool,
    #[prost(bool, tag = "13")]
    pub disable_red: bool,
    #[prost(int32, tag = "14")]
    pub encryption: i32,
    #[prost(string, tag = "15")]
    pub stream: String,
    #[prost(int32, tag = "16")]
    pub backup_codec_policy: i32,
    #[prost(int32, repeated, tag = "17")]
    pub audio_features: Vec<i32>,
    #[prost(int32, repeated, tag = "18")]
    pub packet_trailer_features: Vec<i32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct WantedCodec {
    #[prost(string, tag = "1")]
    pub codec: String,
    #[prost(string, tag = "2")]
    pub cid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct TrickleRequest {
    #[prost(string, tag = "1")]
    pub candidate_init: String,
    #[prost(bool, tag = "3")]
    pub is_final: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct MuteTrackRequest {
    #[prost(string, tag = "1")]
    pub sid: String,
    #[prost(bool, tag = "2")]
    pub muted: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct UpdateSubscription {
    #[prost(string, repeated, tag = "1")]
    pub track_sids: Vec<String>,
    #[prost(bool, tag = "2")]
    pub subscribe: bool,
    #[prost(message, repeated, tag = "3")]
    pub participant_tracks: Vec<ParticipantTracks>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ParticipantTracks {
    #[prost(string, repeated, tag = "2")]
    pub track_sids: Vec<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct UpdateTrackSettings {
    #[prost(string, repeated, tag = "1")]
    pub track_sids: Vec<String>,
    #[prost(bool, tag = "3")]
    pub disabled: bool,
    #[prost(int32, tag = "4")]
    pub quality: i32,
    #[prost(uint32, tag = "5")]
    pub width: u32,
    #[prost(uint32, tag = "6")]
    pub height: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct SessionDescription {
    #[prost(string, tag = "1")]
    pub kind: String,
    #[prost(string, tag = "2")]
    pub sdp: String,
    #[prost(uint32, tag = "3")]
    pub id: u32,
    #[prost(map = "string, string", tag = "4")]
    pub mid_to_track_id: HashMap<String, String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct ParticipantUpdate {
    #[prost(message, repeated, tag = "1")]
    pub participants: Vec<ParticipantInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SpeakersChanged {
    #[prost(message, repeated, tag = "1")]
    pub speakers: Vec<SpeakerInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SpeakerInfo {
    #[prost(string, tag = "1")]
    pub sid: String,
    #[prost(float, tag = "2")]
    pub level: f32,
    #[prost(bool, tag = "3")]
    pub active: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct LeaveRequest {
    #[prost(enumeration = "Reason", tag = "2")]
    pub reason: i32,
    #[prost(enumeration = "Action", tag = "3")]
    pub action: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Enumeration)]
#[repr(i32)]
pub enum Reason {
    Unknown = 0,
    ClientInitiated = 1,
    DuplicateIdentity = 2,
    ServerShutdown = 3,
    ParticipantRemoved = 4,
    RoomDeleted = 5,
    StateMismatch = 6,
    JoinFailure = 7,
    SignalClose = 9,
    ConnectionTimeout = 14,
}

/// What somebody who is told to leave should do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Enumeration)]
#[repr(i32)]
pub enum Action {
    Disconnect = 0,
    Resume = 1,
    Reconnect = 2,
}

#[derive(Clone, PartialEq, Message)]
pub struct TrackPublishedResponse {
    #[prost(string, tag = "1")]
    pub cid: String,
    #[prost(message, optional, tag = "2")]
    pub track: Option<TrackInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct TrackUnpublishedResponse {
    #[prost(string, tag = "1")]
    pub track_sid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct SubscribedQualityUpdate {
    #[prost(string, tag = "1")]
    pub track_sid: String,
    #[prost(message, repeated, tag = "2")]
    pub qualities: Vec<SubscribedQuality>,
    #[prost(message, repeated, tag = "3")]
    pub codecs: Vec<SubscribedCodec>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SubscribedQuality {
    #[prost(int32, tag = "1")]
    pub quality: i32,
    #[prost(bool, tag = "2")]
    pub enabled: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct SubscribedCodec {
    #[prost(string, tag = "1")]
    pub codec: String,
    #[prost(message, repeated, tag = "2")]
    pub qualities: Vec<SubscribedQuality>,
}

#[derive(Clone, PartialEq, Message)]
pub struct MediaSectionsRequirement {
    #[prost(uint32, tag = "1")]
    pub num_audios: u32,
    #[prost(uint32, tag = "2")]
    pub num_videos: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct Ping {
    #[prost(int64, tag = "1")]
    pub timestamp: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct Pong {
    #[prost(int64, tag = "1")]
    pub last_ping_timestamp: i64,
    #[prost(int64, tag = "2")]
    pub timestamp: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct TrackSubscribed {
    #[prost(string, tag = "1")]
    pub track_sid: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use livekit_protocol as theirs;

    /// Written by one side and read by the other, nothing that both know may be lost or land
    /// somewhere else: so theirs, read and written again by ours, is what it was.
    fn same<Ours, Theirs>(message: Theirs)
    where
        Ours: Message + Default,
        Theirs: Message + Default + PartialEq + std::fmt::Debug,
    {
        let bytes = message.encode_to_vec();
        let ours = Ours::decode(bytes.as_slice()).unwrap();
        assert_eq!(Theirs::decode(ours.encode_to_vec().as_slice()).unwrap(), message);
    }

    fn request(message: theirs::signal_request::Message) {
        same::<SignalRequest, _>(theirs::SignalRequest { message: Some(message) });
    }

    fn response(message: theirs::signal_response::Message) {
        same::<SignalResponse, _>(theirs::SignalResponse { message: Some(message) });
    }

    fn layer() -> theirs::VideoLayer {
        theirs::VideoLayer {
            quality: 2,
            width: 3,
            height: 4,
            bitrate: 5,
            ssrc: 6,
            spatial_layer: 7,
            rid: "f".into(),
            ..Default::default()
        }
    }

    fn description() -> theirs::SessionDescription {
        theirs::SessionDescription {
            r#type: "offer".into(),
            sdp: "v=0".into(),
            id: 9,
            mid_to_track_id: [("1".to_owned(), "TR_x".to_owned())].into(),
        }
    }

    #[allow(deprecated)]
    fn add_track() -> theirs::AddTrackRequest {
        theirs::AddTrackRequest {
            cid: "cid".into(),
            name: "name".into(),
            r#type: 1,
            width: 2,
            height: 3,
            muted: true,
            disable_dtx: true,
            source: 3,
            layers: vec![layer()],
            simulcast_codecs: vec![theirs::SimulcastCodec {
                codec: "h265".into(),
                cid: "cid".into(),
                ..Default::default()
            }],
            stereo: true,
            disable_red: true,
            encryption: 1,
            stream: "screen".into(),
            backup_codec_policy: 1,
            audio_features: vec![1, 2],
            packet_trailer_features: vec![0, 1],
            ..Default::default()
        }
    }

    #[allow(deprecated)]
    fn track() -> theirs::TrackInfo {
        theirs::TrackInfo {
            sid: "TR_x".into(),
            r#type: 1,
            name: "name".into(),
            muted: true,
            width: 2,
            height: 3,
            simulcast: true,
            disable_dtx: true,
            source: 4,
            layers: vec![layer()],
            mime_type: "video/h265".into(),
            mid: "5".into(),
            codecs: vec![theirs::SimulcastCodecInfo {
                mime_type: "video/h265".into(),
                mid: "5".into(),
                cid: "cid".into(),
                layers: vec![layer()],
                ..Default::default()
            }],
            stereo: true,
            disable_red: true,
            encryption: 1,
            stream: "screen".into(),
            audio_features: vec![3],
            backup_codec_policy: 2,
            packet_trailer_features: vec![1],
            ..Default::default()
        }
    }

    fn person() -> theirs::ParticipantInfo {
        theirs::ParticipantInfo {
            sid: "PA_x".into(),
            identity: "@me:here".into(),
            state: 2,
            tracks: vec![track()],
            metadata: "more".into(),
            joined_at: 7,
            name: "Me".into(),
            version: 8,
            permission: Some(theirs::ParticipantPermission {
                can_subscribe: true,
                can_publish: true,
                can_publish_data: true,
                can_publish_sources: vec![1, 2],
                ..Default::default()
            }),
            is_publisher: true,
            attributes: [("a".to_owned(), "b".to_owned())].into(),
            disconnect_reason: 4,
            ..Default::default()
        }
    }

    #[test]
    fn what_clients_ask_is_understood() {
        use theirs::signal_request::Message as M;
        same::<WrappedJoinRequest, _>(theirs::WrappedJoinRequest {
            compression: 1,
            join_request: vec![1, 2],
        });
        same::<JoinRequest, _>(theirs::JoinRequest {
            connection_settings: Some(theirs::ConnectionSettings {
                auto_subscribe: true,
                ..Default::default()
            }),
            add_track_requests: vec![add_track()],
            publisher_offer: Some(description()),
            reconnect: true,
            participant_sid: "PA_x".into(),
            ..Default::default()
        });
        request(M::Offer(description()));
        request(M::AddTrack(add_track()));
        request(M::Mute(theirs::MuteTrackRequest { sid: "TR_x".into(), muted: true }));
        request(M::Subscription(theirs::UpdateSubscription {
            track_sids: vec!["TR_x".into()],
            subscribe: true,
            participant_tracks: vec![theirs::ParticipantTracks {
                track_sids: vec!["TR_y".into()],
                ..Default::default()
            }],
        }));
        request(M::TrackSetting(theirs::UpdateTrackSettings {
            track_sids: vec!["TR_x".into()],
            disabled: true,
            quality: 1,
            width: 2,
            height: 3,
            ..Default::default()
        }));
        request(M::Leave(theirs::LeaveRequest { reason: 1, action: 2, ..Default::default() }));
        request(M::Ping(7));
        request(M::PingReq(theirs::Ping { timestamp: 7, ..Default::default() }));
    }

    #[test]
    fn what_clients_are_told_is_what_is_meant() {
        use theirs::signal_response::Message as M;
        let info =
            || Some(theirs::ServerInfo { version: "1".into(), protocol: 17, ..Default::default() });
        response(M::Join(theirs::JoinResponse {
            room: Some(theirs::Room {
                sid: "RM_x".into(),
                name: "room".into(),
                max_participants: 3,
                creation_time: 4,
                num_participants: 5,
                ..Default::default()
            }),
            participant: Some(person()),
            other_participants: vec![person()],
            server_version: "1".into(),
            ping_timeout: 6,
            ping_interval: 7,
            server_info: info(),
            fast_publish: true,
            ..Default::default()
        }));
        response(M::Answer(description()));
        response(M::Update(theirs::ParticipantUpdate { participants: vec![person()] }));
        response(M::TrackPublished(theirs::TrackPublishedResponse {
            cid: "cid".into(),
            track: Some(track()),
        }));
        response(M::Leave(theirs::LeaveRequest { reason: 4, action: 2, ..Default::default() }));
        response(M::SpeakersChanged(theirs::SpeakersChanged {
            speakers: vec![theirs::SpeakerInfo { sid: "PA_x".into(), level: 0.5, active: true }],
        }));
        let quality = theirs::SubscribedQuality { quality: 2, enabled: true };
        #[allow(deprecated)]
        response(M::SubscribedQualityUpdate(theirs::SubscribedQualityUpdate {
            track_sid: "TR_x".into(),
            subscribed_qualities: vec![quality],
            subscribed_codecs: vec![theirs::SubscribedCodec {
                codec: "vp8".into(),
                qualities: vec![quality],
            }],
        }));
        response(M::RefreshToken("token".into()));
        response(M::Pong(7));
        response(M::Reconnect(theirs::ReconnectResponse {
            server_info: info(),
            ..Default::default()
        }));
        response(M::PongResp(theirs::Pong { last_ping_timestamp: 1, timestamp: 2 }));
        response(M::RequestResponse(theirs::RequestResponse {
            reason: theirs::request_response::Reason::NotAllowed.into(),
            request: Some(theirs::request_response::Request::AddTrack(theirs::AddTrackRequest {
                cid: "cid".into(),
                ..Default::default()
            })),
            ..Default::default()
        }));
        response(M::TrackSubscribed(theirs::TrackSubscribed { track_sid: "TR_x".into() }));
        response(M::MediaSectionsRequirement(theirs::MediaSectionsRequirement {
            num_audios: 1,
            num_videos: 2,
        }));
    }
}
