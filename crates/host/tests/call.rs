//! A real call through the one port: with UDP, and where only TCP gets through.

use std::net::SocketAddr;
use std::time::Duration;

use livekit::options::TrackPublishOptions;
use livekit::prelude::*;
use livekit::webrtc::prelude::*;
use livekit::webrtc::video_source::native::NativeVideoSource;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use rcgen::{CertificateParams, KeyPair};
use spjallapp_host::{Authority, Host, Settings};

const SECRET: &str = "a secret that is long enough for this";

#[tokio::test(flavor = "multi_thread")]
async fn a_call_gets_through() {
    // LiveKit's client brings another one, and then neither is chosen by itself.
    rustls::crypto::aws_lc_rs::default_provider().install_default().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let state = folder.path().join("state");
    std::fs::create_dir_all(&state).unwrap();
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
    let now = std::time::SystemTime::now();
    params.not_before = now.into();
    params.not_after = (now + Duration::from_secs(1_000_000)).into();
    let certificate = params.self_signed(&key).unwrap().pem();
    std::fs::write(state.join("certificate.pem"), format!("{}{certificate}", key.serialize_pem()))
        .unwrap();
    let trusted = folder.path().join("trusted.pem");
    std::fs::write(&trusted, &certificate).unwrap();
    // LiveKit reads it when it first connects, and this is the only test in this program.
    unsafe { std::env::set_var("SSL_CERT_FILE", &trusted) };
    let page = folder.path().join("page");
    std::fs::create_dir_all(&page).unwrap();
    for name in ["index.html", "page.js", "worker.js", "style.css"] {
        std::fs::write(page.join(name), "x").unwrap();
    }

    let port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let listen = SocketAddr::from(([127, 0, 0, 1], port()));
    let mut settings = Settings {
        domain: "localhost".into(),
        address: [127, 0, 0, 1].into(),
        listen: vec![listen],
        port: listen.port(),
        health: ([127, 0, 0, 1], port()).into(),
        chat: "http://127.0.0.1:9".into(),
        page,
        state,
        call_key: "key".into(),
        call_secret: SECRET.into(),
        links: Default::default(),
        certificates: Authority {
            directory: "https://127.0.0.1:9/dir".into(),
            ..Authority::default()
        },
    };
    let host = Host::start(settings.clone()).await.unwrap();
    call(listen.port(), "udp").await;
    drop(host);

    // Everybody is told of a port that passes on TCP and nothing else.
    let only_tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    settings.port = only_tcp.local_addr().unwrap().port();
    settings.listen = vec![([127, 0, 0, 1], port()).into()];
    settings.health = ([127, 0, 0, 1], port()).into();
    let behind = settings.listen[0];
    tokio::spawn(async move {
        while let Ok((mut line, _)) = only_tcp.accept().await {
            tokio::spawn(async move {
                let mut there = tokio::net::TcpStream::connect(behind).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut line, &mut there).await;
            });
        }
    });
    let _host = Host::start(settings.clone()).await.unwrap();
    call(settings.port, "tcp").await;
}

/// Somebody shows a picture and somebody else sees it, over the kind of line that it should be.
async fn call(port: u16, kind: &str) {
    let room = made_room(port).await;
    let url = format!("wss://localhost:{port}/calls");
    let token = |who: &str| spjallapp_relay::permission("key", SECRET, &room, who).unwrap();
    let (anna, _events) =
        Room::connect(&url, &token("anna"), RoomOptions::default()).await.expect("anna");
    let (bjorn, mut events) =
        Room::connect(&url, &token("bjorn"), RoomOptions::default()).await.expect("bjorn");
    let source = NativeVideoSource::new(VideoResolution { width: 320, height: 240 }, false);
    let track =
        LocalVideoTrack::create_video_track("picture", RtcVideoSource::Native(source.clone()));
    let sending = tokio::spawn(async move {
        for i in 0u32.. {
            let mut buffer = I420Buffer::new(320, 240);
            buffer.data_mut().0.fill(i as u8);
            source.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buffer));
            tokio::time::sleep(Duration::from_millis(33)).await;
        }
    });
    anna.local_participant()
        .publish_track(LocalTrack::Video(track), TrackPublishOptions::default())
        .await
        .unwrap();
    let seen = async {
        loop {
            if let RoomEvent::TrackSubscribed { track: RemoteTrack::Video(track), .. } =
                events.recv().await.expect("bjorn is still in the call")
            {
                let mut pictures = NativeVideoStream::new(track.rtc_track());
                for _ in 0..30 {
                    futures_util::StreamExt::next(&mut pictures).await.expect("another picture");
                }
                return track;
            }
        }
    };
    let track = tokio::time::timeout(Duration::from_secs(20), seen)
        .await
        .unwrap_or_else(|_| panic!("nothing is seen over {kind}"));
    let stats = track.get_stats().await.unwrap();
    let line = stats.iter().find_map(|one| match one {
        livekit::webrtc::stats::RtcStats::RemoteCandidate(one) => {
            Some(one.remote_candidate.protocol.clone())
        }
        _ => None,
    });
    assert_eq!(line.as_deref(), Some(kind));
    sending.abort();
    anna.close().await.unwrap();
    bjorn.close().await.unwrap();
}

/// Only somebody who may do so makes rooms, which is what the chat server does.
async fn made_room(port: u16) -> String {
    let room = format!("room-{port}");
    let token = spjallapp_relay::permission_to_make_rooms("key", SECRET).unwrap();
    let made = reqwest::Client::builder()
        .no_proxy()
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap()
        .post(format!("https://localhost:{port}/calls/twirp/livekit.RoomService/CreateRoom"))
        .bearer_auth(token)
        .json(&serde_json::json!({ "name": room }))
        .send()
        .await
        .unwrap();
    assert_eq!(made.status(), 200);
    room
}
