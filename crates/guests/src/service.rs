//! What can be asked over the web, and by whom.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequest, FromRequestParts, Path, State};
use axum::http::StatusCode;
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::book::{Book, Refused};
use crate::calls::{Calls, random, room_of};
use crate::pace::Pace;
use crate::page::{FIRST, Page};
use crate::{Limits, Settings};

/// More than any question here needs.
const QUESTION: usize = 4 * 1024;
const NAME: usize = 40;
/// How often links that have run out are looked for, and what did not work is tried again.
const ROUND: Duration = Duration::from_secs(5);
/// How many calls are closed at a time. The call server may take seconds for each.
const AT_ONCE: usize = 16;

pub struct Service {
    book: Book,
    calls: Calls,
    page: Arc<Page>,
    /// Where people reach the call server.
    url: String,
    limits: Limits,
    behind_proxy: bool,
    joins: Pace,
    changes: Pace,
    /// Rooms that are being opened, and by how many. None is closed for good before that is done.
    opening: Mutex<HashMap<String, usize>>,
    /// Something is over, and people have to be put out.
    over: Notify,
    /// People were put out, which has to be written.
    closed: Notify,
}

/// Why something was not done. The page and the app have words for each.
enum No {
    /// There is no such link, or not any more. Which of the two is not said.
    Over,
    Full,
    TooFast,
    TooMany,
    /// The chat server does not know who this is.
    WhoAreYou,
    Unreadable,
    /// One of the other two servers did not answer as it should.
    TryAgain,
}

impl IntoResponse for No {
    fn into_response(self) -> Response {
        let (status, why) = match self {
            Self::Over => (StatusCode::NOT_FOUND, "over"),
            Self::Full => (StatusCode::CONFLICT, "full"),
            Self::TooFast => (StatusCode::TOO_MANY_REQUESTS, "too-fast"),
            Self::TooMany => (StatusCode::CONFLICT, "too-many-links"),
            Self::WhoAreYou => (StatusCode::UNAUTHORIZED, "who-are-you"),
            Self::Unreadable => (StatusCode::BAD_REQUEST, "unreadable"),
            Self::TryAgain => (StatusCode::BAD_GATEWAY, "try-again"),
        };
        let private = [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))];
        (status, private, Json(json!({ "error": why }))).into_response()
    }
}

/// For what goes wrong between the servers. None of these errors has an id or a token in it.
fn try_again(error: anyhow::Error) -> No {
    eprintln!("call links: {error:#}");
    No::TryAgain
}

type Answer = Result<Response, No>;

fn answer(value: Value) -> Answer {
    let private = [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))];
    Ok((private, Json(value)).into_response())
}

/// Where somebody asks from.
struct From(IpAddr);

impl FromRequestParts<Arc<Service>> for From {
    type Rejection = No;

    async fn from_request_parts(parts: &mut Parts, service: &Arc<Service>) -> Result<Self, No> {
        let there = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|there| there.0.ip());
        // Only the last address is by our own web server. The ones before it are what somebody said.
        let said = parts.headers.get_all("x-forwarded-for").iter().next_back();
        let said = said.and_then(|all| all.to_str().ok()?.rsplit(',').next()?.trim().parse().ok());
        let from = if service.behind_proxy { said.or(there) } else { there };
        from.map(Self).ok_or(No::Unreadable)
    }
}

/// A question as JSON. What is wrong with it is not said, nor written down.
struct Ask<T>(T);

impl<S: Send + Sync, T: serde::de::DeserializeOwned> FromRequest<S> for Ask<T> {
    type Rejection = No;

    async fn from_request(request: axum::extract::Request, state: &S) -> Result<Self, No> {
        let read: Result<Json<T>, JsonRejection> = Json::from_request(request, state).await;
        read.map(|Json(ask)| Self(ask)).map_err(|_| No::Unreadable)
    }
}

#[derive(Deserialize)]
struct Make {
    /// A Matrix OpenID token: it says who somebody is, and cannot do anything in their name.
    token: String,
    /// In seconds.
    lasts: u64,
}

#[derive(Deserialize)]
struct End {
    token: String,
    /// Without it all links of this person are ended.
    id: Option<String>,
}

#[derive(Deserialize)]
struct Look {
    id: String,
}

#[derive(Deserialize)]
struct Join {
    id: String,
    name: String,
}

impl Service {
    pub fn new(settings: Settings) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            book: Book::open(settings.state.clone())?,
            calls: Calls::new(&settings)?,
            page: Page::read(settings.page.as_deref(), &settings.calls)?,
            url: settings.calls,
            behind_proxy: settings.behind_proxy,
            joins: Pace::new(settings.limits.joins),
            changes: Pace::new(settings.limits.changes),
            limits: settings.limits,
            opening: Mutex::default(),
            over: Notify::new(),
            closed: Notify::new(),
        }))
    }

    pub async fn run(
        self: Arc<Self>,
        listener: TcpListener,
        mut stopped: watch::Receiver<()>,
    ) -> Result<()> {
        // Each on its own: a call that is over is closed on time, however slow the disk is.
        let rounds = [tokio::spawn(self.clone().clear()), tokio::spawn(self.clone().keep())];
        // The ids are in the body of a question and not in its address, which web servers like to
        // write into logs. Only the page itself has one there.
        let routes = Router::new()
            .route("/call/{id}", get(page))
            .route("/call/page/{file}", get(file))
            .route("/call/api/health", get(async || "well"))
            .route("/call/api/make", post(make))
            .route("/call/api/end", post(end))
            .route("/call/api/look", post(look))
            .route("/call/api/join", post(join))
            .layer(DefaultBodyLimit::max(QUESTION))
            .with_state(self.clone());
        let serve =
            axum::serve(listener, routes.into_make_service_with_connect_info::<SocketAddr>());
        tokio::select! {
            served = serve => served?,
            _ = stopped.changed() => {}
        }
        for round in rounds {
            round.abort();
        }
        self.book.save().await
    }

    /// Puts everybody out of the calls of links that are over. Tried until it works, also after a
    /// restart.
    async fn clear(self: Arc<Self>) {
        let mut round = tokio::time::interval(ROUND);
        let mut closing = JoinSet::new();
        let mut busy = HashSet::new();
        // Those that did not work, and when they are tried again. The others go before them.
        let mut again = HashMap::<String, Instant>::new();
        loop {
            let now = Instant::now();
            let opening = self.opening.lock().unwrap().clone();
            let turn = |room: &str| match again.get(room) {
                _ if busy.contains(room) || opening.contains_key(room) => None,
                Some(then) => (*then <= now).then_some(1),
                None => Some(0),
            };
            for room in self.book.over(AT_ONCE - busy.len(), turn) {
                busy.insert(room.clone());
                let service = self.clone();
                closing.spawn(async move { (service.calls.close(&room).await, room) });
            }
            let mut next = tokio::select! {
                () = self.over.notified() => None,
                _ = round.tick() => None,
                Some(closed) = closing.join_next() => Some(closed),
            };
            let mut gone = Vec::new();
            while let Some(closed) = next {
                let (closed, room) = closed.expect("closing a call does not panic");
                busy.remove(&room);
                again.remove(&room);
                match closed {
                    Ok(()) => gone.push(room),
                    Err(error) => {
                        eprintln!("call links: closing a call: {error:#}");
                        again.insert(room, Instant::now() + ROUND);
                    }
                }
                next = closing.try_join_next();
            }
            if !gone.is_empty() {
                self.book.forget(&gone);
                self.closed.notify_one();
            }
        }
    }

    /// Writes down which calls were closed, and what could not be written before.
    async fn keep(self: Arc<Self>) {
        let mut round = tokio::time::interval(ROUND);
        loop {
            tokio::select! {
                () = self.closed.notified() => {}
                _ = round.tick() => {}
            }
            if let Err(error) = self.book.save().await {
                eprintln!("call links: {error:#}");
            }
        }
    }

    async fn who(&self, token: &str) -> Result<String, No> {
        self.calls.who(token).await.map_err(try_again)?.ok_or(No::WhoAreYou)
    }
}

struct Opening<'a>(&'a Service, String);

impl<'a> Opening<'a> {
    fn new(service: &'a Service, room: &str) -> Self {
        *service.opening.lock().unwrap().entry(room.to_owned()).or_default() += 1;
        Self(service, room.to_owned())
    }
}

/// Also when whoever asked has gone.
impl Drop for Opening<'_> {
    fn drop(&mut self) {
        let mut opening = self.0.opening.lock().unwrap();
        if let Some(count) = opening.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                opening.remove(&self.1);
                drop(opening);
                self.0.over.notify_one();
            }
        }
    }
}

async fn page(State(service): State<Arc<Service>>, headers: HeaderMap) -> Response {
    // The same for every id, so that it says nothing about which there are.
    service.page.file(FIRST, &headers)
}

async fn file(
    State(service): State<Arc<Service>>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    service.page.file(&name, &headers)
}

async fn make(State(service): State<Arc<Service>>, from: From, Ask(ask): Ask<Make>) -> Answer {
    if !service.changes.allows(from.0) {
        return Err(No::TooFast);
    }
    if !(service.limits.shortest..=service.limits.longest).contains(&ask.lasts) {
        return Err(No::Unreadable);
    }
    let who = service.who(&ask.token).await?;
    let id = random::<16>().map_err(try_again)?;
    let lasts = Duration::from_secs(ask.lasts);
    match service.book.add(room_of(&id), &who, lasts, &service.limits).await {
        Ok(until) => answer(json!({ "id": id, "until": until })),
        Err(Refused::TooMany) => Err(No::TooMany),
        Err(Refused::NotWritten(error)) => Err(try_again(error)),
    }
}

async fn end(State(service): State<Arc<Service>>, from: From, Ask(ask): Ask<End>) -> Answer {
    if !service.changes.allows(from.0) {
        return Err(No::TooFast);
    }
    let who = service.who(&ask.token).await?;
    let room = ask.id.as_deref().map(room_of);
    let ended = service.book.end(&who, room.as_deref());
    service.over.notify_one();
    service.book.save().await.map_err(try_again)?;
    if ended == 0 && room.is_some() {
        // Also when it is somebody else's.
        return Err(No::Over);
    }
    answer(json!({ "ended": ended }))
}

async fn look(State(service): State<Arc<Service>>, from: From, Ask(ask): Ask<Look>) -> Answer {
    if !service.joins.allows(from.0) {
        return Err(No::TooFast);
    }
    let until = service.book.until(&room_of(&ask.id)).ok_or(No::Over)?;
    answer(json!({ "until": until }))
}

async fn join(State(service): State<Arc<Service>>, from: From, Ask(ask): Ask<Join>) -> Answer {
    if !service.joins.allows(from.0) {
        return Err(No::TooFast);
    }
    let name = name(&ask.name).ok_or(No::Unreadable)?;
    let room = room_of(&ask.id);
    // If it ends while it is opened, it is closed after that. So this comes before the look at it.
    let opening = Opening::new(&service, &room);
    let until = service.book.until(&room).ok_or(No::Over)?;
    // The call server makes no rooms by itself, and closes those that are empty for a while.
    let opened = service.calls.open(&room).await;
    drop(opening);
    service.book.until(&room).ok_or(No::Over)?;
    opened.map_err(try_again)?;
    let full = service.calls.is_full(&room).await;
    // That took a while as well, and nothing after it does. Whoever closes the call of a link that
    // is over closes this one too, as it was open before. It may be gone already, and then this is
    // why.
    service.book.until(&room).ok_or(No::Over)?;
    if full.map_err(try_again)? {
        return Err(No::Full);
    }
    let who = random::<16>().map_err(try_again)?;
    let token = service.calls.permission(&room, &who, &name).map_err(try_again)?;
    // How long is left does not depend on whether the other's clock is right.
    let left = until.saturating_sub(crate::book::now());
    answer(json!({ "url": service.url, "token": token, "who": who, "until": until, "left": left }))
}

/// A name as it is shown to the others: one line, not too long, and nothing in it that turns the
/// text around it or cannot be seen.
fn name(given: &str) -> Option<String> {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{00ad}')
    };
    let clean: String = given.chars().filter(|c| !hidden(*c)).collect();
    let name: String = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name.chars().take(NAME).collect();
    (!name.is_empty()).then(|| name.trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use super::name;

    #[test]
    fn names() {
        assert_eq!(name("  Anna\n Jónsdóttir ").as_deref(), Some("Anna Jónsdóttir"));
        assert_eq!(name("a\u{202e}b\u{0}").as_deref(), Some("ab"));
        assert_eq!(name(" \u{200b}\t"), None);
        assert_eq!(name(&"ö".repeat(100)).map(|name| name.chars().count()), Some(40));
    }
}
