//! Calls between people with their own devices, through real servers on this machine.

mod together;

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use spjallapp_meet::call::{Call, Seat, VideoKind, now_us};
use spjallapp_meet::link::*;
use spjallapp_meet::*;
use spjallapp_model::{Ask, ChatId, Went};
use together::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ring_answer_talk_and_hang_up() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;

    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    let invite = bjorn.is_rung().await;
    assert!(invite.video);
    assert_eq!((&invite.chat, &invite.from), (&chat, &anna.id()));
    anna.sees("it to ring", |view| (view.current.as_ref()?.stage == Stage::Calling).then_some(()))
        .await;

    bjorn.answers(&chat);
    tokio::join!(anna.is_on(), bjorn.is_on());
    assert!(bjorn.meet.view().invites.is_empty());
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    anna.watches_self().await;
    tokio::join!(anna.watches(&bjorn, VideoKind::Camera), bjorn.watches(&anna, VideoKind::Camera));
    let ongoing = bjorn.sees("the call in the chat", |view| view.chats.get(&chat).cloned()).await;
    assert_eq!(ongoing.who, [anna.id(), bjorn.id()]);
    assert!(ongoing.video && !ongoing.elsewhere);

    // What each of them turns on and off.
    let voice = bjorn.voice(&anna).await;
    anna.meet.ask(CallAsk::Mute(true));
    anna.meet.ask(CallAsk::Camera(false));
    anna.meet.ask(CallAsk::Share(true));
    bjorn
        .sees("only the screen of anna", |view| {
            let current = view.current.as_ref()?;
            let her = current.people.iter().find(|somebody| !somebody.mine)?;
            (her.muted && her.camera.is_none() && her.screen.is_some()).then_some(())
        })
        .await;
    bjorn.watches(&anna, VideoKind::Screen).await;
    bjorn.hears_nothing(&voice).await;
    anna.meet.ask(CallAsk::Mute(false));
    bjorn.hears(&anna).await;

    bjorn.meet.ask(CallAsk::Leave);
    assert_eq!(bjorn.ended().await, Why::Left);
    assert_eq!(anna.ended().await, Why::OtherLeft);
    for person in [&anna, &bjorn] {
        person.sees("no call in the chat", |view| view.chats.is_empty().then_some(())).await;
        assert!(person.meet.view().invites.is_empty());
        remembers(person, &chat, &[|how| matches!(how, Went::Talked(Some(long)) if long > 0)])
            .await;
    }
}

/// The calls in the list of them, newest first, and which of them were missed.
async fn remembers(person: &Person, chat: &ChatId, calls: &[fn(Went) -> bool]) {
    person
        .until("the calls there were", |view| {
            let past = &view.calls.calls;
            let same = past.len() == calls.len()
                && past.iter().zip(calls).all(|(call, is)| call.chat == *chat && is(call.how));
            let missed = past.iter().filter(|call| call.how == Went::Missed).count();
            (same && view.calls.missed == missed as u32).then_some(())
        })
        .await;
}

/// Not in `spjallapp-call`: only together with Matrix are there two libraries that encrypt. All other
/// tests are without encryption on the way to the server, so this would not show in them.
#[tokio::test]
async fn an_encrypted_way_to_the_server_does_not_panic() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("wss://{}", listener.local_addr().unwrap());
    let hangs_up = tokio::spawn(async move { while listener.accept().await.is_ok() {} });
    let seat = Seat { url, token: "none".into(), keys: spjallapp_meet::call::Keys::new() };
    assert!(Call::sit(seat).await.is_err());
    hangs_up.abort();
}

/// Whether calls work on a server that is up, with real addresses, certificates and firewalls:
///   REAL_SERVER=chat.example.org REAL_INVITE=... cargo test -p spjallapp-meet --test calls -- \
///     --ignored --nocapture on_a_real_server
/// It makes two accounts there, `try-…-a` and `try-…-b`, which stay until you remove them.
#[ignore = "needs a server, and leaves accounts on it"]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_a_real_server() {
    let _ = env_logger::builder().is_test(true).try_init();
    let told = |name| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let (server, invite) = (told("REAL_SERVER"), told("REAL_INVITE"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let name = |who| &*format!("try-{}-{who}", now.as_secs()).leak();
    let person = |who| Person::at(name(who), &server, &invite, |_| {});
    let (anna, bjorn) = tokio::join!(person("a"), person("b"));
    let chat = private(&anna, &bjorn).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_rung().await;
    bjorn.answers(&chat);
    tokio::join!(anna.is_on(), bjorn.is_on());
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    tokio::join!(anna.watches(&bjorn, VideoKind::Camera), bjorn.watches(&anna, VideoKind::Camera));
    anna.meet.ask(CallAsk::Leave);
    assert_eq!(bjorn.ended().await, Why::OtherLeft);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn declined_and_given_up() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;

    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    let invite = bjorn.is_rung().await;
    assert!(!invite.video);
    bjorn.declines(&chat);
    assert_eq!(anna.ended().await, Why::Declined);
    assert!(bjorn.meet.view().invites.is_empty());
    bjorn.sees("no call in the chat", |view| view.chats.is_empty().then_some(())).await;

    // The next one is a new call, and rings.
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    anna.meet.ask(CallAsk::Leave);
    assert_eq!(anna.ended().await, Why::Left);
    bjorn.stops_ringing().await;

    // The other way around.
    bjorn.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    assert_eq!(anna.is_called().await.from, bjorn.id());
    anna.answers(&chat);
    tokio::join!(anna.is_on(), bjorn.is_on());
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    let talks = |how| how == Went::Talked(None);
    let unanswered = |how| how == Went::Unanswered;
    remembers(&anna, &chat, &[talks, unanswered, unanswered]).await;
    let (declined, missed) = (|how| how == Went::Declined, |how| how == Went::Missed);
    remembers(&bjorn, &chat, &[talks, missed, declined]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_answers() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) = tokio::join!(
        Person::with("anna", &servers, |options| options.ring_for = Duration::from_secs(6)),
        Person::new("bjorn", &servers)
    );
    let chat = private(&anna, &bjorn).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    assert_eq!(anna.ended().await, Why::NoAnswer);
    bjorn.stops_ringing().await;
    remembers(&anna, &chat, &[|how| how == Went::Unanswered]).await;
    remembers(&bjorn, &chat, &[|how| how == Went::Missed]).await;
    bjorn.chat.ask(Ask::CallsSeen);
    bjorn.until("that it was seen", |view| (view.calls.missed == 0).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn both_call_at_once() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.meet.ask(CallAsk::Start { chat, video: false });
    tokio::join!(anna.is_on(), bjorn.is_on());
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    assert!(anna.meet.view().invites.is_empty() && bjorn.meet.view().invites.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_leaves_a_group_call_cannot_listen_on() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Person::new("anna", &servers),
        Person::new("bjorn", &servers),
        Person::new("dora", &servers)
    );
    let chat = group(&anna, &[&bjorn, &dora]).await;

    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    for person in [&bjorn, &dora] {
        let invite = person.is_called().await;
        assert!(!invite.rings, "a group is only told");
    }
    bjorn.meet.ask(CallAsk::Join(chat.clone()));
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    dora.meet.ask(CallAsk::Join(chat.clone()));
    tokio::join!(anna.is_with(3), bjorn.is_with(3), dora.is_with(3));
    tokio::join!(anna.hears(&dora), bjorn.hears(&dora), dora.hears(&bjorn));
    tokio::join!(bjorn.watches(&anna, VideoKind::Camera), dora.watches(&anna, VideoKind::Camera));

    let kept = dora.meet.keys().expect("the keys of the call");
    let before = anna.meet.keys().unwrap().index();
    dora.meet.ask(CallAsk::Leave);
    dora.ended().await;
    tokio::join!(anna.is_with(2), bjorn.is_with(2));
    // The others change their keys, and still see each other.
    let changed = async {
        while anna.meet.keys().unwrap().index() == before {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), changed).await.expect("a new key");
    bjorn.watches(&anna, VideoKind::Camera).await;

    // Dora may still ask the server for a place, and the server sends her everything.
    let client = dora.chat.client().borrow().clone().unwrap();
    let token = client
        .rtc_livekit_get_token(
            servers.calls.clone(),
            chat.0.as_ref().try_into().unwrap(),
            "m.call#room".into(),
            "somebody-who-listens".into(),
            None,
        )
        .await
        .expect("a place")
        .jwt;
    let (call, mut scene) =
        Call::sit(Seat { url: servers.calls.clone(), token, keys: kept }).await.unwrap();
    let everybody = |call: &Call| {
        call.let_in(call.scene().there.into_iter().map(|(who, _)| who).collect::<HashSet<_>>());
    };
    everybody(&call);
    let find = async {
        loop {
            let found = scene.borrow().members.iter().find_map(|member| member.camera.clone());
            if let Some(video) = found {
                return video;
            }
            scene.changed().await.unwrap();
            everybody(&call);
        }
    };
    let video =
        tokio::time::timeout(Duration::from_secs(20), find).await.expect("the camera of anna");
    let seen = Video { id: "kept".into(), track: video.track.clone() };
    assert_eq!(sharpness(&seen, Duration::from_secs(8)).await, None, "the old keys still work");
    assert!(video.bytes().await > 10_000, "nothing came, so this says nothing");
    call.leave().await;

    // She can come back, and is let in properly.
    dora.meet.ask(CallAsk::Join(chat));
    dora.watches(&anna, VideoKind::Camera).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_chat_server_goes_and_comes_back() {
    let Some(mut servers) = servers() else { return };
    // Long enough for the others not to miss them before the server is back.
    let patient = |options: &mut Options| options.gone_after = Duration::from_secs(15);
    let (anna, bjorn) = tokio::join!(
        Person::with("anna", &servers, patient),
        Person::with("bjorn", &servers, patient)
    );
    let chat = private(&anna, &bjorn).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    bjorn.watches(&anna, VideoKind::Camera).await;

    servers.stop_chat();
    tokio::time::sleep(Duration::from_secs(3)).await;
    // What is said goes another way.
    bjorn.watches(&anna, VideoKind::Camera).await;
    servers.start_chat().unwrap();
    // Longer than it takes the server to miss somebody who gives no sign of life.
    tokio::time::sleep(Duration::from_secs(20)).await;
    tokio::join!(anna.is_on(), bjorn.is_on());
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    bjorn.watches(&anna, VideoKind::Camera).await;
    // And the call can be ended.
    anna.meet.ask(CallAsk::Leave);
    assert_eq!(bjorn.ended().await, Why::OtherLeft);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_dies_is_gone_soon() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Person::new("anna", &servers),
        Person::new("bjorn", &servers),
        Person::new("dora", &servers)
    );
    let chat = group(&anna, &[&bjorn, &dora]).await;
    // Not the one who made the group: everybody can begin its first call.
    bjorn.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    anna.is_called().await;
    anna.meet.ask(CallAsk::Join(chat.clone()));
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));

    // No goodbye.
    drop(bjorn);
    let died = std::time::Instant::now();
    anna.is_with(1).await;
    println!("gone after {:?}", died.elapsed());
    assert!(died.elapsed() < Duration::from_secs(25));
    dora.sees("only anna in the call", |view| {
        (view.chats.get(&chat)?.who == [anna.id()]).then_some(())
    })
    .await;

    // A proper goodbye when the app is closed.
    let Person { meet, chat: account, .. } = anna;
    meet.stop().await;
    account.close().await;
    let closed = std::time::Instant::now();
    dora.sees("no call", |view| view.chats.is_empty().then_some(())).await;
    println!("gone after {:?}", closed.elapsed());
    assert!(closed.elapsed() < Duration::from_secs(5));
}

/// Anybody with the password, or the server itself, can add a device to an account. Only its
/// owner can sign it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unsigned_device_is_not_in_the_call() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    let stranger = Stranger::new("bjorn", &servers).await;

    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_called().await;
    // It says that it answers. For all it knows it is in the call.
    stranger.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    stranger.is_connected().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let current = anna.meet.view().current.expect("still calling");
    assert_eq!(current.stage, Stage::Calling, "somebody else answered");
    assert_eq!(current.people.len(), 1);
    assert!(!bjorn.meet.view().invites.is_empty(), "it rings on, for the right one");

    bjorn.answers(&chat);
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    tokio::time::sleep(Duration::from_secs(5)).await;
    tokio::join!(anna.is_with(2), bjorn.is_with(2));
    // It is where the videos go through, and nobody gave it a key.
    let current = stranger.meet.view().current.expect("still there");
    let heard = current.people.iter().find(|them| !them.mine && them.link == Link::Ok);
    assert_eq!(heard, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn answered_on_another_device() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) = tokio::join!(Person::new("anna", &servers), Person::new("bjorn", &servers));
    let phone = Person::unsigned("bjorn", &servers).await;
    bjorn.signs(&phone).await;
    let chat = private(&anna, &bjorn).await;
    phone.until("the chat", |view| view.chats.iter().any(|c| c.id == chat).then_some(())).await;

    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    tokio::join!(bjorn.is_called(), phone.is_called());
    phone.declines(&chat);
    assert_eq!(anna.ended().await, Why::Declined);
    bjorn.stops_ringing().await;

    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    tokio::join!(bjorn.is_called(), phone.is_called());
    phone.answers(&chat);
    tokio::join!(anna.hears(&phone), phone.hears(&anna));
    bjorn.stops_ringing().await;
    assert!(bjorn.meet.view().current.is_none());
    bjorn
        .sees("the call on the other device", |view| view.chats.get(&chat)?.elsewhere.then_some(()))
        .await;
}

/// Everything is sent again, under other names, when the connection had to be made from scratch.
/// What was off must stay off, and what is turned off then must be off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_microphone_obeys_after_a_new_connection() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    let line = anna.meet.call().unwrap();
    let mute = |off| anna.meet.ask(CallAsk::Mute(off));

    println!("off afterwards");
    connects_anew(&line, || {}).await;
    bjorn.hears(&anna).await;
    let voice = bjorn.voice(&anna).await;
    mute(true);
    bjorn.hears_nothing(&voice).await;
    mute(false);
    bjorn.hears(&anna).await;

    println!("off before");
    mute(true);
    anna.is_muted(true).await;
    connects_anew(&line, || {}).await;
    let hears = bjorn.meet.call().unwrap();
    is_silent(&arrives(&hears, &line).await).await;
    assert!(is_off(&line), "it is on, and the window says it is off");
    mute(false);
    bjorn.hears(&anna).await;

    println!("off in between");
    connects_anew(&line, || mute(true)).await;
    anna.is_muted(true).await;
    is_silent(&arrives(&hears, &line).await).await;
    assert!(is_off(&line), "it is on, and the window says it is off");
    mute(false);
    bjorn.hears(&anna).await;

    println!("the camera");
    bjorn.watches(&anna, VideoKind::Camera).await;
    connects_anew(&line, || anna.meet.ask(CallAsk::Camera(false))).await;
    let has_none = |view: &CallsView| {
        let current = view.current.as_ref()?;
        current.people.iter().all(|them| them.mine || them.camera.is_none()).then_some(())
    };
    bjorn.sees("no camera", has_none).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(line.sent().len(), 1, "only the microphone");
    anna.meet.ask(CallAsk::Camera(true));
    bjorn.watches(&anna, VideoKind::Camera).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_leaves_the_chat_leaves_its_call() {
    let Some(servers) = servers() else { return };
    let media = Arc::new(Stubborn::default());
    let open = media.open.clone();
    let (anna, bjorn) = tokio::join!(
        Person::new("anna", &servers),
        Person::with("bjorn", &servers, |options| options.media = media)
    );
    let phone = Person::unsigned("bjorn", &servers).await;
    bjorn.signs(&phone).await;
    let chat = group(&anna, &[&bjorn]).await;
    phone.until("the chat", |view| view.chats.iter().any(|c| c.id == chat).then_some(())).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    bjorn.meet.ask(CallAsk::Join(chat.clone()));
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    assert_eq!(open.load(Ordering::SeqCst), 1);

    phone.chat.ask(Ask::Leave(chat));
    assert_eq!(bjorn.ended().await, Why::Left);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(open.load(Ordering::SeqCst), 0, "the microphone is still open");
    assert!(bjorn.meet.view().chats.is_empty());
    anna.is_with(1).await;
}

/// Hung up at any moment of joining, the call is over for everybody, and the next one works.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hung_up_while_it_is_joined() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    for wait in [0, 20, 60, 120, 250, 500] {
        println!("after {wait} ms");
        anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
        tokio::time::sleep(Duration::from_millis(wait)).await;
        anna.meet.ask(CallAsk::Leave);
        anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
        anna.sees("it to ring", |view| {
            // The first one may be seen to have ended.
            assert!(view.ended.as_ref().is_none_or(|ended| ended.why == Why::Left), "{view:?}");
            (view.current.as_ref()?.stage == Stage::Calling).then_some(())
        })
        .await;
        bjorn.is_called().await;
        anna.meet.ask(CallAsk::Leave);
        assert_eq!(anna.ended().await, Why::Left);
        bjorn
            .sees("no call", |view| {
                (view.invites.is_empty() && view.chats.is_empty()).then_some(())
            })
            .await;
    }
    // Nothing comes after the others were told that nobody is there.
    anna.meet.ask(CallAsk::Start { chat, video: false });
    anna.meet.ask(CallAsk::Leave);
    assert_eq!(anna.ended().await, Why::Left);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let view = bjorn.meet.view();
    assert!(view.invites.is_empty() && view.chats.is_empty(), "{view:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_old_invitation_does_not_end_another_call() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Person::new("anna", &servers),
        Person::new("bjorn", &servers),
        Person::new("dora", &servers)
    );
    let from_anna = private(&anna, &bjorn).await;
    let with_dora = group(&dora, &[&bjorn]).await;
    dora.meet.ask(CallAsk::Start { chat: with_dora.clone(), video: false });
    bjorn.is_called().await;
    bjorn.meet.ask(CallAsk::Join(with_dora.clone()));
    bjorn.hears(&dora).await;

    let calls = || anna.meet.ask(CallAsk::Start { chat: from_anna.clone(), video: false });
    let answers = |invite: &Invite| {
        let (chat, event) = (invite.chat.clone(), invite.event.clone());
        bjorn.meet.ask(CallAsk::Answer { chat, event });
    };
    calls();
    let old = bjorn.is_called().await;
    anna.meet.ask(CallAsk::Leave);
    bjorn.stops_ringing().await;
    let talks_on = async || {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let view = bjorn.meet.view();
        assert_eq!(view.current.expect("the call with dora").chat, with_dora);
        assert_eq!(view.ended, None);
        bjorn.hears(&dora).await;
    };
    answers(&old);
    talks_on().await;

    anna.ended().await;
    calls();
    let new = bjorn.is_called().await;
    assert_ne!(old.event, new.event);
    answers(&old);
    bjorn.meet.ask(CallAsk::Decline { chat: from_anna.clone(), event: old.event.clone() });
    talks_on().await;
    assert_eq!(*bjorn.meet.view().invites, [new.clone()]);

    answers(&new);
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    assert_eq!(bjorn.meet.view().current.unwrap().chat, from_anna);
}

/// Android rings while the app is closed. It is answered in the app, which opens for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_still_rings_when_the_app_is_opened_again() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    let before = bjorn.is_rung().await;
    let bjorn = bjorn.reopens().await;
    let again = bjorn.is_rung().await;
    assert_eq!(before.event, again.event);
    bjorn.answers(&chat);
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
}

/// It is not said to be anything else than what it is, whenever that is found out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_that_nobody_is_in() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    for _ in 0..4 {
        bjorn.meet.ask(CallAsk::Join(chat.clone()));
        assert_eq!(bjorn.ended().await, Why::Nobody);
        bjorn.meet.ask(CallAsk::Dismiss);
        bjorn.sees("it to be forgotten", |view| view.ended.is_none().then_some(())).await;
    }
    // Anna may see him go in and out again.
    anna.sees("no call", |view| view.chats.is_empty().then_some(())).await;
}

/// The caller of a group waits on when somebody has answered and left. That one is not to be
/// called again on another device.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn answered_once_is_answered() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, dora) = tokio::join!(
        Person::new("anna", &servers),
        Person::new("bjorn", &servers),
        Person::new("dora", &servers)
    );
    let phone = Person::unsigned("bjorn", &servers).await;
    bjorn.signs(&phone).await;
    let chat = group(&anna, &[&bjorn, &dora]).await;
    phone.until("the chat", |view| view.chats.iter().any(|c| c.id == chat).then_some(())).await;

    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    tokio::join!(bjorn.is_called(), phone.is_called(), dora.is_called());
    phone.answers(&chat);
    tokio::join!(anna.hears(&phone), bjorn.stops_ringing());
    phone.meet.ask(CallAsk::Leave);
    phone.ended().await;
    let only_anna = |view: &CallsView| (view.chats.get(&chat)?.who == [anna.id()]).then_some(());
    tokio::join!(bjorn.sees("only anna", only_anna), phone.sees("only anna", only_anna));
    for _ in 0..20 {
        assert!(bjorn.meet.view().invites.is_empty(), "the computer is called again");
        assert!(phone.meet.view().invites.is_empty(), "the phone is called again");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        !dora.meet.view().invites.is_empty(),
        "nobody is called any more, so this says nothing"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_microphone_that_works_later() {
    let Some(servers) = servers() else { return };
    let media = Arc::new(Stubborn::default());
    media.fails.store(2, Ordering::SeqCst);
    let (anna, bjorn) = tokio::join!(
        Person::new("anna", &servers),
        Person::with("bjorn", &servers, |options| options.media = media)
    );
    let chat = private(&anna, &bjorn).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    let trouble = |view: &CallsView| view.current.as_ref()?.trouble.clone();
    bjorn.sees("what is wrong", trouble).await;
    bjorn.is_muted(true).await;
    // The others can be heard all the same.
    bjorn.hears(&anna).await;

    bjorn.meet.ask(CallAsk::Dismiss);
    bjorn.sees("it to be forgotten", |view| trouble(view).is_none().then_some(())).await;
    bjorn.meet.ask(CallAsk::Mute(false));
    bjorn.sees("what is wrong", trouble).await;
    bjorn.is_muted(true).await;
    bjorn.meet.ask(CallAsk::Mute(false));
    bjorn.is_muted(false).await;
    assert_eq!(trouble(&bjorn.meet.view()), None);
    anna.hears(&bjorn).await;
}

/// There is a speaker and no microphone, until one is connected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_has_no_microphone_listens() {
    let Some(servers) = servers() else { return };
    let media = Arc::new(Stubborn::default());
    media.missing.store(1, Ordering::SeqCst);
    let (anna, bjorn) = tokio::join!(
        Person::new("anna", &servers),
        Person::with("bjorn", &servers, |options| options.media = media.clone())
    );
    let chat = private(&anna, &bjorn).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    let trouble = |view: &CallsView| view.current.as_ref()?.trouble.clone();
    assert_eq!(&*bjorn.sees("what is wrong", trouble).await, "there is no microphone");
    bjorn.is_muted(true).await;
    bjorn.hears(&anna).await;
    let sent = bjorn.meet.call().unwrap().sent().len();
    assert_eq!(sent, 0, "a microphone that is not there is sent");

    bjorn.meet.ask(CallAsk::Mute(false));
    bjorn.is_muted(false).await;
    assert_eq!(trouble(&bjorn.meet.view()), None);
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    assert_eq!(media.open.load(Ordering::SeqCst), 1);
}

/// Waits until something is so, for what no window shows.
async fn comes(what: &str, is: impl Fn() -> bool) {
    let is = async {
        while !is() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), is).await.unwrap_or_else(|_| panic!("{what}"));
}

/// Muted for a while, the microphone itself is off, and with it the system's light. It stays so
/// whatever the connection does, until it is unmuted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_muted_microphone_is_turned_off() {
    let Some(servers) = servers() else { return };
    let media = Arc::new(Stubborn::default());
    let (anna, bjorn) = tokio::join!(
        Person::with("anna", &servers, |options| options.media = media.clone()),
        Person::new("bjorn", &servers)
    );
    let chat = private(&anna, &bjorn).await;
    let listens = || media.listens.lock().unwrap().clone();
    let trouble = |view: &CallsView| view.current.as_ref()?.trouble.clone();
    let mute = |off| anna.meet.ask(CallAsk::Mute(off));
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    bjorn.hears(&anna).await;
    let line = anna.meet.call().unwrap();
    assert!(!listens().is_empty() && listens().iter().all(|on| *on), "{:?}", listens());

    println!("only for a moment");
    let before = listens().len();
    mute(true);
    anna.is_muted(true).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    mute(false);
    bjorn.hears(&anna).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(listens().len(), before, "it was turned off and on for nothing");

    println!("for longer");
    mute(true);
    comes("it stays on", || listens().last() == Some(&false)).await;
    let before = listens();
    connects_anew(&line, || {}).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(listens(), before, "a new connection turned it on");
    assert!(is_off(&line));
    // The others are still heard.
    anna.hears(&bjorn).await;

    println!("it does not start again");
    media.deaf.store(1, Ordering::SeqCst);
    mute(false);
    assert_eq!(&*anna.sees("what is wrong", trouble).await, "the microphone does not start");
    anna.is_muted(true).await;
    assert!(is_off(&line));
    mute(false);
    bjorn.hears(&anna).await;
    anna.is_muted(false).await;
    assert_eq!(trouble(&anna.meet.view()), None);
    assert_eq!(listens().last(), Some(&true));

    println!("sent anew, it is seen again whether it works");
    let before = listens().len();
    connects_anew(&line, || {}).await;
    comes("nobody looks", || listens().len() > before).await;
    bjorn.hears(&anna).await;

    println!("it stops in the middle");
    let breaks = |what| media.breaking.lock().unwrap().as_ref().unwrap().send(what).unwrap();
    breaks(Broken::Speaker(anyhow::anyhow!("no speaker")));
    assert_eq!(&*anna.sees("what is wrong", trouble).await, "no speaker");
    anna.is_muted(false).await;
    breaks(Broken::Microphone(anyhow::anyhow!("no microphone")));
    anna.is_muted(true).await;
    assert_eq!(trouble(&anna.meet.view()).as_deref(), Some("no microphone"));
    let before = listens().len();
    mute(false);
    bjorn.hears(&anna).await;
    assert_eq!(listens()[before..], [true]);
}

/// Who joins muted has the microphone turned on when they unmute, and not before.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_joins_muted_is_not_listened_to() {
    let Some(servers) = servers() else { return };
    let (_account, link, _) = makes_a_link(&servers, A_DAY).await;
    let media = Arc::new(Stubborn::default());
    let options = LinkOptions {
        name: "Anna".into(),
        muted: true,
        camera: false,
        media: media.clone(),
        wake: Box::new(|| {}),
    };
    let anna = LinkCall::join(&tokio::runtime::Handle::current(), link.clone(), options);
    let bjorn = joins(&link, "Björn", Arc::new(MadeUp::default()));
    link_hears(&anna).await;
    let line = anna.call().unwrap();
    connects_anew(&line, || {}).await;
    assert!(is_off(&line));
    assert!(media.listens.lock().unwrap().is_empty(), "it was turned on");
    anna.ask(CallAsk::Mute(false));
    link_hears(&bjorn).await;
    assert_eq!(*media.listens.lock().unwrap(), [true]);
}

/// The user is asked about the camera, and turns it off again or hangs up instead of an answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_camera_that_is_not_wanted_any_more_is_not_opened() {
    let Some(servers) = servers() else { return };
    let media = Arc::new(Stubborn::default());
    let (anna, bjorn) = tokio::join!(
        Person::with("anna", &servers, |options| options.media = media.clone()),
        Person::new("bjorn", &servers)
    );
    let chat = private(&anna, &bjorn).await;
    let waits = |count| {
        let media = media.clone();
        move || media.waiting.load(Ordering::SeqCst) == count
    };
    let filmed = || media.filmed.load(Ordering::SeqCst);
    media.asks.store(true, Ordering::SeqCst);
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    bjorn.hears(&anna).await;
    for ask in [CallAsk::Camera as fn(bool) -> CallAsk, CallAsk::Share] {
        anna.meet.ask(ask(true));
        comes("nobody is asked", waits(1)).await;
        anna.meet.ask(ask(false));
        comes("it still waits", waits(0)).await;
        assert_eq!(filmed(), 0);
    }
    // Another one is chosen while the first is being opened.
    anna.meet.ask(CallAsk::Camera(true));
    comes("nobody is asked", waits(1)).await;
    media.asks.store(false, Ordering::SeqCst);
    bjorn.watches(&anna, VideoKind::Camera).await;
    assert_eq!(filmed(), 1);
    anna.meet.ask(CallAsk::Camera(false));

    media.asks.store(true, Ordering::SeqCst);
    anna.meet.ask(CallAsk::Camera(true));
    comes("nobody is asked", waits(1)).await;
    anna.meet.ask(CallAsk::Leave);
    comes("it still waits", waits(0)).await;
    assert_eq!(anna.ended().await, Why::Left);

    // And before the call is joined.
    anna.meet.ask(CallAsk::Start { chat, video: true });
    comes("nobody is asked", waits(1)).await;
    anna.meet.ask(CallAsk::Leave);
    comes("it still waits", waits(0)).await;
    assert_eq!(filmed(), 1, "it was opened after all");
}

/// Bjorn starts over in the middle of the call. Anna never made sure of him: she goes on hearing
/// him, and is told until she says that it is all right.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_has_other_keys_is_shown_to_have() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    let who = bjorn.id();
    let changed = |changed: bool| {
        let who = who.clone();
        move |view: &CallsView| {
            let current = view.current.as_ref()?;
            let them = current.people.iter().find(|them| them.person == who)?;
            (them.changed == changed && them.link == Link::Ok).then_some(())
        }
    };
    anna.sees("nothing about Bjorn", changed(false)).await;
    bjorn.chat.ask(Ask::StartOver { password: PASSWORD.into() });
    anna.sees("that Bjorn has other keys", changed(true)).await;
    // Also with the next keys, and on a new connection.
    connects_anew(&bjorn.meet.call().unwrap(), || {}).await;
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    anna.sees("it still", changed(true)).await;
    // Whoever joins later sees it from the start.
    anna.meet.ask(CallAsk::Leave);
    assert_eq!(anna.ended().await, Why::Left);
    bjorn.ended().await;
    bjorn.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    anna.is_called().await;
    anna.answers(&chat);
    anna.sees("it in the next call", changed(true)).await;
    anna.chat.ask(Ask::AcceptChange(who.clone()));
    anna.sees("nothing about Bjorn", changed(false)).await;
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
}

/// Keys change while cameras and screens are being sent. In the end all is under the last key.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn keys_that_change_while_something_is_sent() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    bjorn.watches(&anna, VideoKind::Camera).await;
    let (keys, line) = (anna.meet.keys().unwrap(), anna.meet.call().unwrap());
    let me = line.me();
    let theirs = bjorn.meet.keys().unwrap();
    let mut index = keys.index();
    for round in 0..60u8 {
        if round % 6 == 0 {
            anna.meet.ask(CallAsk::Share(round % 12 == 0));
        }
        if round % 10 == 0 {
            anna.meet.ask(CallAsk::Camera(round % 20 == 10));
        }
        index = index.wrapping_add(1);
        let key = vec![round; 16];
        theirs.set(me, index, key.clone());
        keys.set(me, index, key);
        keys.send_under(index);
        tokio::time::sleep(Duration::from_millis(u64::from(round) * 7 % 60)).await;
    }
    anna.meet.ask(CallAsk::Share(true));
    anna.meet.ask(CallAsk::Camera(true));
    comes("not all is sent", || videos(&line) == 2).await;
    let all = || {
        let sent = line.sent().into_iter();
        sent.map(|sent| (sent.is_encrypted(), sent.key_index())).collect::<Vec<_>>()
    };
    let last = [(true, Some(i32::from(index))); 3];
    comes(&format!("not all is under {index}: {:?}", all()), || all() == last).await;
    let sharp = (VideoKind::Camera, VideoKind::Screen);
    tokio::join!(bjorn.watches(&anna, sharp.0), bjorn.watches(&anna, sharp.1), bjorn.hears(&anna));
    assert_eq!(all(), last, "an old key came back");
}

/// Turned off while the call's server has not yet taken it: the camera is let go of at once, and
/// nobody sees anything of it later.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_camera_turned_off_too_soon_is_never_seen() {
    let Some(mut servers) = servers() else { return };
    let media = Arc::new(Stubborn::default());
    let (anna, bjorn) = tokio::join!(
        Person::with("anna", &servers, |options| options.media = media.clone()),
        Person::new("bjorn", &servers)
    );
    let chat = private(&anna, &bjorn).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    let line = anna.meet.call().unwrap();
    let films = async |count: usize| {
        let done = async {
            while media.filming.load(Ordering::SeqCst) != count {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(Duration::from_millis(1500), done).await.is_ok()
    };
    let asks = [CallAsk::Camera as fn(bool) -> CallAsk, CallAsk::Share];
    for ask in asks {
        servers.pause_calls();
        anna.meet.ask(ask(true));
        let on = films(1).await;
        // Long enough for the server to have been asked.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let sent = videos(&line);
        anna.meet.ask(ask(false));
        let off = films(0).await;
        servers.resume_calls();
        assert!(on, "it was never turned on");
        assert_eq!(sent, 0, "it was already sent, so this says nothing");
        assert!(off, "it is still on");
        for _ in 0..100 {
            let view = bjorn.meet.view();
            let seen = |them: &Somebody| them.camera.is_some() || them.screen.is_some();
            assert!(!view.current.unwrap().people.iter().any(seen), "it is seen after all");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(videos(&line), 0);
    }
    // It still works.
    anna.meet.ask(CallAsk::Camera(true));
    bjorn.watches(&anna, VideoKind::Camera).await;
}

/// Unplugged, or stopped with the system's own button.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_ends_by_itself_is_shown_to_be_off() {
    let Some(servers) = servers() else { return };
    let media = Arc::new(Stubborn::default());
    let (anna, bjorn) = tokio::join!(
        Person::with("anna", &servers, |options| options.media = media.clone()),
        Person::new("bjorn", &servers)
    );
    let chat = private(&anna, &bjorn).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    bjorn.watches(&anna, VideoKind::Camera).await;
    let ends = |why| media.ending.lock().unwrap().take().unwrap().send(why).unwrap();

    ends(Some(anyhow::anyhow!("the camera was unplugged")));
    let trouble = anna.sees("the camera off", |view| {
        let current = view.current.as_ref()?;
        (!current.camera).then_some(current.trouble.clone())
    });
    assert_eq!(trouble.await.as_deref(), Some("the camera was unplugged"));
    bjorn.sees_no_video(&anna).await;

    anna.meet.ask(CallAsk::Dismiss);
    anna.meet.ask(CallAsk::Share(true));
    bjorn.watches(&anna, VideoKind::Screen).await;
    ends(None);
    let trouble = anna.sees("the screen off", |view| {
        let current = view.current.as_ref()?;
        (!current.sharing).then_some(current.trouble.clone())
    });
    assert_eq!(trouble.await, None, "whoever stopped it knows");
    bjorn.sees_no_video(&anna).await;
    assert_eq!(media.filming.load(Ordering::SeqCst), 0);

    anna.meet.ask(CallAsk::Camera(true));
    bjorn.watches(&anna, VideoKind::Camera).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_camera_in_the_middle_of_a_call() {
    let Some(servers) = servers() else { return };
    let media = Arc::new(MadeUp::default());
    let (anna, bjorn) = tokio::join!(
        Person::with("anna", &servers, |options| options.media = media.clone()),
        Person::new("bjorn", &servers)
    );
    let chat = private(&anna, &bjorn).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_called().await;
    bjorn.answers(&chat);
    let mut old = bjorn.finds(&anna, VideoKind::Camera, None).await;
    is_negative("bjorn", &old, false).await;
    let second = media.found().cameras[1].id.clone();
    // One that is not connected is replaced by whatever there is.
    for (camera, negative) in [(second, true), ("unplugged".into(), false)] {
        media.choose(Chosen { camera: Some(camera), ..Default::default() });
        anna.meet.ask(CallAsk::OtherCamera);
        let new = bjorn.finds(&anna, VideoKind::Camera, Some(&old)).await;
        is_negative("bjorn", &new, negative).await;
        old = new;
        assert!(anna.meet.view().current.unwrap().camera);
    }

    // It does not turn the camera on.
    anna.meet.ask(CallAsk::Camera(false));
    anna.meet.ask(CallAsk::OtherCamera);
    bjorn.sees_no_video(&anna).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(videos(&anna.meet.call().unwrap()), 0);
}

/// Joining can take long, and the invitation may be settled by then.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settled_while_it_is_being_answered() {
    let Some(servers) = servers() else { return };
    let media = Arc::new(Stubborn::default());
    let (anna, bjorn) = tokio::join!(
        Person::new("anna", &servers),
        Person::with("bjorn", &servers, |options| {
            options.media = media.clone();
            options.joining_takes = Duration::from_secs(4);
        })
    );
    let phone = Person::unsigned("bjorn", &servers).await;
    bjorn.signs(&phone).await;
    let chat = private(&anna, &bjorn).await;
    phone.until("the chat", |view| view.chats.iter().any(|c| c.id == chat).then_some(())).await;
    let answers = async || {
        anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
        tokio::join!(bjorn.is_called(), phone.is_called());
        bjorn.answers(&chat);
        bjorn.sees("it to be joined", |view| view.current.as_ref().map(|_| ())).await;
    };
    let is_out = async || {
        assert_eq!(bjorn.ended().await, Why::Nobody);
        assert_eq!(media.filmed.load(Ordering::SeqCst), 0, "the camera was on");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(media.open.load(Ordering::SeqCst), 0, "the microphone is still open");
    };

    println!("given up");
    answers().await;
    anna.meet.ask(CallAsk::Leave);
    is_out().await;
    anna.sees("no call", |view| view.chats.is_empty().then_some(())).await;

    println!("declined on the phone");
    answers().await;
    phone.declines(&chat);
    is_out().await;
    assert_eq!(anna.ended().await, Why::Declined);

    println!("answered on the phone");
    answers().await;
    phone.answers(&chat);
    is_out().await;
    tokio::join!(anna.hears(&phone), phone.hears(&anna));
}

/// What was asked just before is over as well, however far it had got.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn who_has_left_is_in_no_call() {
    let Some(mut servers) = servers() else { return };
    let (anna, bjorn, chat) = two(&servers).await;
    anna.meet.left().await;
    for wait in [0, 0, 5, 50, 300] {
        anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
        tokio::time::sleep(Duration::from_millis(wait)).await;
        anna.meet.left().await;
        for _ in 0..50 {
            assert_eq!(anna.meet.view().current, None, "after {wait} ms");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let none = |view: &CallsView| (view.invites.is_empty() && view.chats.is_empty()).then_some(());
    bjorn.sees("no call", none).await;

    // Signed out right after it, or after hanging up just before: the server has missed nobody yet,
    // so it is the goodbye that arrived.
    let client = anna.chat.client().borrow().clone().unwrap();
    for hung_up in [true, false] {
        anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
        bjorn.is_called().await;
        bjorn.answers(&chat);
        tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
        if hung_up {
            anna.meet.ask(CallAsk::Leave);
        }
        anna.meet.left().await;
        assert_eq!(anna.meet.view().current, None);
        if !hung_up {
            client.logout().await.unwrap();
        }
        let left = std::time::Instant::now();
        assert_eq!(bjorn.ended().await, Why::OtherLeft);
        println!("gone after {:?}", left.elapsed());
        assert!(left.elapsed() < Duration::from_secs(2));
    }

    // Nobody waits for ever for a server that is away.
    bjorn.sees("no call", none).await;
    bjorn.meet.ask(CallAsk::Start { chat, video: false });
    bjorn
        .sees("it to ring", |view| (view.current.as_ref()?.stage == Stage::Calling).then_some(()))
        .await;
    servers.stop_chat();
    let start = std::time::Instant::now();
    bjorn.meet.left().await;
    assert_eq!(bjorn.meet.view().current, None);
    println!("without the server: {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// They joined it as a group's call, which goes on when somebody leaves. Then it turns out that the
/// chat is private, and new devices come in the same moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_that_turns_out_to_be_private() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) = tokio::join!(Person::new("anna", &servers), Person::new("bjorn", &servers));
    let chat = group(&anna, &[&bjorn]).await;
    let client = anna.chat.client().borrow().clone().unwrap();
    let room = client.get_room(chat.0.as_ref().try_into().unwrap()).unwrap();
    let talk = async || {
        anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: false });
        bjorn.is_called().await;
        bjorn.meet.ask(CallAsk::Join(chat.clone()));
        tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    };

    println!("after he left");
    talk().await;
    bjorn.meet.ask(CallAsk::Leave);
    anna.is_with(1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    anna.is_with(1).await;
    room.set_is_direct(true).await.unwrap();
    assert_eq!(anna.ended().await, Why::OtherLeft);

    println!("before he leaves, with a new device");
    room.set_is_direct(false).await.unwrap();
    anna.sees("no call", |view| view.chats.is_empty().then_some(())).await;
    talk().await;
    room.set_is_direct(true).await.unwrap();
    tokio::join!(Person::unsigned("bjorn", &servers), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        bjorn.meet.ask(CallAsk::Leave);
    });
    assert_eq!(anna.ended().await, Why::OtherLeft);
}

/// Without the chat's server nobody knows who is in the call, and after a while the others do not
/// see us in it either.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_sent_while_nobody_knows_who_is_there() {
    let Some(mut servers) = servers() else { return };
    let (anna, bjorn) = tokio::join!(Person::new("anna", &servers), Person::new("bjorn", &servers));
    let chat = group(&anna, &[&bjorn]).await;
    anna.meet.ask(CallAsk::Start { chat: chat.clone(), video: true });
    bjorn.is_called().await;
    bjorn.meet.ask(CallAsk::Join(chat));
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    bjorn.watches(&anna, VideoKind::Camera).await;
    let voice = bjorn.voice(&anna).await;
    let sends = || {
        let line = anna.meet.call().unwrap();
        line.sent().iter().filter(|one| !one.track.is_silent()).count()
    };
    assert_eq!(sends(), 2);

    servers.stop_chat();
    anna.sees("the loss", |view| (view.current.as_ref()?.stage == Stage::Lost).then_some(())).await;
    assert_eq!(sends(), 0);
    bjorn.hears_nothing(&voice).await;
    // The user has not turned anything off.
    let current = anna.meet.view().current.unwrap();
    assert!(!current.muted && current.camera);

    servers.start_chat().unwrap();
    tokio::join!(anna.is_on(), bjorn.is_on());
    tokio::join!(anna.hears(&bjorn), bjorn.hears(&anna));
    bjorn.watches(&anna, VideoKind::Camera).await;
    assert_eq!(sends(), 2);
}

/// Joins a call by link, for what goes for these as it does for the others.
fn joins(link: &CallLink, name: &str, media: Arc<dyn Media>) -> LinkCall {
    let options =
        LinkOptions { name: name.into(), muted: false, camera: true, media, wake: Box::new(|| {}) };
    LinkCall::join(&tokio::runtime::Handle::current(), link.clone(), options)
}

async fn link_sees<T>(call: &LinkCall, what: &str, look: impl Fn(&LinkView) -> Option<T>) -> T {
    let found = async {
        loop {
            if let Some(found) = look(&call.view()) {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let found = tokio::time::timeout(Duration::from_secs(40), found).await;
    found.unwrap_or_else(|_| panic!("waited in vain for {what}: {:#?}", call.view()))
}

/// The microphone of the only other one, once it can be heard.
async fn link_voice(call: &LinkCall) -> spjallapp_meet::call::webrtc::audio_track::RtcAudioTrack {
    link_sees(call, "the voice", |view| {
        let current = view.current.as_ref()?;
        current.people.iter().find(|them| !them.mine && !them.muted && them.link == Link::Ok)?;
        Some(call.call()?.scene().members.into_iter().next()?.voice?.track)
    })
    .await
}

async fn link_hears(call: &LinkCall) {
    let heard = async {
        while tone(&listen(link_voice(call).await, Duration::from_millis(700)).await) < 0.9 {}
    };
    tokio::time::timeout(Duration::from_secs(40), heard).await.expect("the tone");
}

async fn makes_a_link(servers: &Alone, lasts: Duration) -> (Person, CallLink, u64) {
    let anna = Person::new("anna", servers).await;
    let client = anna.chat.client().borrow().clone().unwrap();
    let links = Links::new(client, Some(&servers.links)).unwrap();
    let (link, until) = links.make(lasts).await.unwrap();
    (anna, link, until)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn by_link_the_microphone_obeys_as_well() {
    let Some(servers) = servers() else { return };
    let (_account, link, _) = makes_a_link(&servers, A_DAY).await;
    let media = Stubborn::default();
    media.fails.store(1, Ordering::SeqCst);
    let anna = joins(&link, "Anna", Arc::new(media));
    let bjorn = joins(&link, "Björn", Arc::new(MadeUp::default()));
    let is_muted = |view: &LinkView| Some(view.current.as_ref()?.muted);
    let muted = async |muted: bool| {
        link_sees(&anna, "the microphone", |view| (is_muted(view)? == muted).then_some(())).await;
    };
    let trouble = |view: &LinkView| view.current.as_ref()?.trouble.clone();
    link_sees(&anna, "what is wrong", trouble).await;
    muted(true).await;
    link_hears(&anna).await;
    anna.ask(CallAsk::Mute(false));
    muted(false).await;
    assert_eq!(trouble(&anna.view()), None);
    link_hears(&bjorn).await;

    let line = anna.call().unwrap();
    connects_anew(&line, || {}).await;
    link_hears(&bjorn).await;
    let voice = link_voice(&bjorn).await;
    anna.ask(CallAsk::Mute(true));
    is_silent(&voice).await;
    anna.ask(CallAsk::Mute(false));
    link_hears(&bjorn).await;
    connects_anew(&line, || {
        anna.ask(CallAsk::Mute(true));
        anna.ask(CallAsk::Camera(false));
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let sent = line.sent();
    assert!(sent.len() == 1 && sent[0].track.is_silent(), "{} are sent", sent.len());
    is_silent(&arrives(&bjorn.call().unwrap(), &line).await).await;
    assert!(is_off(&line));
    anna.ask(CallAsk::Mute(false));
    link_hears(&bjorn).await;
}

/// The link's end is kept to when the server for links is not there to say so.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_runs_out_without_its_server() {
    let Some(mut servers) = servers() else { return };
    let (_account, link, until) = makes_a_link(&servers, Duration::from_secs(10)).await;
    let call = joins(&link, "Anna", Arc::new(MadeUp::default()));
    link_sees(&call, "when it ends", |view| (view.until == Some(until)).then_some(())).await;
    servers.stop_links();
    // A new connection does not make it last longer.
    connects_anew(&call.call().unwrap(), || {}).await;
    let why = link_sees(&call, "the end", |view| view.ended.clone()).await;
    assert_eq!(why, LinkWhy::Over);
    let late = (now_us() / 1000) as i64 - until as i64;
    assert!((0..2000).contains(&late), "{late} ms");
}

/// The call's server does not answer, and the server for links does not know what time it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_runs_out_while_it_is_joined() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let nobody = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let calls = format!("ws://{}", nobody.local_addr().unwrap());
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let place = format!("http://{}", server.local_addr().unwrap());
    let link = CallLink::read(&format!("{place}/call/{}#{}", "A".repeat(22), "A".repeat(43)));
    let hour = 60 * 60 * 1000;
    let until = (now_us() / 1000) as u64 - hour;
    let told = serde_json::json!({
        "url": calls, "token": "a.b.c", "who": "anna", "until": until, "left": 3000,
    });
    tokio::spawn(async move {
        loop {
            let (mut asker, _) = server.accept().await.unwrap();
            let _ = asker.read(&mut [0; 4096]).await;
            let told = told.to_string();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close";
            let answer = format!("{head}\r\ncontent-length: {}\r\n\r\n{told}", told.len());
            let _ = asker.write_all(answer.as_bytes()).await;
        }
    });
    let start = std::time::Instant::now();
    let media = Arc::new(Stubborn::default());
    let call = joins(&link.unwrap(), "Anna", media.clone());
    let why = link_sees(&call, "the end", |view| view.ended.clone()).await;
    assert_eq!(why, LinkWhy::Over);
    let took = start.elapsed();
    assert!((2900..6000).contains(&took.as_millis()), "{took:?}");
    assert_eq!(media.filming.load(Ordering::SeqCst), 0);
}
