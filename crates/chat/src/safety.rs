//! Making sure that people are who they say, and that messages are not lost
//! with the device.

use crate::account::House;
use anyhow::{Context, Result, ensure};
use futures_util::{StreamExt, pin_mut};
use matrix_sdk::encryption::VerificationState;
use matrix_sdk::encryption::identities::UserIdentity;
use matrix_sdk::encryption::recovery::{RecoveryError, RecoveryState};
use matrix_sdk::encryption::verification::{
    CancelInfo, SasState, SasVerification, Verification, VerificationRequest,
    VerificationRequestState,
};
use matrix_sdk::ruma::events::key::verification::VerificationMethod;
use matrix_sdk::ruma::events::key::verification::cancel::CancelCode;
use matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent;
use matrix_sdk::ruma::events::room::message::OriginalSyncRoomMessageEvent;
use matrix_sdk::ruma::{OwnedUserId, UserId};
use spjalla_model::{Backup, CheckStep, Checking, Device, Person, PersonId};
use std::sync::{Arc, Mutex};

/// The comparing of pictures that is going on.
#[derive(Default)]
pub struct Safe(Mutex<Option<Check>>);

struct Check {
    request: VerificationRequest,
    pictures: Option<SasVerification>,
    /// Said "they differ" ourselves, so the end needs no other reason.
    differ: bool,
}

/// Only pictures: there is no camera in the chat to scan a code with.
const HOW: [VerificationMethod; 1] = [VerificationMethod::SasV1];

pub fn watch(house: &Arc<House>) {
    house.run(watch_device(house.clone()));
    house.run(watch_backup(house.clone()));

    // Somebody asks to compare: from another device of mine it comes to the
    // device, from another person into the private chat.
    let weak = Arc::downgrade(house);
    house.client.add_event_handler({
        let weak = weak.clone();
        async move |event: ToDeviceKeyVerificationRequestEvent| {
            if let Some(house) = weak.upgrade() {
                let flow = event.content.transaction_id.to_string();
                house.asked(&event.sender, &flow).await;
            }
        }
    });
    house
        .client
        .add_event_handler(async move |event: OriginalSyncRoomMessageEvent| {
            if let Some(house) = weak.upgrade()
                && crate::account::is_checking(&event.content.msgtype)
                && Some(&*event.sender) != house.client.user_id()
            {
                house.asked(&event.sender, event.event_id.as_str()).await;
            }
        });
}

async fn watch_device(house: Arc<House>) {
    let mut state = house.client.encryption().verification_state();
    let mut now = state.get();
    loop {
        let device = match now {
            VerificationState::Unknown => Device::Unknown,
            VerificationState::Verified => Device::Trusted,
            VerificationState::Unverified => Device::Unconfirmed,
        };
        house.desk.change(|view| view.safety.device = device);
        match state.next().await {
            Some(next) => now = next,
            None => return,
        }
    }
}

async fn watch_backup(house: Arc<House>) {
    let states = house.client.encryption().recovery().state_stream();
    pin_mut!(states);
    while let Some(state) = states.next().await {
        let backup = match state {
            RecoveryState::Unknown => Backup::Unknown,
            RecoveryState::Enabled => Backup::On,
            RecoveryState::Disabled => Backup::Off,
            RecoveryState::Incomplete => Backup::Locked,
        };
        house.desk.change(|view| view.safety.backup = backup);
    }
}

impl House {
    pub async fn make_recovery_key(&self) -> Result<()> {
        let recovery = self.client.encryption().recovery();
        let key = match recovery.state() {
            // A new key takes the place of the old one.
            RecoveryState::Enabled => recovery.reset_key().await?,
            _ => match recovery.enable().await {
                Ok(key) => key,
                // Made here or by another device, but without a key to write
                // down: nobody could ever open it, so start over.
                Err(RecoveryError::BackupExistsOnServer) => {
                    ensure!(
                        self.desk.view.lock().unwrap().safety.backup == Backup::Off,
                        "{}",
                        self.desk.words.needs_confirming()
                    );
                    recovery.disable().await?;
                    recovery.enable().await?
                }
                Err(error) => return Err(error.into()),
            },
        };
        self.desk
            .change(|view| view.safety.new_key = Some(key.into()));
        Ok(())
    }

    pub async fn use_recovery_key(&self, key: &str) -> Result<()> {
        let recovery = self.client.encryption().recovery();
        if let Err(error) = recovery.recover(key.trim()).await {
            if let RecoveryError::SecretStorage(error) = &error {
                log::warn!("recovery key: {error}");
                self.desk.trouble(self.desk.words.wrong_recovery_key());
                return Ok(());
            }
            return Err(error.into());
        }
        Ok(())
    }

    async fn identity(&self, who: &UserId) -> Result<UserIdentity> {
        let encryption = self.client.encryption();
        match encryption.get_user_identity(who).await? {
            Some(identity) => Ok(identity),
            None => encryption
                .request_user_identity(who)
                .await?
                .with_context(|| self.desk.words.no_identity().to_string()),
        }
    }

    pub async fn check_my_device(self: &Arc<Self>) -> Result<()> {
        let encryption = self.client.encryption();
        ensure!(
            encryption.has_devices_to_verify_against().await?,
            "{}",
            self.desk.words.no_other_device()
        );
        let me = self.client.user_id().context("not signed in")?;
        let request = self
            .identity(me)
            .await?
            .request_verification_with_methods(HOW.to_vec())
            .await?;
        self.follow(request, CheckStep::Waiting);
        Ok(())
    }

    pub async fn check_person(self: &Arc<Self>, who: &PersonId) -> Result<()> {
        let who = UserId::parse(&*who.0)?;
        let identity = self.identity(&who).await?;
        // The request is a message in the private chat with them.
        if self.client.get_dm_room(&who).is_none() {
            self.client.create_dm(&who).await?;
        }
        let request = identity
            .request_verification_with_methods(HOW.to_vec())
            .await?;
        self.follow(request, CheckStep::Waiting);
        Ok(())
    }

    pub async fn accept_change(&self, who: &PersonId) -> Result<()> {
        let identity = self.identity(&UserId::parse(&*who.0)?).await?;
        if identity.was_previously_verified() && !identity.is_verified() {
            identity.withdraw_verification().await?;
        }
        identity.pin().await?;
        // What was held back because of it can go now.
        self.client.send_queue().set_enabled(true).await;
        Ok(())
    }

    /// Somebody asks to compare pictures.
    async fn asked(self: &Arc<Self>, who: &OwnedUserId, flow: &str) {
        let request = self
            .client
            .encryption()
            .get_verification_request(who, flow)
            .await;
        // Too old, or already answered on another device.
        if let Some(request) = request
            && matches!(request.state(), VerificationRequestState::Requested { .. })
        {
            self.follow(request, CheckStep::Asked);
        }
    }

    /// Shows how far the comparing has come until it is over.
    fn follow(self: &Arc<Self>, request: VerificationRequest, step: CheckStep) {
        let who = request.other_user_id();
        let with = match self.me() {
            Some(me) if *me.id.0 == *who.as_str() => me,
            _ => self.person(who),
        };
        self.desk.change(|view| {
            view.safety.checking = Some(Checking {
                own: request.is_self_verification(),
                with,
                step,
            });
        });
        let before = self.safe.0.lock().unwrap().replace(Check {
            request: request.clone(),
            pictures: None,
            differ: false,
        });
        let house = self.clone();
        self.run(async move {
            // Two at a time would only confuse.
            if let Some(before) = before
                && !before.request.is_done()
                && !before.request.is_cancelled()
            {
                let _ = before.request.cancel().await;
            }
            if let Err(error) = house.compare(&request).await {
                log::warn!("comparing pictures: {error:#}");
                house.step(&request, CheckStep::Stopped(house.desk.words.error(&error)));
            }
        });
    }

    /// Who this is, from the chats that are known.
    fn person(&self, id: &UserId) -> Person {
        let view = self.desk.view.lock().unwrap();
        let known = view.open.as_ref().and_then(|open| {
            let member = open
                .members
                .iter()
                .find(|member| *member.person.id.0 == *id.as_str())?;
            Some(member.person.clone())
        });
        known.unwrap_or_else(|| Person {
            id: id.as_str().into(),
            name: id.localpart().into(),
            picture: None,
        })
    }

    /// Shows `step`, unless another comparing has taken over.
    fn step(&self, request: &VerificationRequest, step: CheckStep) {
        if !self.is_current(request) {
            return;
        }
        self.desk.change(|view| {
            if let Some(checking) = &mut view.safety.checking {
                checking.step = step;
            }
        });
    }

    fn is_current(&self, request: &VerificationRequest) -> bool {
        self.safe
            .0
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|check| check.request.flow_id() == request.flow_id())
    }

    async fn compare(&self, request: &VerificationRequest) -> Result<()> {
        let changes = request.changes();
        pin_mut!(changes);
        let mut now = request.state();
        let pictures = loop {
            match now {
                VerificationRequestState::Transitioned {
                    verification: Verification::SasV1(pictures),
                    ..
                } => break pictures,
                VerificationRequestState::Ready { .. } if request.we_started() => {
                    if let Some(pictures) = request.start_sas().await? {
                        break pictures;
                    }
                }
                VerificationRequestState::Cancelled(why) => {
                    self.stopped(request, &why);
                    return Ok(());
                }
                VerificationRequestState::Done => return Ok(()),
                _ => {}
            }
            now = changes.next().await.context("the comparing ended")?;
        };
        if let Some(check) = &mut *self.safe.0.lock().unwrap()
            && check.request.flow_id() == request.flow_id()
        {
            check.pictures = Some(pictures.clone());
        }
        let changes = pictures.changes();
        pin_mut!(changes);
        let mut now = pictures.state();
        loop {
            match now {
                SasState::Started { .. } if !pictures.we_started() => pictures.accept().await?,
                SasState::KeysExchanged { .. } => {
                    let shown = pictures.emoji().context("no pictures to compare")?;
                    let shown = shown
                        .iter()
                        .map(|it| {
                            let name = self.desk.words.emoji(it.description);
                            (it.symbol.into(), name)
                        })
                        .collect();
                    self.step(request, CheckStep::Compare(shown));
                }
                SasState::Confirmed => self.step(request, CheckStep::Waiting),
                SasState::Done { .. } => {
                    self.step(request, CheckStep::Done);
                    return Ok(());
                }
                SasState::Cancelled(why) => {
                    self.stopped(request, &why);
                    return Ok(());
                }
                _ => {}
            }
            now = changes.next().await.context("the comparing ended")?;
        }
    }

    fn stopped(&self, request: &VerificationRequest, why: &CancelInfo) {
        let differ = self
            .safe
            .0
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|check| check.differ);
        let words = self.desk.words;
        let step = match why.cancel_code() {
            // Another device of mine took it.
            CancelCode::Accepted => {
                if self.is_current(request) {
                    self.desk.change(|view| view.safety.checking = None);
                }
                return;
            }
            CancelCode::MismatchedSas | CancelCode::KeyMismatch => {
                CheckStep::Stopped(words.check_differs())
            }
            _ if differ => CheckStep::Stopped(words.check_differs()),
            CancelCode::Timeout => CheckStep::Stopped(words.check_too_late()),
            _ => CheckStep::Stopped(words.check_stopped()),
        };
        self.step(request, step);
    }

    fn check(&self) -> Option<(VerificationRequest, Option<SasVerification>)> {
        let check = self.safe.0.lock().unwrap();
        let check = check.as_ref()?;
        Some((check.request.clone(), check.pictures.clone()))
    }

    pub async fn check_accept(&self) -> Result<()> {
        if let Some((request, _)) = self.check() {
            self.step(&request, CheckStep::Waiting);
            request.accept_with_methods(HOW.to_vec()).await?;
        }
        Ok(())
    }

    pub async fn check_same(&self) -> Result<()> {
        if let Some((_, Some(pictures))) = self.check() {
            pictures.confirm().await?;
        }
        Ok(())
    }

    /// Stops, or puts away one that is over. When the pictures are on the
    /// screen, stopping means that they are not the same.
    pub async fn check_cancel(&self) -> Result<()> {
        let step = self
            .desk
            .view
            .lock()
            .unwrap()
            .safety
            .checking
            .as_ref()
            .map(|checking| checking.step.clone());
        let Some((request, pictures)) = self.check() else {
            return Ok(());
        };
        match step {
            Some(CheckStep::Compare(_)) => {
                if let Some(check) = &mut *self.safe.0.lock().unwrap() {
                    check.differ = true;
                }
                if let Some(pictures) = pictures {
                    pictures.mismatch().await?;
                }
            }
            Some(CheckStep::Asked | CheckStep::Waiting) => {
                self.put_away();
                request.cancel().await?;
            }
            _ => self.put_away(),
        }
        Ok(())
    }

    fn put_away(&self) {
        *self.safe.0.lock().unwrap() = None;
        self.desk.change(|view| view.safety.checking = None);
    }
}
