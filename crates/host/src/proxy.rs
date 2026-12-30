//! Who gets what is asked over the web.

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::Result;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::uri::PathAndQuery;
use axum::http::{Method, Request, StatusCode, Uri, Version};
use axum::response::{IntoResponse, Response};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::{TokioExecutor, TokioTimer};
use std::time::Duration;
use tower::ServiceExt;

use crate::patient::Sent;
use crate::places::Places;
use crate::push::{self, Push};

/// These are about one connection, and there are two of them here.
const ONE_CONNECTION: [HeaderName; 7] = [
    header::CONNECTION,
    header::PROXY_AUTHENTICATE,
    header::PROXY_AUTHORIZATION,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
];
/// What only this program may say to the ones behind it.
const OURS: [&str; 6] = [
    "forwarded",
    "keep-alive",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
    "x-real-ip",
];

/// Questions to the servers behind this that are not answered yet, and those of one address. An app
/// always has one open, which waits for messages.
const QUESTIONS: (usize, usize) = (4096, 512);
/// How long there may be nothing more of what somebody sends.
const PATIENCE: Duration = Duration::from_secs(30);
/// And of what one of our servers answers.
const WAITS: Duration = Duration::from_secs(5 * 60);
/// Of the chat server, what is only for other chat servers. It has nothing to do with any.
const FOR_SERVERS: [&str; 2] = ["/_matrix/federation/", "/_matrix/key/"];

/// Where an app says who is to be told of its messages.
const TELLS: &str = "/pushers/set";

pub struct Ways {
    /// What everybody calls this server.
    pub host: String,
    pub chat: Uri,
    pub links: Uri,
    pub calls: Router,
    /// Wakes phones, if somebody gave us a key for that.
    pub push: Option<Push>,
}

pub struct Proxy {
    ways: Ways,
    host: HeaderValue,
    client: Client<HttpConnector, Body>,
    questions: Arc<Places>,
}

impl Proxy {
    pub fn new(ways: Ways) -> Result<Self> {
        let mut connector = HttpConnector::new();
        connector.set_connect_timeout(Some(Duration::from_secs(5)));
        connector.set_nodelay(true);
        let client = Client::builder(TokioExecutor::new())
            .pool_timer(TokioTimer::new())
            .pool_idle_timeout(Duration::from_secs(20))
            .build(connector);
        let questions = Places::new(QUESTIONS.0, QUESTIONS.1);
        Ok(Self { host: HeaderValue::from_str(&ways.host)?, ways, client, questions })
    }

    pub async fn answer(&self, from: SocketAddr, mut request: Request<Body>) -> Response {
        let path = request.uri().path();
        if let Some(rest) = path.strip_prefix("/calls/") {
            let query = request.uri().query().map(|query| format!("?{query}"));
            let there = format!("/{rest}{}", query.unwrap_or_default());
            let Ok(there) = there.parse() else { return StatusCode::BAD_REQUEST.into_response() };
            *request.uri_mut() = there;
            return match self.ways.calls.clone().oneshot(request).await {
                Ok(answer) => answer,
                Err(never) => match never {},
            };
        }
        if path.starts_with("/call/") {
            let mut answer = self.pass(&self.ways.links, from, request).await;
            // Nobody in between can put another page in its place, not even when somebody types the
            // address without https.
            let year = HeaderValue::from_static("max-age=31536000");
            answer.headers_mut().insert(header::STRICT_TRANSPORT_SECURITY, year);
            return answer;
        }
        if FOR_SERVERS.iter().any(|start| path.starts_with(start)) {
            return StatusCode::NOT_FOUND.into_response();
        }
        if path == spjallapp_push::PATH {
            let (Some(push), Some(_place)) = (&self.ways.push, self.questions.take(from.ip()))
            else {
                return StatusCode::NOT_FOUND.into_response();
            };
            return push.answer(request).await;
        }
        if path.starts_with("/_matrix/") && path.ends_with(TELLS) {
            let (parts, body) = request.into_parts();
            let body = Body::new(Sent::new(body, PATIENCE, None));
            let Ok(asked) = to_bytes(body, 64 * 1024).await else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            let here = self.ways.push.as_ref();
            let here = here.map(|_| format!("https://{}{}", self.ways.host, spjallapp_push::PATH));
            if parts.method == Method::POST && !push::may_go(&asked, here.as_deref()) {
                let why = r#"{"errcode":"M_FORBIDDEN","error":"This server only tells phones through itself"}"#;
                let kind = [(header::CONTENT_TYPE, "application/json")];
                return (StatusCode::FORBIDDEN, kind, why).into_response();
            }
            let request = Request::from_parts(parts, Body::from(asked));
            return self.pass(&self.ways.chat, from, request).await;
        }
        if path.starts_with("/_matrix/") || path.starts_with("/.well-known/matrix/") {
            return self.pass(&self.ways.chat, from, request).await;
        }
        StatusCode::NOT_FOUND.into_response()
    }

    async fn pass(&self, to: &Uri, from: SocketAddr, mut request: Request<Body>) -> Response {
        let Some(place) = self.questions.take(from.ip()) else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let mut there = to.clone().into_parts();
        there.path_and_query =
            request.uri().path_and_query().cloned().or(Some(PathAndQuery::from_static("/")));
        let Ok(there) = Uri::from_parts(there) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        *request.uri_mut() = there;
        *request.version_mut() = Version::HTTP_11;
        let headers = request.headers_mut();
        only_for_both(headers);
        for name in OURS {
            headers.remove(name);
        }
        let ip = HeaderValue::from_str(&from.ip().to_canonical().to_string());
        headers.insert("x-forwarded-for", ip.expect("an address has only plain letters"));
        headers.insert("x-forwarded-proto", HeaderValue::from_static("https"));
        headers.insert(header::HOST, self.host.clone());
        let request = request.map(|body| Body::new(Sent::new(body, PATIENCE, None)));
        match self.client.request(request).await {
            Ok(mut answer) => {
                only_for_both(answer.headers_mut());
                *answer.version_mut() = Version::HTTP_11;
                // It counts until they have all of it.
                answer.map(|body| Body::new(Sent::new(Body::new(body), WAITS, Some(place))))
            }
            Err(error) => {
                // Not the address that was asked for: that of a call is half of what it takes to
                // join it. Whoever goes away in the middle is no error.
                if error.is_connect() {
                    log::error!("{to} does not answer");
                }
                StatusCode::BAD_GATEWAY.into_response()
            }
        }
    }
}

/// Takes away what is only about the connection that it came over.
fn only_for_both(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|names| names.split(','))
        .filter_map(|name| name.trim().parse().ok())
        .collect();
    for name in named.iter().chain(&ONE_CONNECTION) {
        headers.remove(name);
    }
    headers.remove("keep-alive");
}
