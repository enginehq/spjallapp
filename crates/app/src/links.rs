//! Calls by link, beside those in chats. One can be in one call at a time, of either kind.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use spjallapp_chat::Chat;
use spjallapp_meet::link::{A_DAY, CallLink, LinkCall, LinkOptions, LinkView, LinkWhy, Links};
use spjallapp_meet::{CallAsk, Media, Meet};
use spjallapp_model::{Millis, PersonId, Stage};
use spjallapp_ui::call::{self as ui, DeviceKind, MyLink};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};

pub struct ByLink {
    chat: Arc<Chat>,
    meet: Arc<Meet>,
    media: Arc<dyn Media>,
    runtime: Handle,
    /// Where links are made, if not where the account is.
    server: Option<String>,
    changed: Arc<dyn Fn() + Send + Sync>,
    now: Mutex<Now>,
    /// Going from one call to another is done by one worker, and links are made and ended by
    /// another: each finishes a thing before it begins the next.
    ways: mpsc::UnboundedSender<Way>,
    links: mpsc::UnboundedSender<Of>,
}

#[derive(Default)]
struct Now {
    call: Option<(CallLink, LinkCall)>,
    /// Counts what was asked for, so that a call that was not joined yet is not joined any more
    /// when something else was wanted since.
    turn: u64,
    /// Who is signed in, and how many were before.
    me: Option<PersonId>,
    account: u64,
    mine: Mine,
    trouble: Option<Trouble>,
}

/// The link that was made last. Older ones still work, and end with the others.
#[derive(Default)]
enum Mine {
    #[default]
    None,
    Coming,
    Ready(CallLink, Millis),
}

/// Where to go. The call by link is left first.
struct Way {
    turn: u64,
    to: To,
}

enum To {
    /// Into a call in a chat.
    Chat(CallAsk),
    Link(CallLink, Arc<str>),
    /// Out of all of them. Told when that is done.
    Out(oneshot::Sender<()>),
}

/// What to do with links, for which account.
enum Of {
    Make(u64),
    End(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Link(LinkWhy),
    /// The call before it was not left, so this one was not joined.
    StillInCall,
}

/// What there is to show.
pub struct Look {
    pub call: Option<(CallLink, LinkView)>,
    pub mine: MyLink,
    pub trouble: Option<Trouble>,
}

/// How long leaving a call may take.
const LEAVE: Duration = Duration::from_secs(5);

impl ByLink {
    pub fn new(
        chat: Arc<Chat>,
        meet: Arc<Meet>,
        media: Arc<dyn Media>,
        runtime: Handle,
        server: Option<String>,
        changed: Arc<dyn Fn() + Send + Sync>,
    ) -> Arc<Self> {
        let (ways, mut to_go) = mpsc::unbounded_channel();
        let (links, mut to_do) = mpsc::unbounded_channel();
        let this = Arc::new(Self {
            chat,
            meet,
            media,
            runtime,
            server,
            changed,
            now: Mutex::default(),
            ways,
            links,
        });
        // They end with it, as nobody can ask anything any more.
        let weak = Arc::downgrade(&this);
        this.runtime.spawn(async move {
            while let Some(way) = to_go.recv().await {
                let Some(this) = weak.upgrade() else { return };
                this.go(way).await;
            }
        });
        let weak = Arc::downgrade(&this);
        this.runtime.spawn(async move {
            while let Some(of) = to_do.recv().await {
                let Some(this) = weak.upgrade() else { return };
                match of {
                    Of::Make(account) => this.make(account).await,
                    Of::End(account) => this.end(account).await,
                }
            }
        });
        this
    }

    /// Everything the window asks of calls comes through here, also of those in chats.
    pub fn ask(&self, ask: ui::CallAsk) {
        use ui::CallAsk as Ask;
        match ask {
            Ask::MakeLink => {
                let mut now = self.now.lock().unwrap();
                if matches!(now.mine, Mine::Coming) {
                    return;
                }
                now.mine = Mine::Coming;
                let _ = self.links.send(Of::Make(now.account));
                drop(now);
                (self.changed)();
            }
            Ask::EndLinks => {
                let account = self.now.lock().unwrap().account;
                let _ = self.links.send(Of::End(account));
            }
            Ask::JoinLink(address) => self.join(&address),
            Ask::Start { .. } | Ask::Join(_) | Ask::Answer { .. } => {
                self.next(To::Chat(crate::calls::ask(ask)))
            }
            Ask::Decline { .. } => self.meet.ask(crate::calls::ask(ask)),
            Ask::Leave => {
                let mut now = self.now.lock().unwrap();
                now.turn += 1;
                // Until it is left, it is shown.
                if let Some((_, call)) = &now.call {
                    call.ask(CallAsk::Leave);
                }
                self.meet.ask(CallAsk::Leave);
            }
            // See `Chosen`, which only leaves the camera of a call to be opened anew.
            Ask::FindDevices | Ask::Use(DeviceKind::Microphone | DeviceKind::Speaker, _) => (),
            Ask::Mute(_) | Ask::Camera(_) | Ask::Share(_) | Ask::Use(DeviceKind::Camera, _) => {
                match &self.now.lock().unwrap().call {
                    Some((_, call)) => call.ask(crate::calls::ask(ask)),
                    None => self.meet.ask(crate::calls::ask(ask)),
                }
            }
        }
    }

    /// Forgets what went wrong.
    pub fn dismiss(&self) {
        let mut now = self.now.lock().unwrap();
        now.trouble = None;
        if let Some((_, call)) = &now.call {
            call.ask(CallAsk::Dismiss);
        }
    }

    /// Leaves whatever call there is, and waits until the others know.
    pub async fn out(&self) {
        let (done, wait) = oneshot::channel();
        self.next(To::Out(done));
        let _ = wait.await;
    }

    fn next(&self, to: To) {
        let mut now = self.now.lock().unwrap();
        now.turn += 1;
        now.trouble = None;
        // While it is locked, so that they come in the order of their turns.
        let _ = self.ways.send(Way { turn: now.turn, to });
    }

    fn is(&self, turn: u64) -> bool {
        self.now.lock().unwrap().turn == turn
    }

    fn join(&self, address: &str) {
        let Some(link) = CallLink::read(address) else {
            return self.failed(Trouble::Link(LinkWhy::Over));
        };
        let there = |now: &Now| now.call.as_ref().is_some_and(|(there, _)| *there == link);
        if there(&self.now.lock().unwrap()) {
            return;
        }
        if let Stage::Ready { me, .. } = self.chat.view().stage {
            self.next(To::Link(link, me.name));
        }
    }

    async fn go(&self, Way { turn, to }: Way) {
        match to {
            To::Out(done) => {
                self.leave_link().await;
                leave(&self.meet).await;
                let _ = done.send(());
            }
            _ if !self.is(turn) => {}
            // An invitation that is over is no reason to leave the call there is.
            To::Chat(CallAsk::Answer { event, .. }) if !self.rings(&event) => {}
            To::Chat(ask) => {
                self.leave_link().await;
                // While it is locked, so that whoever leaves now does so after this.
                let now = self.now.lock().unwrap();
                if now.turn == turn {
                    self.meet.ask(ask);
                }
            }
            To::Link(link, name) => {
                self.leave_link().await;
                if !self.is(turn) {
                    return;
                }
                if !leave(&self.meet).await {
                    return self.failed(Trouble::StillInCall);
                }
                let mut now = self.now.lock().unwrap();
                if now.turn != turn || now.me.is_none() {
                    return;
                }
                let changed = self.changed.clone();
                let options = LinkOptions {
                    name: name.to_string(),
                    muted: false,
                    camera: false,
                    media: self.media.clone(),
                    wake: Box::new(move || changed()),
                };
                let call = LinkCall::join(&self.runtime, link.clone(), options);
                now.call = Some((link, call));
                drop(now);
                (self.changed)();
            }
        }
    }

    fn rings(&self, event: &str) -> bool {
        self.meet.view().invites.iter().any(|invite| &*invite.event == event)
    }

    /// Leaves the call by link. It is shown until that is done.
    async fn leave_link(&self) {
        let over = |now: &Now| {
            let call = now.call.as_ref();
            call.is_none_or(|(_, call)| call.view().ended.is_some())
        };
        if let Some((_, call)) = &self.now.lock().unwrap().call {
            call.ask(CallAsk::Leave);
        }
        let gone = async {
            while !over(&self.now.lock().unwrap()) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let _ = tokio::time::timeout(LEAVE, gone).await;
        // Whatever is left of it ends now.
        self.now.lock().unwrap().call = None;
        (self.changed)();
    }

    /// For the account that is signed in, if it is still this one.
    async fn links(&self, account: u64) -> Option<Result<Links, LinkWhy>> {
        // The account may be on the screen a moment before it can be used.
        let mut client = self.chat.client();
        let there = client.wait_for(Option::is_some);
        let there = tokio::time::timeout(Duration::from_secs(5), there).await;
        let client = there.ok().and_then(|there| there.ok()?.clone());
        if self.now.lock().unwrap().account != account {
            return None;
        }
        let Some(client) = client else {
            return Some(Err(LinkWhy::Failed("the account cannot be used yet".into())));
        };
        Some(Links::new(client, self.server.as_deref()).map_err(Into::into))
    }

    async fn make(&self, account: u64) {
        let Some(links) = self.links(account).await else { return };
        let made = match links {
            Ok(links) => links.make(A_DAY).await,
            Err(why) => Err(why),
        };
        let mut now = self.now.lock().unwrap();
        if now.account != account {
            return;
        }
        match made {
            Ok((link, until)) => now.mine = Mine::Ready(link, until),
            Err(why) => {
                log::warn!("no call link: {why:?}");
                (now.mine, now.trouble) = (Mine::None, Some(Trouble::Link(why)));
            }
        }
        drop(now);
        (self.changed)();
    }

    async fn end(&self, account: u64) {
        let Some(links) = self.links(account).await else { return };
        let ended = match links {
            Ok(links) => links.end_all().await,
            Err(why) => Err(why),
        };
        let mut now = self.now.lock().unwrap();
        if now.account != account {
            return;
        }
        match ended {
            // One that was asked for since is still to be made.
            Ok(()) if matches!(now.mine, Mine::Ready(..)) => now.mine = Mine::None,
            Ok(()) => {}
            Err(why) => {
                log::warn!("call links were not ended: {why:?}");
                now.trouble = Some(Trouble::Link(why));
            }
        }
        drop(now);
        (self.changed)();
    }

    fn failed(&self, why: Trouble) {
        self.now.lock().unwrap().trouble = Some(why);
        (self.changed)();
    }

    /// `me` is who is signed in.
    pub fn look(&self, me: Option<&PersonId>) -> Look {
        let mut now = self.now.lock().unwrap();
        if now.me.as_ref() != me {
            // The call was joined under a name that is gone, and so was one still to be joined.
            let left = now.me.is_some();
            *now = Now {
                me: me.cloned(),
                account: now.account + 1,
                turn: now.turn + 1,
                call: now.call.take(),
                ..Now::default()
            };
            if left {
                let (done, _) = oneshot::channel();
                let _ = self.ways.send(Way { turn: now.turn, to: To::Out(done) });
            }
        }
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        let time = time.map_or(0, |since| since.as_millis() as u64);
        if matches!(now.mine, Mine::Ready(_, until) if until <= time) {
            now.mine = Mine::None;
        }
        let mut call = None;
        if let Some((link, there)) = &now.call {
            let view = there.view();
            match &view.ended {
                None => call = Some((link.clone(), view)),
                Some(why) => {
                    let why = Some(why.clone()).filter(|why| *why != LinkWhy::Left);
                    now.trouble = why.map(Trouble::Link);
                    now.call = None;
                }
            }
        }
        Look {
            call,
            mine: match &now.mine {
                Mine::None => MyLink::None,
                Mine::Coming => MyLink::Coming,
                Mine::Ready(link, until) => {
                    MyLink::Ready { address: link.address().into(), until: *until }
                }
            },
            trouble: now.trouble.clone(),
        }
    }
}

/// Leaves the call in a chat, and waits until the others know. False when that takes too long: it
/// is still on then.
async fn leave(meet: &Meet) -> bool {
    tokio::time::timeout(LEAVE, meet.left()).await.is_ok()
}

/// The server of a call link; nothing when it is none.
pub fn server(address: &str) -> Option<String> {
    let address = CallLink::read(address)?.address();
    address.split('/').nth(2).map(Into::into)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_whole_call_link_names_its_server() {
        let id = "AAAAAAAAAAAAAAAAAAAAAA";
        let secret = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let server = |address: String| super::server(&address);
        let whole = format!("https://calls.example.org:8443/call/{id}#{secret}");
        assert_eq!(server(whole.clone()).as_deref(), Some("calls.example.org:8443"));
        assert_eq!(server(whole[..whole.len() - 1].into()), None);
        assert_eq!(server(format!("https://example.org/call/{id}")), None);
        assert_eq!(server(format!("http://example.org/call/{id}#{secret}")), None);
        assert_eq!(
            server(format!("https://a@example.org/call/{id}#{secret}")).as_deref(),
            Some("example.org")
        );
    }
}
