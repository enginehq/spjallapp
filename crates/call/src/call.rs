//! Being in a call: joining it, staying in it when the line breaks, and what it looks like.
//!
//! Everybody sends under a key of their own, which changes when somebody comes or goes, and
//! somebody else says who may be in the call. Nothing the call's server says is trusted: it may
//! only carry what it cannot read.

use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use futures_util::stream::SplitStream;
use futures_util::{SinkExt, StreamExt};
use libwebrtc::audio_track::RtcAudioTrack;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::peer_connection::PeerConnectionState;
use libwebrtc::rtp_receiver::RtpReceiver;
use libwebrtc::stats::RtcStats;
use libwebrtc::video_track::RtcVideoTrack;
use spjallapp_wire::{Ask, Kind, PATH, PING, Person, QUIET, Tell, Why};
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::codecs::{self, Choice, Codecs};
use crate::connection::{Connection, Sent};
use crate::engine::Engine;
use crate::keys::Keys;
use crate::publish::{Track, VideoKind};

/// How long joining may take, and how long a call that is lost is tried again.
const JOINING: Duration = Duration::from_secs(20);
const LOST: Duration = Duration::from_secs(30);
/// Reaching the server, once.
const REACHING: Duration = Duration::from_secs(10);
/// Voice and video may be away for that long before another way through the network is looked for,
/// and for that long before all is begun anew.
const AWAY: Duration = Duration::from_secs(3);
const AWAY_LONG: Duration = Duration::from_secs(15);
/// When they are away, the web socket is most likely dead as well, and is not trusted for as long.
const PING_AWAY: Duration = Duration::from_secs(1);
const QUIET_AWAY: Duration = Duration::from_secs(5);
/// No server has more to say at once.
const LONGEST: usize = 4 << 20;

/// A place in a call: where, the permission to join it, and the keys.
pub struct Seat {
    pub url: String,
    /// The permission to be in one room under one name, from a server that knows who may join.
    pub token: String,
    pub keys: Keys,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Line {
    #[default]
    Up,
    /// Lost, and being tried again.
    Down,
    /// Over, and why.
    Ended(Why),
}

/// What the call looks like now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub line: Line,
    /// Only those who were let in, by name.
    pub members: Vec<Member>,
    /// Everybody else that the server says is there, let in or not: their names in the call, and
    /// what they call themselves.
    pub there: Vec<(String, String)>,
    /// Whether we are heard speaking.
    pub speaking: bool,
    /// What our videos are to be sent with, so that all of them can decode it.
    pub codecs: Codecs,
    /// How often everything was connected from scratch: see [`Call::connections`].
    pub connections: u64,
    /// The tracks of ours that the server has, by [`Track::id`], and those that are not sent
    /// although they should be: see [`Track::trouble`].
    pub sent: Vec<u64>,
    pub troubled: Vec<u64>,
}

/// Somebody else in the call.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// Their name in the call: the one their keys are filed under.
    pub who: String,
    /// The microphone is off, or there is none.
    pub muted: bool,
    pub speaking: bool,
    pub voice: Option<RemoteVoice>,
    pub camera: Option<RemoteVideo>,
    pub screen: Option<RemoteVideo>,
    /// Whether what they send can be decrypted, as far as is known.
    pub has_key: bool,
    /// Something of theirs was decrypted.
    pub read: bool,
}

/// Somebody else's microphone, also when it is off.
#[derive(Clone)]
pub struct RemoteVoice {
    /// Another one whenever it comes from another place.
    pub id: String,
    pub track: RtcAudioTrack,
    pub receiver: RtpReceiver,
}

/// Somebody else's camera or screen.
#[derive(Clone)]
pub struct RemoteVideo {
    pub who: String,
    pub kind: VideoKind,
    /// Another one whenever the pictures come from another place.
    pub id: String,
    pub track: RtcVideoTrack,
    pub receiver: RtpReceiver,
}

impl PartialEq for RemoteVoice {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Debug for RemoteVoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "voice {}", self.id)
    }
}

impl PartialEq for RemoteVideo {
    fn eq(&self, other: &Self) -> bool {
        (&self.who, self.kind, &self.id) == (&other.who, other.kind, &other.id)
    }
}

impl std::fmt::Debug for RemoteVideo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} of {} ({})", self.kind, self.who, self.id)
    }
}

impl RemoteVoice {
    /// How much of it has come, whether or not it could be decrypted.
    pub async fn bytes(&self) -> u64 {
        bytes(&self.receiver).await
    }
}

impl RemoteVideo {
    /// How much of the video has come, whether or not it could be decrypted.
    pub async fn bytes(&self) -> u64 {
        bytes(&self.receiver).await
    }
}

async fn bytes(receiver: &RtpReceiver) -> u64 {
    let stats = receiver.get_stats().await.unwrap_or_default();
    let bytes = stats.into_iter().map(|one| match one {
        RtcStats::InboundRtp(one) => one.inbound.bytes_received,
        _ => 0,
    });
    bytes.sum()
}

/// Somebody is in the call for as long as this is kept.
pub struct Call {
    me: String,
    shared: Arc<Shared>,
    ask: mpsc::UnboundedSender<Do>,
    scenes: watch::Receiver<Scene>,
}

/// What is wanted, and what has come of it.
struct Shared {
    keys: Keys,
    /// Something of this or of the keys is different.
    changed: Arc<Notify>,
    let_in: Mutex<HashSet<String>>,
    sends: Mutex<Vec<Track>>,
    sent: Mutex<Vec<Sent>>,
    connections: AtomicU64,
}

enum Do {
    Leave,
    #[cfg(feature = "testing")]
    Anew,
}

impl Call {
    /// Joins, which takes until voice and video have found a way. Nobody is heard or seen before
    /// [`Call::let_in`].
    pub async fn sit(seat: Seat) -> Result<(Self, watch::Receiver<Scene>)> {
        Self::sit_as(seat, true).await
    }

    /// Joins without encrypting or decrypting anything, as somebody might who means harm.
    #[cfg(feature = "testing")]
    pub async fn sit_in_the_open(seat: Seat) -> Result<(Self, watch::Receiver<Scene>)> {
        Self::sit_as(seat, false).await
    }

    async fn sit_as(seat: Seat, sealed: bool) -> Result<(Self, watch::Receiver<Scene>)> {
        // Matrix brings one library that encrypts and others another, and with two of them rustls
        // panics at the first `wss://` until somebody says which. An error means that it was said
        // already.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let Seat { url, token, keys } = seat;
        let shared = Arc::new(Shared {
            changed: keys.changed.clone(),
            keys,
            let_in: Mutex::default(),
            sends: Mutex::default(),
            sent: Mutex::default(),
            connections: AtomicU64::new(0),
        });
        let engine = Engine::get();
        let choice = Choice::new(&engine);
        let codecs = choice.best(&[]);
        let (scene, scenes) = watch::channel(Scene { codecs, ..Default::default() });
        let (ask, asked) = mpsc::unbounded_channel();
        let (joined, joins) = oneshot::channel();
        let (states, stated) = mpsc::unbounded_channel();
        let sitting = Sitting {
            url: address(&url)?,
            token,
            sealed,
            can: engine.decodes().iter().map(|codec| codec.as_str().to_owned()).collect(),
            engine,
            shared: shared.clone(),
            scene,
            choice,
            joined: Some(joined),
            began: Instant::now(),
            me: None,
            session: None,
            socket: Socket::None,
            tries: 0,
            connection: None,
            made: 0,
            states,
            away: Some(Instant::now()),
            unheard: None,
            restarted: false,
            anews: VecDeque::new(),
            people: Vec::new(),
            speaking: HashSet::new(),
        };
        tokio::spawn(sitting.sit(asked, stated));
        let me = joins.await.context("joining the call")?.context("joining the call")?;
        Ok((Self { me, shared, ask, scenes: scenes.clone() }, scenes))
    }

    /// Our name in the call.
    pub fn me(&self) -> &str {
        &self.me
    }

    /// What it looks like now.
    pub fn scene(&self) -> Scene {
        self.scenes.borrow().clone()
    }

    /// Says who is in the call. Everybody else is neither heard nor seen, whatever the call's
    /// server says of them.
    pub fn let_in(&self, who: HashSet<String>) {
        *self.shared.let_in.lock().unwrap() = who;
        self.shared.changed.notify_one();
    }

    /// Sends these from now on and nothing else, whatever happens to the line.
    pub fn sends(&self, tracks: Vec<Track>) {
        let mut sends = self.shared.sends.lock().unwrap();
        if *sends == tracks {
            return;
        }
        for track in &tracks {
            track.sent_by(&self.shared.changed);
        }
        *sends = tracks;
        drop(sends);
        self.shared.changed.notify_one();
    }

    /// What of it the server has.
    pub fn sent(&self) -> Vec<Sent> {
        self.shared.sent.lock().unwrap().clone()
    }

    /// How often everything was connected from scratch. When that is more than it was, whatever
    /// belonged to the connection, as the microphone does to the system, may have to be begun
    /// again.
    pub fn connections(&self) -> u64 {
        self.shared.connections.load(Ordering::SeqCst)
    }

    /// Waits until the server was told, if it can be.
    pub async fn leave(&self) {
        let _ = self.ask.send(Do::Leave);
        let mut scenes = self.scenes.clone();
        let _ = scenes.wait_for(|scene| matches!(scene.line, Line::Ended(_))).await;
    }

    /// Connects from scratch, as when the server forgot us.
    #[cfg(feature = "testing")]
    pub fn begin_anew(&self) {
        let _ = self.ask.send(Do::Anew);
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        let _ = self.ask.send(Do::Leave);
    }
}

fn address(url: &str) -> Result<String> {
    let rest = match url.split_once("://") {
        Some(("http" | "ws", rest)) => format!("ws://{rest}"),
        Some(("https" | "wss", rest)) => format!("wss://{rest}"),
        _ => bail!("{url} is not the address of a call's server"),
    };
    Ok(format!("{}{PATH}", rest.trim_end_matches('/')))
}

type Stream = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Reaching = Pin<Box<dyn Future<Output = Result<Stream>> + Send>>;

/// The web socket to the server.
enum Socket {
    None,
    Reaching(Reaching),
    Open(Open),
}

struct Open {
    from: SplitStream<Stream>,
    /// Whoever has this open sends; when it goes, the rest is sent and the web socket closed.
    to: mpsc::UnboundedSender<Message>,
    writes: JoinHandle<()>,
    heard: Instant,
    pinged: Instant,
    /// They let us in.
    welcome: bool,
}

/// What happened next.
enum Next {
    Asked(Option<Do>),
    Changed,
    Reached(Result<Stream>),
    Heard(Option<Tell>),
    State(u64, PeerConnectionState),
    Tick,
}

struct Sitting {
    url: String,
    token: String,
    sealed: bool,
    can: Vec<String>,
    engine: Arc<Engine>,
    shared: Arc<Shared>,
    scene: watch::Sender<Scene>,
    choice: Choice,
    /// Whoever waits to be in for the first time.
    joined: Option<oneshot::Sender<Result<String>>>,
    began: Instant,
    me: Option<String>,
    session: Option<String>,
    socket: Socket,
    /// How often the server could not be reached since it last let us in.
    tries: u32,
    connection: Option<Connection>,
    /// How many connections there were.
    made: u64,
    states: mpsc::UnboundedSender<(u64, PeerConnectionState)>,
    /// Since when voice and video have no way.
    away: Option<Instant>,
    /// Since when the server does not hear what we want. What is sent already goes on, but nothing
    /// new begins.
    unheard: Option<Instant>,
    /// And another one was looked for.
    restarted: bool,
    /// When all was begun anew, of late.
    anews: VecDeque<Instant>,
    people: Vec<Person>,
    speaking: HashSet<String>,
}

impl Sitting {
    async fn sit(
        mut self,
        mut asked: mpsc::UnboundedReceiver<Do>,
        mut states: mpsc::UnboundedReceiver<(u64, PeerConnectionState)>,
    ) {
        let mut ticks = tokio::time::interval(Duration::from_millis(500));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let changed = self.shared.changed.clone();
        self.reach(Duration::ZERO);
        let why = loop {
            let again = self.connection.as_ref().and_then(Connection::begins_again);
            let next = tokio::select! {
                asked = asked.recv() => Next::Asked(asked),
                () = changed.notified() => Next::Changed,
                () = tokio::time::sleep_until(again.unwrap_or_else(Instant::now)),
                    if again.is_some() => Next::Changed,
                next = listen(&mut self.socket) => next,
                Some((number, state)) = states.recv() => Next::State(number, state),
                _ = ticks.tick() => Next::Tick,
            };
            let over = match self.happened(next).await {
                Ok(None) => self.settle().await,
                Ok(over) => Ok(over),
                Err(error) => Err(error),
            };
            match over {
                Ok(None) => {}
                Ok(Some(why)) => break why,
                // Something about the connection, and there is no telling what it is good for now.
                Err(error) if self.joined.is_none() => {
                    log::warn!("beginning the call anew: {error:#}");
                    self.begin_anew();
                }
                Err(error) => {
                    self.fail(error);
                    break Why::Other;
                }
            }
        };
        self.leave().await;
        self.scene.send_modify(|scene| {
            *scene = Scene {
                line: Line::Ended(why),
                codecs: scene.codecs,
                connections: scene.connections,
                ..Default::default()
            };
        });
    }

    fn fail(&mut self, error: anyhow::Error) {
        if let Some(joined) = self.joined.take() {
            let _ = joined.send(Err(error));
        }
    }

    async fn leave(&mut self) {
        self.fail(anyhow!("it was given up"));
        self.shared.sent.lock().unwrap().clear();
        self.connection = None;
        self.say(&Ask::Leave);
        if let Socket::Open(open) = std::mem::replace(&mut self.socket, Socket::None) {
            drop(open.to);
            let _ = tokio::time::timeout(Duration::from_secs(1), open.writes).await;
        }
    }

    /// Fails when nothing can be done about it but to begin anew.
    async fn happened(&mut self, next: Next) -> Result<Option<Why>> {
        match next {
            Next::Asked(None | Some(Do::Leave)) => return Ok(Some(Why::Closed)),
            #[cfg(feature = "testing")]
            Next::Asked(Some(Do::Anew)) => self.begin_anew(),
            Next::Changed => {}
            Next::Reached(Ok(stream)) => self.reached(stream)?,
            Next::Reached(Err(error)) => {
                if self.joined.is_some() {
                    return Err(error);
                }
                log::warn!("reaching the call's server: {error:#}");
                self.reach_again();
            }
            Next::Heard(Some(tell)) => return self.heard(tell).await,
            Next::Heard(None) => {
                if self.joined.is_some() {
                    bail!("the call's server hung up");
                }
                log::warn!("the call's server hung up");
                self.reach_again();
            }
            Next::State(number, state) => self.is_now(number, state),
            Next::Tick => return self.tick(),
        }
        Ok(None)
    }

    // The web socket.

    fn say(&self, ask: &Ask) {
        if let Socket::Open(open) = &self.socket {
            let text = serde_json::to_string(ask).expect("everything in it can be written");
            let _ = open.to.send(Message::text(text));
        }
    }

    fn reach(&mut self, after: Duration) {
        let url = self.url.clone();
        self.socket = Socket::Reaching(Box::pin(async move {
            tokio::time::sleep(after).await;
            let mut config = WebSocketConfig::default();
            config.max_message_size = Some(LONGEST);
            config.max_frame_size = Some(LONGEST);
            // What is said is small and is waited for: nothing is held back to fill a packet.
            let reach = tokio_tungstenite::connect_async_with_config(&url, Some(config), true);
            let reached = tokio::time::timeout(REACHING, reach).await;
            let (stream, _) = reached.context("the call's server does not answer")??;
            Ok(stream)
        }));
    }

    fn reach_again(&mut self) {
        let after = [0, 500, 1000, 2000][(self.tries as usize).min(3)];
        self.tries += 1;
        self.unheard.get_or_insert_with(Instant::now);
        self.reach(Duration::from_millis(after));
    }

    fn reached(&mut self, stream: Stream) -> Result<()> {
        let (mut sink, from) = stream.split();
        let (to, mut messages) = mpsc::unbounded_channel();
        let writes = tokio::spawn(async move {
            // A network that is gone says nothing: nobody else would end this.
            while let Some(message) = messages.recv().await {
                let sent = tokio::time::timeout(REACHING, sink.send(message)).await;
                if !matches!(sent, Ok(Ok(()))) {
                    return;
                }
            }
            let _ = tokio::time::timeout(Duration::from_secs(1), sink.close()).await;
        });
        let now = Instant::now();
        self.socket =
            Socket::Open(Open { from, to, writes, heard: now, pinged: now, welcome: false });
        self.say(&Ask::Join {
            token: self.token.clone(),
            can: self.can.clone(),
            session: self.session.clone(),
        });
        Ok(())
    }

    /// Everything from scratch, with what is sent now.
    fn begin_anew(&mut self) {
        let now = Instant::now();
        self.anews.retain(|at| now - *at < Duration::from_secs(60));
        let after = Duration::from_millis(500) * self.anews.len().min(16) as u32;
        self.anews.push_back(now);
        self.connection = None;
        self.session = None;
        self.shared.sent.lock().unwrap().clear();
        self.away.get_or_insert(now);
        self.restarted = false;
        // It says goodbye by itself, and does not wait.
        self.say(&Ask::Leave);
        self.reach(after);
    }

    async fn heard(&mut self, tell: Tell) -> Result<Option<Why>> {
        match tell {
            Tell::Welcome { who, session, back } => {
                if let Socket::Open(open) = &mut self.socket {
                    open.welcome = true;
                }
                (self.tries, self.unheard) = (0, None);
                self.session = Some(session);
                self.me = Some(who);
                match &mut self.connection {
                    Some(connection) if back => {
                        connection.say_again();
                        if connection.state() != PeerConnectionState::Connected {
                            connection.restart();
                        }
                    }
                    _ => self.connect()?,
                }
            }
            Tell::People { people } => {
                self.people = people;
                if let Some(connection) = &mut self.connection {
                    connection.look_again();
                }
            }
            Tell::Answer { number, sdp, gets, refused } => {
                if let Some(connection) = &mut self.connection {
                    connection.answered(number, &sdp, &gets, &refused).await?;
                }
            }
            Tell::Wanted { mid, sizes } => {
                if let Some(connection) = &mut self.connection {
                    connection.wanted(&mid, sizes);
                }
            }
            Tell::Speaking { who } => self.speaking = who.into_iter().collect(),
            Tell::Token { token } => self.token = token,
            Tell::Pong => {}
            Tell::Over { why } if self.joined.is_none() && why.can_come_back() => {
                log::warn!("beginning the call anew: {why}");
                self.begin_anew();
            }
            Tell::Over { why } => {
                self.fail(anyhow!("{why}"));
                return Ok(Some(why));
            }
        }
        Ok(None)
    }

    // The connection for voice and video.

    fn connect(&mut self) -> Result<()> {
        let me = self.me.clone().context("the call's server gave no name")?;
        self.made += 1;
        // The server numbers it anew, and says so next.
        self.people.iter_mut().for_each(|person| person.sends.clear());
        // The last one first: a microphone can only be in one.
        self.connection = None;
        let sends = self.shared.sends.lock().unwrap().clone();
        self.connection = Some(Connection::new(
            self.made,
            self.engine.clone(),
            self.shared.keys.clone(),
            me,
            self.sealed,
            &sends,
            self.states.clone(),
        )?);
        self.away.get_or_insert(Instant::now());
        self.restarted = false;
        Ok(())
    }

    fn is_now(&mut self, number: u64, state: PeerConnectionState) {
        let Some(connection) = self.connection.as_mut().filter(|one| one.number == number) else {
            return;
        };
        log::debug!("connection {number} is {state:?}");
        match state {
            PeerConnectionState::Connected => {
                let away = self.away.take();
                self.restarted = false;
                if connection.took.is_none() {
                    connection.took = away.map(|since| since.elapsed());
                    self.shared.connections.fetch_add(1, Ordering::SeqCst);
                }
                if let (Some(joined), Some(me)) = (self.joined.take(), &self.me) {
                    let _ = joined.send(Ok(me.clone()));
                }
            }
            PeerConnectionState::Failed if !self.restarted => {
                self.away.get_or_insert(Instant::now());
                self.restarted = true;
                connection.restart();
            }
            _ => {
                self.away.get_or_insert(Instant::now());
            }
        }
    }

    /// What only time tells.
    fn tick(&mut self) -> Result<Option<Why>> {
        if self.joined.is_some() {
            if self.joined.as_ref().is_some_and(oneshot::Sender::is_closed) {
                return Ok(Some(Why::Closed));
            }
            if self.began.elapsed() > JOINING {
                bail!("there is no way to the call's server for voice and video");
            }
        }
        let away = self.away.map(|since| since.elapsed());
        if self.joined.is_none() {
            if away.is_some_and(|away| away > LOST) {
                return Ok(Some(Why::Lost));
            }
            // While all is begun anew there is none, or it is young.
            let latest = self.anews.back().map_or(Duration::MAX, Instant::elapsed);
            if self.connection.is_some() && away.is_some_and(|away| away.min(latest) > AWAY_LONG) {
                log::warn!("voice and video do not come back: beginning the call anew");
                self.begin_anew();
                return Ok(None);
            }
            if away.is_some_and(|away| away > AWAY)
                && !self.restarted
                && let Some(connection) = &mut self.connection
            {
                self.restarted = true;
                connection.restart();
            }
        }
        let is_away = self.joined.is_none() && away.is_some();
        let (ping, quiet) = if is_away {
            (PING_AWAY, QUIET_AWAY)
        } else {
            (Duration::from_secs(PING), Duration::from_secs(QUIET))
        };
        let Socket::Open(open) = &mut self.socket else { return Ok(None) };
        if open.heard.elapsed() > quiet {
            log::warn!("nothing is heard of the call's server");
            self.reach_again();
        } else if open.pinged.elapsed() >= ping {
            open.pinged = Instant::now();
            // Before they let us in there is nothing else to say.
            if open.welcome {
                self.say(&Ask::Ping);
            }
        }
        Ok(None)
    }

    // What is wanted, and how it looks.

    /// Brings the connection to what is wanted now, and tells how it looks.
    async fn settle(&mut self) -> Result<Option<Why>> {
        let let_in = self.shared.let_in.lock().unwrap().clone();
        let sends = self.shared.sends.lock().unwrap().clone();
        let welcome = matches!(&self.socket, Socket::Open(open) if open.welcome);
        if let Some(connection) = &mut self.connection {
            connection.stamp();
            connection.begin_again();
            // Not before the first way is found: what is sent then begins with how long that took.
            if connection.took.is_some() {
                connection.send(&sends);
            }
            let wanted: Vec<_> = (self.people.iter())
                .filter(|person| let_in.contains(&person.who))
                .flat_map(|person| person.sends.iter().map(|one| (person.who.as_str(), *one)))
                .collect();
            connection.get(&wanted);
            if welcome {
                let offer = connection.offer().await?;
                let silenced = connection.silenced();
                for ask in offer.map(Ask::Offer).into_iter().chain(silenced) {
                    self.say(&ask);
                }
            }
        }
        if let Some(connection) = &self.connection {
            *self.shared.sent.lock().unwrap() = connection.sent();
        }
        let next = self.look(&let_in, &sends);
        self.scene.send_if_modified(|scene| {
            let changed = *scene != next;
            *scene = next;
            changed
        });
        Ok(None)
    }

    fn look(&self, let_in: &HashSet<String>, sends: &[Track]) -> Scene {
        let keys = &self.shared.keys;
        let mut members: Vec<Member> = (self.people.iter())
            .filter(|person| let_in.contains(&person.who))
            .map(|person| Member {
                who: person.who.clone(),
                muted: true,
                speaking: self.speaking.contains(&person.who),
                voice: None,
                camera: None,
                screen: None,
                has_key: keys.can_read(&person.who),
                read: keys.has_read(&person.who),
            })
            .collect();
        for coming in self.connection.iter().flat_map(Connection::coming) {
            let Some(member) = members.iter_mut().find(|member| member.who == coming.who) else {
                continue;
            };
            let id = format!("{}/{}", coming.shown.number, self.made);
            let receiver = coming.receiver;
            match (coming.track, coming.shown.kind) {
                (MediaStreamTrack::Audio(track), _) => {
                    member.muted = coming.shown.muted;
                    member.voice = Some(RemoteVoice { id, track: track.clone(), receiver });
                }
                (MediaStreamTrack::Video(_), _) if coming.shown.muted => {}
                (MediaStreamTrack::Video(track), kind) => {
                    let kind =
                        if kind == Kind::Screen { VideoKind::Screen } else { VideoKind::Camera };
                    let who = member.who.clone();
                    let video = RemoteVideo { who, kind, id, track: track.clone(), receiver };
                    match kind {
                        VideoKind::Camera => member.camera = Some(video),
                        VideoKind::Screen => member.screen = Some(video),
                    }
                }
            }
        }
        members.sort_by(|a, b| a.who.cmp(&b.who));
        let mut there: Vec<_> =
            self.people.iter().map(|one| (one.who.clone(), one.name.clone())).collect();
        there.sort();
        let can: Vec<_> = (self.people.iter())
            .filter(|person| let_in.contains(&person.who))
            .map(|person| codecs::understood(&person.can))
            .collect();
        let unheard = self.unheard.is_some_and(|since| since.elapsed() > AWAY);
        let troubled = sends.iter().filter(|track| track.trouble().is_some());
        Scene {
            line: if self.away.is_some() || unheard { Line::Down } else { Line::Up },
            members,
            there,
            speaking: self.me.as_ref().is_some_and(|me| self.speaking.contains(me)),
            codecs: self.choice.best(&can),
            connections: self.shared.connections.load(Ordering::SeqCst),
            sent: self.shared.sent.lock().unwrap().iter().map(|one| one.track.id()).collect(),
            troubled: troubled.map(Track::id).collect(),
        }
    }
}

/// The next thing from the web socket. What is not understood is passed over: a newer server may
/// say more.
async fn listen(socket: &mut Socket) -> Next {
    match socket {
        Socket::None => std::future::pending().await,
        Socket::Reaching(reaching) => Next::Reached(reaching.await),
        Socket::Open(open) => loop {
            let message = tokio::select! {
                message = open.from.next() => message,
                // Nothing can be said any more.
                () = open.to.closed() => None,
            };
            let Some(Ok(message)) = message else { return Next::Heard(None) };
            open.heard = Instant::now();
            let Message::Text(text) = message else { continue };
            match serde_json::from_str(&text) {
                Ok(tell) => return Next::Heard(Some(tell)),
                Err(error) => log::debug!("the call's server said something else: {error}"),
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_server_is() {
        assert_eq!(address("https://a.is/calls/").unwrap(), "wss://a.is/calls/v1");
        assert_eq!(address("ws://127.0.0.1:7").unwrap(), "ws://127.0.0.1:7/v1");
        assert!(address("a.is").is_err());
    }
}
