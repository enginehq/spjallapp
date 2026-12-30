//! The whole program, with a made-up chat server behind it.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use axum::extract::Request;
use axum::http::HeaderMap;
use axum::routing::any;
use rcgen::{CertificateParams, KeyPair};
use spjallapp_host::{Authority, Host, Settings, healthy};
use tempfile::TempDir;

const DOMAIN: &str = "chat.example.com";

/// Says what it was asked, and holds on to nothing.
async fn chat() -> SocketAddr {
    let echo = async |request: Request| {
        let (parts, body) = request.into_parts();
        let get = |name: &str| {
            let all = parts.headers.get_all(name).iter();
            all.map(|value| value.to_str().unwrap().to_owned()).collect::<Vec<_>>().join("|")
        };
        let mut headers = HeaderMap::new();
        headers.insert("x-uri", parts.uri.to_string().parse().unwrap());
        for name in ["host", "x-forwarded-for", "x-forwarded-proto", "x-real-ip", "x-mine"] {
            headers.insert(name, get(name).parse().unwrap());
        }
        headers.insert("keep-alive", "timeout=5".parse().unwrap());
        (headers, axum::body::Body::new(body))
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = axum::Router::new().fallback(any(echo));
    tokio::spawn(async move { axum::serve(listener, app).await });
    address
}

async fn settings(folder: &Path) -> Settings {
    let page = folder.join("page");
    std::fs::create_dir_all(&page).unwrap();
    for name in ["index.html", "page.js", "worker.js", "style.css"] {
        std::fs::write(page.join(name), format!("this is {name}")).unwrap();
    }
    let port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    Settings {
        domain: DOMAIN.into(),
        address: [127, 0, 0, 1].into(),
        listen: vec![([127, 0, 0, 1], port()).into()],
        port: 443,
        health: ([127, 0, 0, 1], port()).into(),
        chat: format!("http://{}", chat().await),
        page,
        state: folder.join("state"),
        call_key: "key".into(),
        call_secret: "a secret that is long enough for this".into(),
        links: Default::default(),
        // Nobody is there: a test that gets here by mistake does not ask the real one.
        certificates: Authority {
            directory: "https://127.0.0.1:9/dir".into(),
            ..Authority::default()
        },
        apple: None,
    }
}

/// One that is there from the last time.
fn certificate(state: &Path, domain: &str) {
    std::fs::create_dir_all(state).unwrap();
    let key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(vec![domain.to_owned()]).unwrap();
    let now = std::time::SystemTime::now();
    params.not_before = now.into();
    params.not_after = (now + Duration::from_secs(1_000_000)).into();
    let pem = format!("{}{}", key.serialize_pem(), params.self_signed(&key).unwrap().pem());
    std::fs::write(state.join("certificate.pem"), pem).unwrap();
}

struct Running {
    host: Host,
    settings: Settings,
    _folder: TempDir,
}

impl Running {
    async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let settings = settings(folder.path()).await;
        certificate(&settings.state, DOMAIN);
        Self { host: Host::start(settings.clone()).await.unwrap(), settings, _folder: folder }
    }

    fn client(&self, old: bool) -> reqwest::Client {
        let client = client(self.host.listens[0]).tls_danger_accept_invalid_certs(true);
        if old { client.http1_only() } else { client }.build().unwrap()
    }
}

fn client(at: SocketAddr) -> reqwest::ClientBuilder {
    reqwest::Client::builder().no_proxy().resolve(DOMAIN, at).timeout(Duration::from_secs(5))
}

fn at(path: &str) -> String {
    format!("https://{DOMAIN}{path}")
}

#[tokio::test(flavor = "multi_thread")]
async fn somebody_else_brings_the_certificate() {
    let folder = tempfile::tempdir().unwrap();
    let mut settings = settings(folder.path()).await;
    settings.certificates.elsewhere = true;
    let _host = Host::start(settings.clone()).await.unwrap();
    assert!(healthy(&settings).is_err(), "there is none yet");
    certificate(&settings.state, "another.example.com");
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(healthy(&settings).is_err(), "that is for somebody else");
    certificate(&settings.state, DOMAIN);
    let start = Instant::now();
    while healthy(&settings).is_err() {
        assert!(start.elapsed() < Duration::from_secs(9), "nobody saw the new one");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_goes_where_it_belongs() {
    let running = Running::new().await;
    healthy(&running.settings).unwrap();
    for old in [true, false] {
        let client = running.client(old);
        let servers = ["/_matrix/federation/v1/version", "/_matrix/key/v2/server"];
        for path in servers.into_iter().chain([
            "/",
            "/_matrix",
            "/_tuwunel/livekit/webhook",
            "/call",
            "/calls",
            "/x?/call/",
        ]) {
            assert_eq!(client.get(at(path)).send().await.unwrap().status(), 404, "{path}");
        }
        let calls = client.get(at("/calls/")).send().await.unwrap();
        assert_eq!(calls.text().await.unwrap(), "OK");
        // That is for a web socket, and this is none.
        let calls = client.get(at("/calls/v1")).send().await.unwrap();
        assert!(calls.status().is_client_error() && calls.status() != 404, "{}", calls.status());
        let page = client.get(at("/call/page/page.js")).send().await.unwrap();
        assert_eq!(page.headers()["strict-transport-security"], "max-age=31536000");
        assert_eq!(page.text().await.unwrap(), "this is page.js");

        let said = client
            .post(at("/_matrix/client/a%2Fb/../c?d=e%20f"))
            .header("x-forwarded-for", "1.2.3.4")
            .header("x-real-ip", "1.2.3.4")
            .header("x-mine", "stays")
            .body("hello")
            .send()
            .await
            .unwrap();
        let version = if old { reqwest::Version::HTTP_11 } else { reqwest::Version::HTTP_2 };
        assert_eq!(said.version(), version);
        let headers = said.headers().clone();
        assert_eq!(headers["host"], DOMAIN);
        assert_eq!(headers["x-forwarded-for"], "127.0.0.1");
        assert_eq!(headers["x-forwarded-proto"], "https");
        assert_eq!(headers["x-real-ip"], "");
        assert_eq!(headers["x-mine"], "stays");
        assert!(!headers.contains_key("keep-alive") && !headers.contains_key("connection"));
        assert!(headers["x-uri"].to_str().unwrap().starts_with("/_matrix/client/"));
        assert!(headers["x-uri"].to_str().unwrap().ends_with("c?d=e%20f"));
        assert_eq!(said.text().await.unwrap(), "hello");
        let known = client.get(at("/.well-known/matrix/client")).send().await.unwrap();
        assert_eq!(known.headers()["x-uri"], "/.well-known/matrix/client");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn large_files_go_through() {
    let running = Running::new().await;
    let file: Vec<u8> = (0..50_000_000u32).map(|i| (i / 7) as u8).collect();
    for old in [true, false] {
        let client = running.client(old);
        let send = client.post(at("/_matrix/media/v3/upload")).body(file.clone()).send();
        let back = send.await.unwrap().bytes().await.unwrap();
        assert!(back == file, "{} bytes came back, or others", back.len());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chat_server_is_away() {
    let folder = tempfile::tempdir().unwrap();
    let mut settings = settings(folder.path()).await;
    settings.chat = "http://127.0.0.1:9".into();
    certificate(&settings.state, DOMAIN);
    let running =
        Running { host: Host::start(settings.clone()).await.unwrap(), settings, _folder: folder };
    let answer = running.client(false).get(at("/_matrix/client/versions")).send().await.unwrap();
    assert_eq!(answer.status(), 502);
}

#[tokio::test(flavor = "multi_thread")]
async fn strangers_hear_nothing() {
    let running = Running::new().await;
    let there = running.host.listens[0];
    // Another name, as of somebody who goes through all addresses.
    let other = reqwest::Client::builder()
        .no_proxy()
        .resolve("other.example.com", there)
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    assert!(other.get("https://other.example.com/").send().await.is_err());
    tokio::task::spawn_blocking(move || {
        // Not encrypted, and what looks like voice and video but is of nobody.
        for said in
            [b"GET / HTTP/1.1\r\n\r\n".to_vec(), vec![0; 200], [&[0, 20][..], &[0; 20]].concat()]
        {
            let mut line = TcpStream::connect(there).unwrap();
            line.set_read_timeout(Some(Duration::from_secs(12))).unwrap();
            line.write_all(&said).unwrap();
            let mut heard = Vec::new();
            // Being cut off is as good as an end.
            let _ = line.read_to_end(&mut heard);
            assert_eq!(heard, b"");
        }
    })
    .await
    .unwrap();
}

/// With Pebble, which Let's Encrypt makes for tests:
/// `go install github.com/letsencrypt/pebble/v2/cmd/...@latest`, and `SPJALLAPP_PEBBLE` is the folder
/// with both programs in it.
#[tokio::test(flavor = "multi_thread")]
async fn it_gets_its_certificate_by_itself() {
    let Some(programs) = std::env::var_os("SPJALLAPP_PEBBLE") else {
        eprintln!("skipped: there is no Pebble");
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let mut settings = settings(folder.path()).await;
    let port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (names, directory, manage) = (port(), port(), port());

    // Somebody has to vouch for Pebble itself.
    let root_key = KeyPair::generate().unwrap();
    let mut root = CertificateParams::new(vec![]).unwrap();
    root.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let root_file = folder.path().join("root.pem");
    std::fs::write(&root_file, root.self_signed(&root_key).unwrap().pem()).unwrap();
    let key = KeyPair::generate().unwrap();
    let issuer = rcgen::Issuer::new(root, root_key);
    let theirs = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
    let theirs = theirs.signed_by(&key, &issuer).unwrap();
    let file = |name: &str, text: String| {
        let file = folder.path().join(name);
        std::fs::write(&file, text).unwrap();
        file.to_str().unwrap().to_owned()
    };
    let config = serde_json::json!({ "pebble": {
        "listenAddress": format!("127.0.0.1:{directory}"),
        "managementListenAddress": format!("127.0.0.1:{manage}"),
        "certificate": file("theirs.pem", theirs.pem()),
        "privateKey": file("theirs.key", key.serialize_pem()),
        "httpPort": 1,
        "tlsPort": settings.listen[0].port(),
        "ocspResponderURL": "",
        "externalAccountBindingRequired": false,
        "profiles": { "default": { "description": "", "validityPeriod": 600 } },
    }});
    let config = file("pebble.json", config.to_string());

    struct Ends(std::process::Child);
    impl Drop for Ends {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let run = |program: &str, given: &[&str]| {
        let mut command = std::process::Command::new(Path::new(&programs).join(program));
        let log = std::fs::File::create(folder.path().join(program)).unwrap();
        command.args(given).stdout(log.try_clone().unwrap()).stderr(log);
        // It waits for up to 15 seconds otherwise, and refuses some good answers.
        command.env("PEBBLE_VA_NOSLEEP", "1");
        Ends(command.spawn().unwrap())
    };
    let names = format!("127.0.0.1:{names}");
    let off = ["-http01", "", "-https01", "", "-tlsalpn01", "", "-doh", "", "-defaultIPv6", ""];
    let manage_names = format!("127.0.0.1:{}", port());
    let _names = run(
        "pebble-challtestsrv",
        &[&off[..], &["-dnsserver", &names, "-management", &manage_names]].concat(),
    );
    let _pebble = run("pebble", &["-config", &config, "-dnsserver", &names]);
    let start = Instant::now();
    while TcpStream::connect(("127.0.0.1", directory)).is_err() {
        assert!(start.elapsed() < Duration::from_secs(10), "Pebble did not start");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    settings.certificates = Authority {
        directory: format!("https://localhost:{directory}/dir"),
        root: Some(root_file),
        ..Authority::default()
    };
    // The one from before the server had this name is of no use.
    certificate(&settings.state, "old.example.org");
    let host = Host::start(settings.clone()).await.unwrap();
    assert!(healthy(&settings).is_err());
    let start = Instant::now();
    while healthy(&settings).is_err() {
        if start.elapsed() > Duration::from_secs(20) {
            panic!("{}", std::fs::read_to_string(folder.path().join("pebble")).unwrap());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Pebble's own root is another one each time, and vouches for what it gave out.
    let root = client(([127, 0, 0, 1], manage).into())
        .tls_danger_accept_invalid_certs(true)
        .build()
        .unwrap()
        .get(format!("https://localhost:{manage}/roots/0"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let trusts = client(host.listens[0])
        .tls_certs_only([reqwest::Certificate::from_pem(&root).unwrap()])
        .build()
        .unwrap();
    assert_eq!(trusts.get(at("/calls/")).send().await.unwrap().text().await.unwrap(), "OK");

    // After a restart it has the same one, and asks nobody.
    let kept = std::fs::read(settings.state.join("certificate.pem")).unwrap();
    #[cfg(unix)]
    for name in ["certificate.pem", "account.json"] {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(settings.state.join(name)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    drop(host);
    drop(_pebble);
    let again = async {
        // The port is free when everything that had it has seen that it is over.
        loop {
            match Host::start(settings.clone()).await {
                Ok(host) => return host,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    };
    let _host = tokio::time::timeout(Duration::from_secs(5), again).await.unwrap();
    healthy(&settings).unwrap();
    assert_eq!(std::fs::read(settings.state.join("certificate.pem")).unwrap(), kept);
}
