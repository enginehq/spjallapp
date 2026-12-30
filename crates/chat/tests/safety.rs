//! New devices, lost devices and people who are not who they were.

mod together;

use spjallapp_chat::matrix_sdk::Client;
use spjallapp_chat::matrix_sdk::ruma::RoomId;
use spjallapp_chat::matrix_sdk::ruma::api::client::backup::{
    create_backup_version, get_backup_info, get_latest_backup_info,
};
use spjallapp_model::*;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;
use together::{Device, PASSWORD, servers};

/// Two people in a private chat, with one message from Anna.
async fn a_chat(servers: &spjallapp_servers::Servers) -> (Device, Device, ChatId) {
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", servers), Device::sign_up("bjorn", servers));
    anna.chat.ask(Ask::StartPrivate(bjorn.id()));
    anna.open().await;
    let id = bjorn.accept().await;
    anna.joined(2).await;
    anna.say("The code is 4711");
    bjorn.hears("The code is 4711").await;
    (anna, bjorn, id)
}

async fn opened(device: &Device, id: &ChatId) {
    device
        .until("the chat in the list", |view| {
            view.chats.iter().find(|chat| &chat.id == id).map(|_| ())
        })
        .await;
    device.chat.ask(Ask::Open(id.clone()));
    device.open().await;
}

fn client(device: &Device) -> Client {
    device.chat.client().borrow().clone().expect("signed in")
}

/// Makes a recovery key, and waits until everything is behind it.
async fn recovery_key(device: &Device) -> String {
    new_key(device, Ask::MakeRecoveryKey).await
}

async fn new_key(device: &Device, ask: Ask) -> String {
    device.chat.ask(ask);
    let key = device.until("a recovery key", |view| view.safety.new_key.clone()).await;
    device.chat.ask(Ask::KeyWrittenDown);
    device
        .until("a backup", |view| {
            (view.safety.new_key.is_none() && view.safety.backup == Backup::On).then_some(())
        })
        .await;
    let backups = client(device).encryption().backups();
    backups.wait_for_steady_state().await.unwrap();
    key.to_string()
}

/// The backup that the server has.
async fn backup(device: &Device) -> get_latest_backup_info::v3::Response {
    let ask = get_latest_backup_info::v3::Request::new();
    client(device).send(ask).await.expect("a backup")
}

/// Writes the keys to a chat that are on a device to a file, and says which they are.
async fn keys(device: &Device, chat: &ChatId, to: PathBuf) -> HashSet<String> {
    let mut keys = HashSet::new();
    let encryption = client(device).encryption();
    let wanted = encryption.export_room_keys(to, PASSWORD, |key| {
        let here = key.room_id().as_str() == &*chat.0;
        if here {
            keys.insert(key.session_id().to_owned());
        }
        here
    });
    wanted.await.unwrap();
    keys
}

async fn state(device: &Device, wanted: spjallapp_model::Device) {
    device
        .until("the state of the device", |view| (view.safety.device == wanted).then_some(()))
        .await;
}

async fn step<T>(device: &Device, what: &str, is: impl Fn(&CheckStep) -> Option<T>) -> T {
    device.until(what, |view| is(&view.safety.checking.as_ref()?.step)).await
}

/// Which comparing is on the screen.
fn checking(device: &Device) -> std::sync::Arc<str> {
    device.chat.view().safety.checking.expect("a comparing").id
}

fn compare(step: &CheckStep) -> Option<Vec<(std::sync::Arc<str>, std::sync::Arc<str>)>> {
    match step {
        CheckStep::Compare(pictures) => Some(pictures.clone()),
        _ => None,
    }
}

/// `a` asked `b`: both see the same pictures and say so.
async fn same_pictures(a: &Device, b: &Device) {
    step(b, "the question", |step| (*step == CheckStep::Asked).then_some(())).await;
    b.chat.ask(Ask::CheckAccept(checking(b)));
    let (at_a, at_b) =
        tokio::join!(step(a, "the pictures", compare), step(b, "the pictures", compare));
    assert_eq!(at_a.len(), 7);
    assert_eq!(at_a, at_b);
    a.chat.ask(Ask::CheckSame(checking(a)));
    // Two people do not press within the same few milliseconds. When they do,
    // the SDK may send its last two messages in the wrong order, and one of
    // them waits until the time is up.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    b.chat.ask(Ask::CheckSame(checking(b)));
    for device in [a, b] {
        step(device, "the end", |step| (*step == CheckStep::Done).then_some(())).await;
        device.chat.ask(Ask::CheckCancel(checking(device)));
        device
            .until("nothing left of it", |view| view.safety.checking.is_none().then_some(()))
            .await;
    }
}

/// Whoever wants it was told this about the backup.
fn sign_out(told: Backup) -> Ask {
    Ask::SignOut { anyway: false, told }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_device_and_its_recovery_key() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    bjorn.chat.ask(Ask::MakeRecoveryKey);
    let key = bjorn.until("a recovery key", |view| view.safety.new_key.clone()).await;
    bjorn.chat.ask(Ask::KeyWrittenDown);
    bjorn
        .until("a backup", |view| {
            (view.safety.new_key.is_none() && view.safety.backup == Backup::On).then_some(())
        })
        .await;
    bjorn.say("I have it");
    anna.hears("I have it").await;
    // The backup is made in the background.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    // Bjorn's computer falls into the sea, and he signs in on a new one.
    drop(bjorn);
    let bjorn = Device::sign_in("bjorn", &servers).await;
    state(&bjorn, spjallapp_model::Device::Unconfirmed).await;
    opened(&bjorn, &id).await;
    bjorn
        .until("a locked message", |view| {
            together::find(view, |message| matches!(message.body, Body::Locked(_)))
        })
        .await;
    // A key that is not the one.
    bjorn.chat.ask(Ask::UseRecoveryKey("EsTc 1234 5678 abcd".into()));
    bjorn.until("a complaint", |view| view.trouble.clone()).await;
    bjorn.chat.ask(Ask::Dismiss);

    bjorn.chat.ask(Ask::UseRecoveryKey(key.to_string()));
    state(&bjorn, spjallapp_model::Device::Trusted).await;
    let (_, old) = bjorn.hears("The code is 4711").await;
    assert!(old.doubt.as_ref().is_some_and(|doubt| doubt.contains("backup")));
    // And Anna can go on as if nothing had happened.
    anna.say("Welcome back");
    bjorn.hears("Welcome back").await;
    bjorn.say("Dry again");
    let (_, dry) = anna.hears("Dry again").await;
    assert_eq!(dry.doubt, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_device_is_confirmed_by_the_first() {
    let Some(servers) = servers() else { return };
    let (anna, first, id) = a_chat(&servers).await;
    let second = Device::sign_in("bjorn", &servers).await;
    state(&second, spjallapp_model::Device::Unconfirmed).await;

    // Until then nobody sends it anything it can read.
    opened(&second, &id).await;
    anna.say("Only for the first");
    first.hears("Only for the first").await;
    second
        .until("a locked message", |view| {
            together::find(view, |message| matches!(message.body, Body::Locked(_)))
        })
        .await;

    second.chat.ask(Ask::CheckMyDevice);
    same_pictures(&second, &first).await;
    state(&second, spjallapp_model::Device::Trusted).await;
    anna.say("For both");
    first.hears("For both").await;
    second.hears("For both").await;
    second.say("From the second");
    let (_, from) = anna.hears("From the second").await;
    assert_eq!(from.doubt, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_people_make_sure_of_each_other() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, _) = a_chat(&servers).await;
    anna.chat.ask(Ask::CheckPerson(bjorn.id()));
    same_pictures(&anna, &bjorn).await;
    let id = bjorn.id();
    anna.until("Bjorn checked", |view| {
        let open = view.open.as_ref()?;
        let bjorn = open.members.iter().find(|member| member.person.id == id)?;
        (bjorn.trust == Trust::Checked).then_some(())
    })
    .await;

    // Asking again and seeing other pictures.
    bjorn.chat.ask(Ask::CheckPerson(anna.id()));
    step(&anna, "the question", |step| (*step == CheckStep::Asked).then_some(())).await;
    anna.chat.ask(Ask::CheckAccept(checking(&anna)));
    step(&anna, "the pictures", compare).await;
    anna.chat.ask(Ask::CheckCancel(checking(&anna)));
    for device in [&anna, &bjorn] {
        let why = step(device, "the warning", |step| match step {
            CheckStep::Stopped(why) => Some(why.clone()),
            _ => None,
        })
        .await;
        assert!(why.contains("not the same"), "{why}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_has_two_devices_answers_on_either() {
    let Some(servers) = servers() else { return };
    let (anna, first, _) = a_chat(&servers).await;
    let second = Device::sign_in("bjorn", &servers).await;
    state(&second, spjallapp_model::Device::Unconfirmed).await;
    second.chat.ask(Ask::CheckMyDevice);
    same_pictures(&second, &first).await;
    state(&second, spjallapp_model::Device::Trusted).await;

    let id = first.id();
    anna.until("both devices", |view| {
        let open = view.open.as_ref()?;
        let bjorn = open.members.iter().find(|member| member.person.id == id)?;
        (bjorn.trust != Trust::Changed).then_some(())
    })
    .await;
    // Both are asked, once Anna has heard of the second.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        assert!(std::time::Instant::now() < deadline, "the second is not asked");
        anna.chat.ask(Ask::CheckPerson(id.clone()));
        step(&first, "the question", |step| (*step == CheckStep::Asked).then_some(())).await;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        if second.chat.view().safety.checking.is_some() {
            break;
        }
        anna.chat.ask(Ask::CheckCancel(checking(&anna)));
        first
            .until("nothing left of it", |view| view.safety.checking.is_none().then_some(()))
            .await;
    }
    same_pictures(&anna, &second).await;
    first.until("nothing to answer", |view| view.safety.checking.is_none().then_some(())).await;
    // And again right away, on the other one.
    anna.chat.ask(Ask::CheckPerson(id));
    same_pictures(&anna, &first).await;
}

/// A keychain that is locked when it is needed.
#[derive(Default)]
struct Locked {
    open: std::sync::atomic::AtomicBool,
    secret: std::sync::Mutex<Option<Vec<u8>>>,
}

impl spjallapp_chat::Secrets for Locked {
    fn read(&self) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(self.secret.lock().unwrap().clone())
    }

    fn write(&self, secret: &[u8]) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.open.load(std::sync::atomic::Ordering::Relaxed),
            "the keychain is locked"
        );
        *self.secret.lock().unwrap() = Some(secret.into());
        Ok(())
    }

    fn remove(&self) -> anyhow::Result<()> {
        *self.secret.lock().unwrap() = None;
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_keychain_nobody_is_signed_in() {
    let Some(servers) = servers() else { return };
    let first = Device::sign_up("anna", &servers).await;
    let locked = std::sync::Arc::new(Locked::default());
    let other = Device::with("anna", locked.clone());
    let sign_in = || {
        other.chat.ask(Ask::SignIn {
            server: servers.chat.clone(),
            name: "anna".into(),
            password: PASSWORD.into(),
        });
    };
    other
        .until("the sign-in window", |view| {
            matches!(view.stage, Stage::SignedOut { .. }).then_some(())
        })
        .await;
    sign_in();
    let why = other
        .until("a reason", |view| match &view.stage {
            Stage::SignedOut { busy: false, why: Some(why) } => Some(why.clone()),
            _ => None,
        })
        .await;
    assert!(why.contains("the keychain is locked"), "{why}");
    // Nothing goes on behind that window, and nothing is left of it.
    assert!(other.chat.client().borrow().is_none());
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert!(matches!(other.chat.view().stage, Stage::SignedOut { .. }));
    assert_eq!(std::fs::read_dir(other.store()).unwrap().count(), 0);
    first.chat.ask(Ask::MyDevices);
    first
        .until("only the first device", |view| (view.safety.devices.len() == 1).then_some(()))
        .await;

    locked.open.store(true, std::sync::atomic::Ordering::Relaxed);
    sign_in();
    other.until("signed in", |view| matches!(view.stage, Stage::Ready { .. }).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wrong_password_and_a_taken_name() {
    let Some(servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    let why = async |device: &Device| {
        device
            .until("a reason", |view| match &view.stage {
                Stage::SignedOut { busy: false, why: Some(why) } => Some(why.to_string()),
                _ => None,
            })
            .await
    };
    let other = Device::new("anna");
    other.chat.ask(Ask::SignIn {
        server: servers.chat.clone(),
        name: "anna".into(),
        password: "guess".into(),
    });
    assert_eq!(why(&other).await, "Wrong name or password");
    let mut new = NewAccount {
        server: servers.chat.clone(),
        name: "anna".into(),
        password: PASSWORD.into(),
        invite: spjallapp_servers::INVITE.into(),
    };
    let other = Device::new("anna");
    other.chat.ask(Ask::SignUp(new.clone()));
    assert_eq!(why(&other).await, "Somebody has that name already");
    new.name = "dora".into();
    new.invite = "guess".into();
    let other = Device::new("dora");
    other.chat.ask(Ask::SignUp(new.clone()));
    assert_eq!(why(&other).await, "The server did not accept the invite code");
    // Nothing of these tries is left on the disk.
    assert_eq!(std::fs::read_dir(other.store()).unwrap().count(), 0);

    // Signing out leaves nothing either.
    anna.chat.ask(sign_out(Backup::Off));
    anna.until("signed out", |view| matches!(view.stage, Stage::SignedOut { .. }).then_some(()))
        .await;
    assert_eq!(std::fs::read_dir(anna.store()).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_lost_by_signing_out_right_after_making_a_key() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    for n in 0..5 {
        anna.say(&format!("Number {n}"));
    }
    bjorn.hears("Number 4").await;
    bjorn.chat.ask(Ask::MakeRecoveryKey);
    let key = bjorn.until("a recovery key", |view| view.safety.new_key.clone()).await;
    bjorn.chat.ask(Ask::KeyWrittenDown);
    bjorn.chat.ask(sign_out(Backup::Off));
    bjorn
        .until("signed out", |view| matches!(view.stage, Stage::SignedOut { .. }).then_some(()))
        .await;
    let bjorn = Device::sign_in("bjorn", &servers).await;
    state(&bjorn, spjallapp_model::Device::Unconfirmed).await;
    bjorn.chat.ask(Ask::UseRecoveryKey(key.to_string()));
    state(&bjorn, spjallapp_model::Device::Trusted).await;
    opened(&bjorn, &id).await;
    for words in ["The code is 4711", "Number 0", "Number 4"] {
        bjorn.hears(words).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_signs_out_with_a_key_they_have_not_seen_or_a_backup_that_is_gone() {
    let Some(servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    let behind = async |times: u32| {
        anna.until("a warning", |view| (view.safety.behind == times).then_some(())).await
    };
    // She has no backup, but was told that she has one.
    anna.chat.ask(sign_out(Backup::On));
    behind(1).await;
    // The key is still being made.
    anna.chat.ask(Ask::MakeRecoveryKey);
    anna.chat.ask(sign_out(Backup::Off));
    behind(2).await;
    assert!(anna.chat.view().safety.new_key.is_some());
    anna.chat.ask(Ask::SignOut { anyway: true, told: Backup::Off });
    behind(3).await;
    anna.chat.ask(Ask::KeyWrittenDown);
    anna.chat.ask(sign_out(Backup::On));
    anna.until("signed out", |view| matches!(view.stage, Stage::SignedOut { .. }).then_some(()))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_that_nobody_wrote_down_is_shown_again() {
    let Some(mut servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    recovery_key(&anna).await;
    anna.chat.ask(Ask::MakeRecoveryKey);
    let key = anna.until("a recovery key", |view| view.safety.new_key.clone()).await;
    // Whether it is worth something is only known when the server says so.
    servers.stop_chat();
    let anna = anna.restart().await;
    anna.until("offline", |view| (view.line == Line::Offline).then_some(())).await;
    assert_eq!(anna.chat.view().safety.new_key, None);
    servers.start_chat().unwrap();
    let again = anna.until("the same key", |view| view.safety.new_key.clone()).await;
    assert_eq!(again, key);
    anna.chat.ask(Ask::KeyWrittenDown);
    let anna = anna.restart().await;
    anna.until("online", |view| (view.line == Line::Online).then_some(())).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(anna.chat.view().safety.new_key, None);
}

/// Wherever it ends, there is no backup that nobody has a key to.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_is_made_after_all_when_the_app_just_ends() {
    let Some(servers) = servers() else { return };
    let servers = std::sync::Arc::new(servers);
    for (name, wait) in [("anna", 5), ("bjorn", 15), ("dora", 30), ("einar", 60), ("freyja", 150)] {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let addresses = servers.clone();
        let device = runtime.spawn(async move { Device::sign_up(name, &addresses).await });
        let device = device.await.unwrap();
        device.chat.ask(Ask::MakeRecoveryKey);
        tokio::time::sleep(Duration::from_millis(wait)).await;
        let seen = device.chat.view().safety.new_key.is_some();
        let device = device.crash(runtime);
        device.until("online", |view| (view.line == Line::Online).then_some(())).await;
        for _ in 0..100 {
            if device.chat.view().safety.new_key.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let Some(key) = device.chat.view().safety.new_key else {
            // It ended before anything was begun.
            assert!(!seen);
            assert_ne!(device.chat.view().safety.backup, Backup::On);
            continue;
        };
        eprintln!("{name}: there again, seen before the end: {seen}");
        device.chat.ask(Ask::KeyWrittenDown);
        let on = |view: &View| (view.safety.backup == Backup::On).then_some(());
        device.until("a backup", on).await;
        let other = Device::sign_in(name, &servers).await;
        state(&other, spjallapp_model::Device::Unconfirmed).await;
        other.chat.ask(Ask::UseRecoveryKey(key.to_string()));
        state(&other, spjallapp_model::Device::Trusted).await;
        other.until("the backup", on).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_that_nobody_wrote_down_is_forgotten_when_somebody_starts_over() {
    let Some(servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    anna.chat.ask(Ask::MakeRecoveryKey);
    anna.until("a recovery key", |view| view.safety.new_key.clone()).await;
    let home = anna.close().await;
    let other = Device::sign_in("anna", &servers).await;
    state(&other, spjallapp_model::Device::Unconfirmed).await;
    other.chat.ask(Ask::StartOver { password: PASSWORD.into() });
    state(&other, spjallapp_model::Device::Trusted).await;
    let anna = Device::open_again("anna", home);
    state(&anna, spjallapp_model::Device::Unconfirmed).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let view = anna.chat.view();
    assert_eq!((view.safety.new_key, view.trouble), (None, None));
    // It does not hold her back either.
    let told = anna.chat.view().safety.backup;
    anna.chat.ask(sign_out(told));
    anna.until("signed out", |view| matches!(view.stage, Stage::SignedOut { .. }).then_some(()))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_signs_out_when_another_backup_took_the_place_of_theirs() {
    let Some(servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    recovery_key(&anna).await;
    let ask = create_backup_version::v3::Request::new(backup(&anna).await.algorithm);
    client(&anna).send(ask).await.unwrap();
    // With nothing to upload her device has not heard of it.
    assert_eq!(anna.chat.view().safety.backup, Backup::On);
    anna.chat.ask(sign_out(Backup::On));
    anna.until("a warning", |view| (view.safety.behind == 1).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_signs_out_while_a_key_is_being_made() {
    let Some(mut servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    recovery_key(&anna).await;
    servers.stop_chat();
    // Whoever asks it something waits for an answer that does not come.
    let address = servers.chat.strip_prefix("http://").unwrap();
    let _silence = std::net::TcpListener::bind(address).unwrap();
    anna.chat.ask(Ask::MakeRecoveryKey);
    anna.chat.ask(Ask::SignOut { anyway: true, told: Backup::On });
    anna.until("a warning", |view| (view.safety.behind == 1).then_some(())).await;
    assert!(matches!(anna.chat.view().stage, Stage::Ready { .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_waits_for_a_message_that_is_not_sent() {
    let Some(mut servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    anna.chat.ask(Ask::StartGroup { name: "Alone".into(), who: vec![] });
    anna.open().await;
    servers.stop_chat();
    anna.say("Nobody has read this yet");
    anna.message("Nobody has read this yet", |_| true).await;
    anna.chat.ask(sign_out(Backup::Off));
    anna.until("a warning", |view| (view.safety.behind == 1).then_some(())).await;
    assert!(matches!(anna.chat.view().stage, Stage::Ready { .. }));
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_waits_for_a_backup_that_does_not_come() {
    let Some(mut servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    recovery_key(&anna).await;
    bjorn.chat.ask(Ask::StartGroup { name: "Alone".into(), who: vec![] });
    let id = bjorn.open().await.id.clone();
    bjorn.say("Only the key to this matters");
    bjorn.hears("Only the key to this matters").await;
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("keys");
    assert_eq!(keys(&bjorn, &id, file.clone()).await.len(), 1);

    // Anna gets a key while the server is away, and has written nothing that is still to be sent.
    servers.stop_chat();
    let encryption = client(&anna).encryption();
    let got = encryption.import_room_keys(file, PASSWORD).await.unwrap();
    assert_eq!(got.imported_count, 1);
    anna.chat.ask(sign_out(Backup::Off));
    anna.until("a warning", |view| (view.safety.behind == 1).then_some(())).await;
    assert!(matches!(anna.chat.view().stage, Stage::Ready { .. }));
    anna.chat.ask(Ask::SignOut { anyway: true, told: Backup::On });
    anna.until("signed out", |view| matches!(view.stage, Stage::SignedOut { .. }).then_some(()))
        .await;
    assert_eq!(std::fs::read_dir(anna.store()).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_key_takes_the_place_of_a_backup_that_cannot_be_opened() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    // Somebody else's backup is one that Anna cannot open.
    let locked = backup(&bjorn).await.algorithm;
    let lock = async || {
        let ask = create_backup_version::v3::Request::new(locked.clone());
        client(&anna).send(ask).await.unwrap();
    };
    lock().await;
    anna.chat.ask(Ask::StartGroup { name: "Notes".into(), who: vec![] });
    let id = anna.open().await.id.clone();
    // The key to this has nowhere to go, and so Anna's device hears of it.
    anna.say("Under the third stone");
    anna.hears("Under the third stone").await;
    let backups = client(&anna).encryption().backups();
    for _ in 0..200 {
        if !backups.are_enabled().await {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!backups.are_enabled().await);
    let no_key = |view: &View| (view.safety.backup == Backup::Off).then_some(());
    anna.until("no backup", no_key).await;

    // A device that is not confirmed has no business replacing it.
    let other = Device::sign_in("anna", &servers).await;
    state(&other, spjallapp_model::Device::Unconfirmed).await;
    other.until("no backup", no_key).await;
    let before = backup(&anna).await.version;
    other.chat.ask(Ask::MakeRecoveryKey);
    let why = other.until("a complaint", |view| view.trouble.clone()).await;
    assert!(why.contains("Confirm this device first"), "{why}");
    assert_eq!(backup(&anna).await.version, before);
    drop(other);

    // What is in it would be gone, so she is asked first.
    let asked = |view: &View| view.safety.other_backup.clone();
    anna.chat.ask(Ask::MakeRecoveryKey);
    anna.until("a question", asked).await;
    anna.chat.ask(Ask::KeepBackup);
    anna.until("no question", |view| view.safety.other_backup.is_none().then_some(())).await;
    assert_eq!(backup(&anna).await.version, before);
    anna.chat.ask(Ask::MakeRecoveryKey);
    let agreed = anna.until("a question", asked).await;
    assert_eq!(*agreed, *before);
    // By the time that she says yes it is another one, which she was not asked about.
    lock().await;
    let newer = backup(&anna).await.version;
    anna.chat.ask(Ask::ReplaceBackup(agreed));
    let next = |view: &View| view.safety.other_backup.clone().filter(|name| **name == *newer);
    let agreed = anna.until("another question", next).await;
    assert_eq!(backup(&anna).await.version, newer);
    let first = new_key(&anna, Ask::ReplaceBackup(agreed)).await;
    // Nothing was deleted, should it have been a mistake.
    let old = get_backup_info::v3::Request::new(newer);
    client(&anna).send(old).await.expect("the old backup");
    let mine = backup(&anna).await.version;
    assert_ne!(mine, before);
    // And once more, before her device has noticed that there is another one.
    lock().await;
    anna.chat.ask(Ask::MakeRecoveryKey);
    let agreed = anna.until("a question", asked).await;
    assert_ne!(backup(&anna).await.version, mine);
    assert!(anna.chat.view().safety.new_key.is_none());
    let second = new_key(&anna, Ask::ReplaceBackup(agreed)).await;
    assert_ne!(first, second);

    let other = Device::sign_in("anna", &servers).await;
    state(&other, spjallapp_model::Device::Unconfirmed).await;
    other.chat.ask(Ask::UseRecoveryKey(second));
    state(&other, spjallapp_model::Device::Trusted).await;
    // Anna's first device could give it the key to a message too, but not the backup.
    other.until("the backup", |view| (view.safety.backup == Backup::On).then_some(())).await;
    opened(&other, &id).await;
    other.hears("Under the third stone").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn old_keys_come_for_a_chat_that_is_joined_later() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn) =
        tokio::join!(Device::sign_up("anna", &servers), Device::sign_up("bjorn", &servers));
    anna.chat.ask(Ask::StartGroup { name: "Boat house".into(), who: vec![bjorn.id()] });
    anna.open().await;
    let id = bjorn.accept().await;
    anna.joined(2).await;
    anna.say("The oars are in the shed");
    bjorn.hears("The oars are in the shed").await;
    let folder = tempfile::tempdir().unwrap();
    let old = keys(&bjorn, &id, folder.path().join("old")).await;
    assert_eq!(old.len(), 1);
    let key = recovery_key(&bjorn).await;
    bjorn.chat.ask(Ask::Leave(id.clone()));
    anna.joined(1).await;

    // His new device gets the key to the backup while he is not in that chat, and is closed.
    let laptop = Device::sign_in("bjorn", &servers).await;
    state(&laptop, spjallapp_model::Device::Unconfirmed).await;
    laptop.chat.ask(Ask::UseRecoveryKey(key));
    laptop.until("the backup", |view| (view.safety.backup == Backup::On).then_some(())).await;
    let laptop = laptop.restart().await;
    laptop.until("the backup", |view| (view.safety.backup == Backup::On).then_some(())).await;

    anna.chat.ask(Ask::Invite(bjorn.id()));
    laptop.invited().await;
    // Nobody opens it.
    let room = RoomId::parse(&*id.0).unwrap();
    client(&bjorn).join_room_by_id(&room).await.unwrap();
    let came = async {
        for n in 0.. {
            let new = keys(&laptop, &id, folder.path().join(format!("new {n}"))).await;
            if old.is_subset(&new) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), came).await.expect("the old keys");
}

#[tokio::test(flavor = "multi_thread")]
async fn everything_is_lost_and_bjorn_starts_over() {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    // Anna made sure of him, so she must hear that he is not the same.
    anna.chat.ask(Ask::CheckPerson(bjorn.id()));
    same_pictures(&anna, &bjorn).await;
    recovery_key(&bjorn).await;
    let kept = backup(&bjorn).await;
    assert!(kept.count > 0u32.into());
    let old = bjorn.id();
    drop(bjorn);
    let bjorn = Device::sign_in("bjorn", &servers).await;
    state(&bjorn, spjallapp_model::Device::Unconfirmed).await;

    opened(&bjorn, &id).await;
    bjorn.say("I have lost everything");
    let why = bjorn
        .until("a message held back", |view| {
            let (_, message) =
                together::find(view, |message| matches!(message.sent, Sent::Failed(_)))?;
            Some(message.sent.clone())
        })
        .await;
    assert_eq!(why, Sent::Failed("Confirm this device first".into()));

    let guess = "guess".to_string();
    bjorn.chat.ask(Ask::StartOver { password: guess });
    let why = bjorn.until("a complaint", |view| view.trouble.clone()).await;
    assert_eq!(&*why, "The password is wrong");
    bjorn.chat.ask(Ask::Dismiss);
    state(&bjorn, spjallapp_model::Device::Unconfirmed).await;
    // Whoever guesses destroys nothing.
    let still = backup(&bjorn).await;
    assert_eq!((still.version, still.count), (kept.version.clone(), kept.count));

    let password = PASSWORD.to_string();
    bjorn.chat.ask(Ask::StartOver { password });
    state(&bjorn, spjallapp_model::Device::Trusted).await;
    // He gets a new backup a moment after that.
    let backups = client(&bjorn).encryption().backups();
    let new = async {
        while !backups.are_enabled().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), new).await.expect("a new backup");
    assert_ne!(backup(&bjorn).await.version, kept.version);
    // What was held back has gone by itself.
    bjorn.message("I have lost everything", |message| message.sent == Sent::Yes).await;
    let trust = |view: &View| {
        let open = view.open.as_ref()?;
        let bjorn = open.members.iter().find(|member| member.person.id == old)?;
        Some(bjorn.trust)
    };
    anna.until("a warning about Bjorn", |view| (trust(view) == Some(Trust::Changed)).then_some(()))
        .await;
    // Nothing goes to somebody who may be pretending, until Anna says so.
    anna.say("Is it you?");
    anna.until("a message held back", |view| {
        together::find(view, |message| matches!(message.sent, Sent::Failed(_)))
    })
    .await;
    anna.chat.ask(Ask::AcceptChange(old.clone()));
    anna.until("Bjorn as he is now", |view| (trust(view) == Some(Trust::Unchecked)).then_some(()))
        .await;
    // It goes by itself after that.
    bjorn.hears("Is it you?").await;
    // And what he said before that can be read.
    anna.hears("I have lost everything").await;
    bjorn.say("Yes");
    bjorn.message("Yes", |message| message.sent == Sent::Yes).await;
    let (_, yes) = anna.hears("Yes").await;
    assert_eq!(yes.doubt, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_came_before_a_change_was_accepted_can_be_read_after_it() {
    accepted_late(true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_chat_shows_what_came_before_a_change_was_accepted() {
    accepted_late(false).await;
}

async fn accepted_late(open: bool) {
    let Some(servers) = servers() else { return };
    let (anna, bjorn, id) = a_chat(&servers).await;
    let who = bjorn.id();
    anna.chat.ask(Ask::CheckPerson(who.clone()));
    same_pictures(&anna, &bjorn).await;
    drop(bjorn);
    let bjorn = Device::sign_in("bjorn", &servers).await;
    state(&bjorn, spjallapp_model::Device::Unconfirmed).await;
    bjorn.chat.ask(Ask::StartOver { password: PASSWORD.into() });
    state(&bjorn, spjallapp_model::Device::Trusted).await;
    opened(&bjorn, &id).await;
    // No chat is open when the app has just started.
    let anna = if open { anna } else { anna.restart().await };
    bjorn.say("It is me");
    bjorn.hears("It is me").await;
    if open {
        anna.until("a locked message", |view| {
            together::find(view, |message| matches!(message.body, Body::Locked(_)))
        })
        .await;
    }
    // Longer than it is tried again by itself: people do not answer at once.
    tokio::time::sleep(Duration::from_secs(22)).await;
    anna.chat.ask(Ask::AcceptChange(who));
    let read = async {
        anna.until("the message in the list", |view| {
            let chat = view.chats.iter().find(|chat| chat.id == id)?;
            (&*chat.last.as_ref()?.text == "It is me").then_some(())
        })
        .await;
        if open {
            anna.hears("It is me").await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), read).await.expect("the message soon after that");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stolen_device_is_signed_out_and_the_password_changed() {
    let Some(servers) = servers() else { return };
    let anna = Device::sign_up("anna", &servers).await;
    let stolen = Device::sign_in("anna", &servers).await;
    anna.chat.ask(Ask::MyDevices);
    let devices = anna
        .until("two devices", |view| {
            let devices = &view.safety.devices;
            (devices.len() == 2).then(|| devices.clone())
        })
        .await;
    assert!(devices[0].this && devices[0].confirmed);
    assert!(!devices[1].this && !devices[1].confirmed);

    anna.chat
        .ask(Ask::RemoveDevice { device: devices[1].id.to_string(), password: PASSWORD.into() });
    anna.until("one device", |view| (view.safety.devices.len() == 1).then_some(())).await;
    stolen
        .until("signed out", |view| {
            matches!(view.stage, Stage::SignedOut { why: Some(_), .. }).then_some(())
        })
        .await;
    assert_eq!(std::fs::read_dir(stolen.store()).unwrap().count(), 0);

    let new = "another good one".to_string();
    let old = PASSWORD.to_string();
    anna.chat.ask(Ask::ChangePassword { old, new: new.clone() });
    // It is done when the new one opens the door.
    for _ in 0..50 {
        let again = Device::new("anna");
        again.chat.ask(Ask::SignIn {
            server: servers.chat.clone(),
            name: "anna".into(),
            password: new.clone(),
        });
        let inside = again
            .until("an answer", |view| match &view.stage {
                Stage::Ready { .. } => Some(true),
                Stage::SignedOut { why: Some(_), .. } => Some(false),
                _ => None,
            })
            .await;
        if inside {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the new password does not work");
}
