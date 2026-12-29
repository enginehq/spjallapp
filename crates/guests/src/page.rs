//! The page: a handful of files, read once when the service starts.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use axum::body::Bytes;
use axum::http::StatusCode;
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use flate2::Compression;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};

pub const FIRST: &str = "index.html";
/// Without any one of these nobody gets into a call.
const NEEDED: [&str; 4] = [FIRST, "page.js", "worker.js", "style.css"];

pub struct Page {
    files: HashMap<String, File>,
    headers: HeaderMap,
}

struct File {
    kind: &'static str,
    tag: HeaderValue,
    bytes: Bytes,
    /// The same, made smaller with gzip, and its own tag.
    small: Option<(HeaderValue, Bytes)>,
}

impl Page {
    /// `calls` is the call server, the only other place the page may talk to.
    pub fn read(folder: Option<&Path>, calls: &str) -> Result<Arc<Self>> {
        let files = match folder {
            Some(folder) => files(folder).with_context(|| format!("the page in {folder:?}"))?,
            None => HashMap::new(),
        };
        Ok(Arc::new(Self { files, headers: headers(calls)? }))
    }

    pub fn file(&self, name: &str, asked: &HeaderMap) -> Response {
        let Some(file) = self.files.get(name) else {
            return (StatusCode::NOT_FOUND, self.headers.clone(), "not here").into_response();
        };
        let mut headers = self.headers.clone();
        headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
        let reads = asked.get(header::ACCEPT_ENCODING).and_then(|all| all.to_str().ok());
        let reads = reads.is_some_and(|all| all.split(',').any(|one| one.trim() == "gzip"));
        let (tag, bytes) = match file.small.as_ref().filter(|_| reads) {
            Some((tag, bytes)) => {
                headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
                (tag, bytes)
            }
            None => (&file.tag, &file.bytes),
        };
        headers.insert(header::ETAG, tag.clone());
        if asked.get(header::IF_NONE_MATCH) == Some(tag) {
            return (StatusCode::NOT_MODIFIED, headers).into_response();
        }
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(file.kind));
        (headers, bytes.clone()).into_response()
    }
}

fn files(folder: &Path) -> Result<HashMap<String, File>> {
    let mut files = HashMap::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else { continue };
        let kind = match name.rsplit_once('.').map(|(_, end)| end) {
            Some("html") => "text/html; charset=utf-8",
            Some("js") => "text/javascript; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("svg") => "image/svg+xml",
            Some("txt") => "text/plain; charset=utf-8",
            _ => continue,
        };
        let bytes = std::fs::read(entry.path())?;
        let hash = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&bytes));
        let tag = HeaderValue::from_str(&format!("\"{hash}\""))?;
        let mut small = GzEncoder::new(Vec::new(), Compression::best());
        small.write_all(&bytes)?;
        let small = small.finish()?;
        let small = match small.len() < bytes.len() {
            true => Some((HeaderValue::from_str(&format!("\"{hash}-gzip\""))?, small.into())),
            false => None,
        };
        files.insert(name, File { kind, tag, bytes: bytes.into(), small });
    }
    // Better now than when somebody opens a link.
    for name in NEEDED {
        if files.get(name).is_none_or(|file| file.bytes.is_empty()) {
            bail!("{name} is missing");
        }
    }
    Ok(files)
}

/// Nothing from other hosts, nothing written into the page itself, nobody around it.
fn headers(calls: &str) -> Result<HeaderMap> {
    let url = reqwest::Url::parse(calls).with_context(|| format!("{calls:?} is no address"))?;
    let http = match url.scheme() {
        "wss" => "https",
        "ws" => "http",
        _ => bail!("{calls:?} must begin with wss://"),
    };
    let host = url.host_str().context("the call server has no name")?;
    let port = url.port().map(|port| format!(":{port}")).unwrap_or_default();
    // The call server is asked in both ways: first for a line, and why there is none after that.
    let calls = format!("{}://{host}{port} {http}://{host}{port}", url.scheme());
    let policy = format!(
        "default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self'; \
         img-src 'self'; connect-src 'self' {calls}; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'"
    );
    let mut headers = HeaderMap::new();
    let mut set = |name: HeaderName, value: &str| -> Result<()> {
        headers.insert(name, HeaderValue::from_str(value)?);
        Ok(())
    };
    set(header::CONTENT_SECURITY_POLICY, &policy)?;
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff")?;
    set(header::REFERRER_POLICY, "no-referrer")?;
    set(HeaderName::from_static("cross-origin-opener-policy"), "same-origin")?;
    set(HeaderName::from_static("cross-origin-resource-policy"), "same-origin")?;
    set(
        HeaderName::from_static("permissions-policy"),
        "camera=(self), microphone=(self), display-capture=(self), geolocation=(), payment=(), usb=()",
    )?;
    set(HeaderName::from_static("x-robots-tag"), "noindex")?;
    // Asked for each time, and only sent when it has changed: an old page with a new server is
    // worse than a moment's wait.
    set(header::CACHE_CONTROL, "no-cache")?;
    Ok(headers)
}
