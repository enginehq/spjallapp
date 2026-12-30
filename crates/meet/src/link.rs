//! Calls by link: `https://<server>/call/<id>#<secret>`. Whoever has the link can join, in the app
//! or in a browser, with or without an account.
//!
//! Such a call has nothing to do with a chat, and a chat's own calls are never opened to anybody
//! this way. The server (`crates/guests`) knows the id and lets people in. The secret stays with
//! those who have the link, and all keys come from it. The page for browsers is in `web/`, and
//! `web/test/keys.json` holds both to the same keys.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use futures_util::future::BoxFuture;
use hkdf::Hkdf;
use livekit::DisconnectReason;
use livekit::prelude::RoomEvent;
use livekit::webrtc::native::frame_cryptor::EncryptionState;
use matrix_sdk::Client;
use matrix_sdk::reqwest;
use matrix_sdk::ruma::api::client::account::request_openid_token;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use spjallapp_call::{Call, Keys, Profile, Scene, Seat};
use spjallapp_model::{ChatId, Millis, PersonId};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use url::{Host, Url};

use crate::media::Media;
use crate::ours::Ours;
use crate::view::{CallAsk, Current, Link, Somebody, Stage, Video};
use crate::work::{now, or_failed};

/// How long a link lasts when nobody says otherwise, and at most.
pub const A_DAY: Duration = Duration::from_secs(24 * 60 * 60);
pub const LONGEST: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long the servers are tried, at the start and when the connection is lost.
const PATIENCE: Duration = Duration::from_secs(40);
/// A name is not longer than this for the others, whatever their server says it is.
const NAME: usize = 40;
/// Our own name in what the app shows. For the call's server we have another one each time.
const ME: &str = "me";

/// A link to a call. It is as good as a key: whoever sees it can join and listen. So it shows
/// itself only when asked to, with [`CallLink::address`].
#[derive(Clone, PartialEq, Eq)]
pub struct CallLink {
    server: Url,
    id: String,
    secret: [u8; 32],
}

impl fmt::Debug for CallLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CallLink({})", self.server.host_str().unwrap_or_default())
    }
}

impl CallLink {
    /// Reads what somebody got sent; nothing when it is no call link, or not a whole one.
    pub fn read(text: &str) -> Option<Self> {
        let url = Url::parse(text.trim()).ok()?;
        let id = url.path().strip_prefix("/call/")?;
        let is_id = BASE64_URL_SAFE_NO_PAD.decode(id).is_ok_and(|bytes| bytes.len() == 16);
        let secret = BASE64_URL_SAFE_NO_PAD.decode(url.fragment()?).ok()?.try_into().ok()?;
        let (id, server) = (id.to_owned(), server(&url).ok()?);
        is_id.then_some(Self { server, id, secret })
    }

    /// The whole link, to send to somebody.
    pub fn address(&self) -> String {
        format!("{}call/{}#{}", self.server, self.id, BASE64_URL_SAFE_NO_PAD.encode(self.secret))
    }

    /// Stands for the call where the app wants a chat. It is no chat's id and cannot become one.
    pub fn chat(&self) -> ChatId {
        ChatId::from(format!("link {}", self.id).as_str())
    }

    /// The key that `who` sends under, by their name for the call's server. Everybody has one of
    /// their own, so that the server cannot pass one person's voice off as another's.
    fn key_of(&self, who: &str) -> [u8; 32] {
        let mut key = [0; 32];
        Hkdf::<Sha256>::new(Some(self.id.as_bytes()), &self.secret)
            .expand(format!("spjallapp call link 1\0{who}").as_bytes(), &mut key)
            .expect("32 bytes are few enough");
        key
    }
}

/// Only the server of an address. What goes there must not be readable on the way.
fn server(url: &Url) -> Result<Url> {
    if !(url.scheme() == "https" || url.scheme() == "http" && is_here(url)) {
        bail!("call links need https");
    }
    Ok(Url::parse(&url.origin().ascii_serialization())?)
}

fn is_here(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        Some(Host::Domain(name)) => name == "localhost",
        None => false,
    }
}

/// Why there is no link, or no call any more.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkWhy {
    /// We left.
    Left,
    /// The link was ended, has run out, or never was.
    Over,
    Full,
    /// Asked too often from this address. A minute later it works again.
    TooFast,
    /// This person has as many links as one can have.
    TooMany,
    /// The server does not take our word for who we are.
    NotAllowed,
    /// The connection was lost and did not come back.
    Lost,
    /// In words for the log, not for people.
    Failed(Arc<str>),
}

impl From<anyhow::Error> for LinkWhy {
    fn from(error: anyhow::Error) -> Self {
        Self::Failed(format!("{error:#}").into())
    }
}

/// Asks the server for call links. It is never told the secret.
async fn ask<T: for<'a> Deserialize<'a>>(
    server: &Url,
    what: &str,
    question: Value,
) -> Result<T, LinkWhy> {
    let ask = async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        let ask = client
            .post(server.join("call/api/")?.join(what)?)
            .header("content-type", "application/json")
            .body(question.to_string());
        let answer = ask.send().await?;
        anyhow::Ok((answer.status(), answer.bytes().await?))
    };
    let (status, said) = ask.await.context("the server for call links")?;
    if status.is_success() {
        let read = serde_json::from_slice(&said).context("the server for call links");
        return read.map_err(Into::into);
    }
    let said: Value = serde_json::from_slice(&said).unwrap_or_default();
    Err(match said["error"].as_str() {
        Some("over") => LinkWhy::Over,
        Some("full") => LinkWhy::Full,
        Some("too-fast") => LinkWhy::TooFast,
        Some("too-many-links") => LinkWhy::TooMany,
        Some("who-are-you") => LinkWhy::NotAllowed,
        _ => LinkWhy::Failed(format!("the server for call links answered {status}").into()),
    })
}

/// Makes and ends links in the name of whoever is signed in.
#[derive(Clone)]
pub struct Links {
    client: Client,
    server: Url,
}

impl Links {
    /// `server` is where links are made; nothing means where the account is, which is right for
    /// every server that is set up with `server/host`.
    pub fn new(client: Client, server: Option<&str>) -> Result<Self> {
        let url = server.map_or_else(|| Ok(client.homeserver()), Url::parse)?;
        Ok(Self { client, server: self::server(&url)? })
    }

    /// Makes a link that lasts for a minute up to [`LONGEST`], and says when it ends.
    pub async fn make(&self, lasts: Duration) -> Result<(CallLink, Millis), LinkWhy> {
        #[derive(Deserialize)]
        struct Made {
            id: String,
            until: Millis,
        }
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
        let question = json!({ "token": self.token().await?, "lasts": lasts.as_secs() });
        let Made { id, until } = ask(&self.server, "make", question).await?;
        let link = CallLink { server: self.server.clone(), id, secret };
        // It would be a link that nobody can open.
        let read = CallLink::read(&link.address()).filter(|read| *read == link);
        Ok((read.context("the server made a link that is none")?, until))
    }

    /// Ends a link of ours. Whoever is in its call is put out.
    pub async fn end(&self, link: &CallLink) -> Result<(), LinkWhy> {
        let question = json!({ "token": self.token().await?, "id": link.id });
        ask::<Value>(&self.server, "end", question).await.map(|_| ())
    }

    /// Ends all links of ours, also those that this device knows nothing of.
    pub async fn end_all(&self) -> Result<(), LinkWhy> {
        ask::<Value>(&self.server, "end", json!({ "token": self.token().await? })).await.map(|_| ())
    }

    /// Something that says who we are and can do nothing in our name.
    async fn token(&self) -> Result<String> {
        let me = self.client.user_id().context("nobody is signed in")?.to_owned();
        let token = self.client.send(request_openid_token::v3::Request::new(me)).await;
        Ok(token.context("asking who we are")?.access_token)
    }
}

/// What the app shows of a call by link.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkView {
    /// As for a call in a chat, with [`CallLink::chat`] for the chat. The people in it have no
    /// accounts: their names are in `names`.
    pub current: Option<Arc<Current>>,
    /// What everybody calls themselves. Nobody has checked that.
    pub names: Arc<BTreeMap<PersonId, Arc<str>>>,
    /// When the link ends, and the call with it.
    pub until: Option<Millis>,
    /// Why the call is over. `current` is gone then.
    pub ended: Option<LinkWhy>,
}

/// How to join.
pub struct LinkOptions {
    /// What the others see.
    pub name: String,
    pub muted: bool,
    pub camera: bool,
    pub media: Arc<dyn Media>,
    /// Called, from any thread, when [`LinkCall::view`] has something new.
    pub wake: Box<dyn Fn() + Send + Sync>,
}

/// The call of a link, from joining to leaving. It is left when this is dropped.
pub struct LinkCall {
    shared: Arc<Shared>,
    asks: mpsc::UnboundedSender<CallAsk>,
    work: JoinHandle<()>,
}

struct Shared {
    view: Mutex<LinkView>,
    wake: Box<dyn Fn() + Send + Sync>,
    #[cfg(feature = "testing")]
    call: Mutex<Option<Arc<Call>>>,
}

impl LinkCall {
    pub fn join(runtime: &Handle, link: CallLink, options: LinkOptions) -> Self {
        // It must be said before the first call of the app.
        if let Err(error) = livekit::webrtc::enable_zero_playout_delay() {
            log::warn!("playback keeps its buffer: {error}");
        }
        let LinkOptions { name, muted, camera, media, wake } = options;
        let shared = Arc::new(Shared {
            view: Mutex::default(),
            wake,
            #[cfg(feature = "testing")]
            call: Mutex::default(),
        });
        let view = Current {
            chat: link.chat(),
            stage: Stage::Joining,
            people: Vec::new(),
            muted,
            camera,
            sharing: false,
            trouble: None,
        };
        let (asks, asked) = mpsc::unbounded_channel();
        let of = shared.clone();
        let going = move |ours| Going {
            ours,
            shared: of,
            link,
            name,
            view,
            since: None,
            until: Arc::new(watch::channel(None).0),
            line: None,
            lines: 0,
        };
        let to = shared.clone();
        let work = runtime.spawn(async move {
            let run = async { going(Ours::new(media, muted, camera)).run(asked).await };
            let why = or_failed(run, |why| LinkWhy::Failed(why.into())).await;
            log::info!("a call by link ended: {why:?}");
            to.change(|view| {
                view.current = None;
                view.ended = Some(why);
            });
        });
        Self { shared, asks, work }
    }

    pub fn view(&self) -> LinkView {
        self.shared.view.lock().unwrap().clone()
    }

    /// `Leave`, `Mute`, `Camera`, `Share`, `OtherCamera` and `Dismiss`. The rest is about chats.
    pub fn ask(&self, ask: CallAsk) {
        let _ = self.asks.send(ask);
    }

    /// Leaves, and waits until the others know.
    pub async fn stop(mut self) {
        self.ask(CallAsk::Leave);
        let _ = tokio::time::timeout(Duration::from_secs(5), &mut self.work).await;
    }

    #[cfg(feature = "testing")]
    pub fn call(&self) -> Option<Arc<Call>> {
        self.shared.call.lock().unwrap().clone()
    }
}

impl Drop for LinkCall {
    fn drop(&mut self) {
        self.work.abort();
    }
}

impl Shared {
    /// Wakes the app only when something is different.
    fn change(&self, change: impl FnOnce(&mut LinkView)) {
        let mut view = self.view.lock().unwrap();
        let mut next = view.clone();
        change(&mut next);
        if *view != next {
            *view = next;
            drop(view);
            (self.wake)();
        }
    }
}

/// The connection to the call's server.
struct Line {
    call: Arc<Call>,
    scene: watch::Receiver<Scene>,
    events: mpsc::UnboundedReceiver<RoomEvent>,
    keys: Keys,
    /// Whose keys are in.
    known: HashSet<String>,
    /// Whose sound or picture could be decrypted.
    read: HashSet<String>,
    /// Since when the others are sending something of which nothing could be decrypted.
    unread: BTreeMap<String, Instant>,
}

/// After so long without a single thing that could be decrypted, they have another key. LiveKit
/// says nothing about a key that was wrong from the start.
const UNREAD: Duration = Duration::from_secs(5);

/// When the link ends, from the first time that the server let us in.
#[derive(Clone, Copy)]
struct Ends {
    /// As the server says it, to show it.
    until: Millis,
    /// When we leave by ourselves. A clock can be set and a timer stands still while the computer
    /// sleeps, so whichever says so first is right. Nothing when the server only told the time, and
    /// that is over by this clock although it has just let us in.
    here: Option<(Millis, Instant)>,
}

impl Ends {
    /// `left` is how long the link still lasts, which older servers do not say.
    fn new(until: Millis, left: Option<Millis>) -> Self {
        let left = left.or_else(|| until.checked_sub(now()).filter(|left| *left > 0));
        let left = left.map(|left| left.min(LONGEST.as_millis() as Millis));
        let here = left.map(|left| (now() + left, Instant::now() + Duration::from_millis(left)));
        Self { until, here }
    }

    /// Waits until it has ended.
    async fn pass(self) {
        let Some((clock, timer)) = self.here else { return std::future::pending().await };
        while let Some(left) = clock.checked_sub(now()).filter(|left| *left > 0) {
            // The clock is looked at now and then.
            let look = Instant::now() + Duration::from_millis(left.min(5000));
            tokio::time::sleep_until(look.min(timer)).await;
            if Instant::now() >= timer {
                return;
            }
        }
    }
}

type Until = Arc<watch::Sender<Option<Ends>>>;

enum News {
    Scene,
    Event(Option<RoomEvent>),
}

struct Going {
    shared: Arc<Shared>,
    link: CallLink,
    name: String,
    ours: Ours,
    view: Current,
    /// When we were in for the first time.
    since: Option<Millis>,
    /// Set as soon as the server has said it, and for good.
    until: Until,
    line: Option<Line>,
    /// How many connections there have been.
    lines: u64,
}

type Dialing = BoxFuture<'static, Result<Line, LinkWhy>>;

impl Going {
    async fn run(mut self, mut asked: mpsc::UnboundedReceiver<CallAsk>) -> LinkWhy {
        let mut dialing: Option<Dialing> = None;
        let mut until = self.until.subscribe();
        loop {
            // The sound first: it is also what the others are heard with.
            if self.line.is_none() && dialing.is_none() && self.ours.can_hear() {
                let again = self.lines > 0;
                let (link, name, until) =
                    (self.link.clone(), self.name.clone(), self.until.clone());
                dialing = Some(Box::pin(dial(link, name, again, until)));
            }
            let call = self.line.as_ref().map(|line| &line.call);
            self.ours.advance(call, false, |_| Profile::Browsers);
            let look_again = self.listen();
            self.show();
            let dialed = async {
                match &mut dialing {
                    Some(dialing) => dialing.await,
                    None => std::future::pending().await,
                }
            };
            let news = async {
                match &mut self.line {
                    Some(line) => tokio::select! {
                        // Fails when the call was closed, which the scene says as well.
                        _ = line.scene.changed() => News::Scene,
                        event = line.events.recv() => News::Event(event),
                    },
                    None => std::future::pending().await,
                }
            };
            // Also while we are still on our way in, or in again.
            let over = async {
                let ends = until.wait_for(Option::is_some).await.map(|ends| *ends);
                match ends {
                    Ok(Some(ends)) => ends.pass().await,
                    _ => std::future::pending().await,
                }
            };
            tokio::select! {
                ask = asked.recv() => match ask {
                    None | Some(CallAsk::Leave) => {
                        self.hush();
                        if let Some(line) = self.line.take() {
                            line.call.leave().await;
                        }
                        return LinkWhy::Left;
                    }
                    Some(ask) => self.ours.asked(ask),
                },
                dialed = dialed => {
                    dialing = None;
                    match dialed {
                        Ok(line) => self.connected(line),
                        Err(why) => return why,
                    }
                }
                news = news => match news {
                    News::Scene => self.scene(),
                    News::Event(Some(RoomEvent::Disconnected { reason: DisconnectReason::RoomDeleted })) => {
                        return LinkWhy::Over;
                    }
                    News::Event(event) => self.event(event),
                },
                () = async { tokio::time::sleep_until(look_again.unwrap()).await }, if look_again.is_some() => {}
                // The server ends it as well, but it may not be there to do so.
                () = over => return LinkWhy::Over,
                () = self.ours.step() => {}
            }
        }
    }

    fn connected(&mut self, line: Line) {
        #[cfg(feature = "testing")]
        self.shared.call.lock().unwrap().replace(line.call.clone());
        self.lines += 1;
        self.since.get_or_insert_with(now);
        self.line = Some(line);
        self.meet();
    }

    /// Lets everybody in who is there. Whoever does not have the link has other keys, and is
    /// neither heard nor seen; nor are they able to hear or see us.
    fn meet(&mut self) {
        let Some(line) = &mut self.line else { return };
        let mut there = HashSet::new();
        for who in line.call.room().remote_participants().into_keys() {
            let who = who.to_string();
            if line.known.insert(who.clone()) {
                line.keys.set(&who, 0, self.link.key_of(&who).to_vec());
            }
            there.insert(who);
        }
        line.call.let_in(there);
    }

    fn event(&mut self, event: Option<RoomEvent>) {
        let Some(line) = &mut self.line else { return };
        match event {
            Some(RoomEvent::ParticipantConnected(_) | RoomEvent::Reconnected) => self.meet(),
            Some(RoomEvent::E2eeStateChanged { participant, state: EncryptionState::Ok }) => {
                line.read.insert(participant.identity().to_string());
            }
            _ => {}
        }
    }

    /// Notes who cannot be read, and says when to look again.
    fn listen(&mut self) -> Option<Instant> {
        let line = self.line.as_mut()?;
        let scene = line.scene.borrow();
        let silent = |them: &&spjallapp_call::Member| {
            !line.read.contains(&them.who)
                && (!them.muted || them.camera.is_some() || them.screen.is_some())
        };
        let now = Instant::now();
        let before = std::mem::take(&mut line.unread);
        line.unread = (scene.members.iter().filter(silent))
            .map(|them| (them.who.clone(), before.get(&them.who).copied().unwrap_or(now)))
            .collect();
        line.unread.values().map(|since| *since + UNREAD).filter(|then| *then > now).min()
    }

    fn scene(&mut self) {
        let Some(line) = &mut self.line else { return };
        if let spjallapp_call::Line::Ended(why) = &line.scene.borrow_and_update().line {
            log::warn!("the call's server is gone: {why}");
        } else {
            return;
        }
        self.line = None;
        self.ours.disconnected();
    }

    fn hush(&mut self) {
        self.ours.hush(self.line.as_ref().map(|line| &line.call));
    }

    fn show(&mut self) {
        let scene = self.line.as_ref().map(|line| line.scene.borrow().clone());
        let up = scene.as_ref().is_some_and(|scene| scene.line == spjallapp_call::Line::Up);
        self.view.stage = match self.since {
            None => Stage::Joining,
            Some(_) if !up => Stage::Lost,
            Some(since) => Stage::On { since },
        };
        self.ours.show(&mut self.view);
        let scene = scene.unwrap_or_default();
        let (camera, screen) = self.ours.seen();
        let me = Somebody {
            id: ME.into(),
            person: ME.into(),
            mine: true,
            muted: self.view.muted,
            speaking: scene.speaking && !self.view.muted,
            link: Link::Ok,
            changed: false,
            camera,
            screen,
        };
        let mut names = BTreeMap::from([(me.person.clone(), Arc::from(self.name.as_str()))]);
        let mut people = vec![me];
        if let Some(line) = &self.line {
            for (who, person) in line.call.room().remote_participants() {
                let name: String = person.name().chars().take(NAME).collect();
                names.insert(who.as_str().into(), name.into());
            }
            for them in scene.members {
                let locked = !them.has_key
                    || line.unread.get(&them.who).is_some_and(|since| since.elapsed() >= UNREAD);
                let theirs = |video: Option<spjallapp_call::RemoteVideo>| {
                    let video = video.filter(|_| !locked)?;
                    Some(Video { id: video.id().into(), track: video.track.rtc_track() })
                };
                people.push(Somebody {
                    id: them.who.as_str().into(),
                    person: them.who.as_str().into(),
                    mine: false,
                    muted: them.muted,
                    speaking: them.speaking && !them.muted && !locked,
                    link: if locked { Link::WaitingForKey } else { Link::Ok },
                    changed: false,
                    camera: theirs(them.camera),
                    screen: theirs(them.screen),
                });
            }
        }
        self.view.people = people;
        self.shared.change(|view| {
            if view.current.as_deref() != Some(&self.view) {
                view.current = Some(Arc::new(self.view.clone()));
            }
            if *view.names != names {
                view.names = Arc::new(names);
            }
            view.until = self.until.borrow().map(|ends| ends.until);
        });
    }
}

impl Drop for Going {
    /// However it ended, the microphone is off now.
    fn drop(&mut self) {
        self.hush();
        if let Some(line) = self.line.take()
            && let Ok(runtime) = Handle::try_current()
        {
            runtime.spawn(async move { line.call.leave().await });
        }
    }
}

/// Asks for a place and takes it, until it works or there is no more use in trying.
async fn dial(link: CallLink, name: String, again: bool, until: Until) -> Result<Line, LinkWhy> {
    let give_up = Instant::now() + PATIENCE;
    let mut pause = Duration::from_millis(250);
    loop {
        let why = match tokio::time::timeout_at(give_up, sit(&link, &name, &until)).await {
            Ok(Ok(line)) => return Ok(line),
            Ok(Err(LinkWhy::Over)) => return Err(LinkWhy::Over),
            // Our own old place may not be free yet when we come back.
            Ok(Err(why @ (LinkWhy::Full | LinkWhy::TooFast))) if !again => return Err(why),
            Ok(Err(why)) => why,
            Err(_) => LinkWhy::Lost,
        };
        log::warn!("joining a call by link: {why:?}");
        if Instant::now() + pause >= give_up {
            return Err(if again { LinkWhy::Lost } else { why });
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_secs(4));
    }
}

async fn sit(link: &CallLink, name: &str, ends: &Until) -> Result<Line, LinkWhy> {
    #[derive(Deserialize)]
    struct Place {
        url: Url,
        token: String,
        who: String,
        until: Millis,
        left: Option<Millis>,
    }
    let question = json!({ "id": link.id, "name": name });
    let Place { url, token, who, until, left } = ask(&link.server, "join", question).await?;
    // Joining can take until after the end, and this clock may be set in the meantime. So what the
    // server says first holds.
    ends.send_if_modified(|ends| {
        let first = ends.is_none();
        ends.get_or_insert_with(|| Ends::new(until, left));
        first
    });
    if !(url.scheme() == "wss" || url.scheme() == "ws" && is_here(&url)) {
        return Err(LinkWhy::Failed("the call's server is not reached in a safe way".into()));
    }
    let keys = Keys::new();
    keys.set(&who, 0, link.key_of(&who).to_vec());
    let seat = Seat { url: url.to_string(), token, keys: keys.clone() };
    let (call, scene) = Call::sit(seat).await?;
    if call.local().identity().as_str() != who {
        // What we send would have the key of somebody else.
        call.leave().await;
        return Err(LinkWhy::Failed("the call's server has another name for us".into()));
    }
    let events = call.room().subscribe();
    Ok(Line {
        call: Arc::new(call),
        scene,
        events,
        keys,
        known: HashSet::new(),
        read: HashSet::new(),
        unread: BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Known {
        link: String,
        id: String,
        who: String,
        key: String,
        frames: String,
    }

    fn known() -> Vec<Known> {
        serde_json::from_str(include_str!("../../../web/test/keys.json")).unwrap()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn keys_are_the_ones_the_page_makes() {
        for known in known() {
            let link = CallLink::read(&known.link).unwrap();
            assert_eq!((&link.id, link.address()), (&known.id, known.link));
            let key = link.key_of(&known.who);
            assert_eq!(hex(&key), known.key);
            // What LiveKit makes of it, for the frames themselves.
            let mut frames = [0; 16];
            let salt = b"LKFrameEncryptionKey";
            Hkdf::<Sha256>::new(Some(salt), &key).expand(&[0; 128], &mut frames).unwrap();
            assert_eq!(hex(&frames), known.frames);
        }
    }

    #[test]
    fn a_link_that_is_not_whole_is_no_link() {
        let whole = &known()[0].link;
        assert!(CallLink::read(&format!(" {whole}\n")).is_some());
        // The page does not take these either.
        let mut all: Vec<String> =
            serde_json::from_str(include_str!("../../../web/test/bad-links.json")).unwrap();
        // Somebody on the way could read the id, and change the page.
        all.push(whole.replace("https", "http"));
        for bad in all {
            assert_eq!(CallLink::read(&bad), None, "{bad}");
        }
        assert!(
            CallLink::read(&whole.replace("https://chat.example.com", "http://127.0.0.1:80"))
                .is_some()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_link_ends_when_the_server_said_so_whatever_this_clock_says() {
        let start = Instant::now();
        let hour = 60 * 60 * 1000;
        // By this clock it ended an hour ago, or does in an hour.
        for until in [now() - hour, now() + hour] {
            Ends::new(until, Some(10_000)).pass().await;
        }
        assert_eq!(start.elapsed(), Duration::from_secs(20));
        // An older server only tells the time.
        assert!(Ends::new(now() + hour, None).here.is_some());
        assert!(Ends::new(now() - hour, None).here.is_none(), "it has just let us in");
    }

    #[test]
    fn a_link_does_not_tell_its_secret_by_accident() {
        let link = CallLink::read(&known()[0].link).unwrap();
        assert_eq!(format!("{link:?}"), "CallLink(chat.example.com)");
    }
}
