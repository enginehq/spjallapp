//! Where my account is signed in, and what needs my password.

use crate::account::House;
use crate::words;
use anyhow::{Context, Result};
use matrix_sdk::encryption::CrossSigningResetAuthType;
use matrix_sdk::ruma::OwnedDeviceId;
use matrix_sdk::ruma::api::client::account::{change_password, deactivate};
use matrix_sdk::ruma::api::client::uiaa::{AuthData, Password, UserIdentifier};
use matrix_sdk::{HttpError, HttpResult};
use spjallapp_model::MyDevice;
use std::sync::Arc;
use std::time::Duration;

impl House {
    pub async fn my_devices(&self) -> Result<()> {
        let turn = self.devices.next();
        let me = self.client.user_id().context("not signed in")?;
        let this = self.client.device_id().context("not signed in")?;
        let keys = self.client.encryption().get_user_devices(me).await?;
        let mut devices: Vec<_> = self
            .client
            .devices()
            .await?
            .devices
            .into_iter()
            .map(|device| MyDevice {
                id: device.device_id.as_str().into(),
                name: device
                    .display_name
                    .filter(|name| !name.trim().is_empty())
                    .map_or_else(|| device.device_id.as_str().into(), Into::into),
                this: device.device_id == this,
                confirmed: keys
                    .get(&device.device_id)
                    .is_some_and(|keys| keys.is_cross_signed_by_owner()),
                seen: device.last_seen_ts.map(|at| at.get().into()),
            })
            .collect();
        devices.sort_by_key(|device| (!device.this, std::cmp::Reverse(device.seen)));
        self.desk.change(|view| {
            // An older answer may still have a device that was removed since.
            if self.devices.is(turn) {
                view.safety.devices = Arc::new(devices);
            }
        });
        Ok(())
    }

    pub async fn remove_device(&self, device: &str, password: &str) -> Result<()> {
        let device = [OwnedDeviceId::from(device)];
        self.prove(password, |proof| self.client.delete_devices(&device, proof)).await?;
        self.my_devices().await
    }

    pub async fn start_over(&self, password: &str) -> Result<()> {
        // Starting over begins by deleting the backup, before anybody asks for
        // the password: with a wrong one that would be all it does. Removing
        // no device at all is a way to ask first. A server that does not mind that has not looked at
        // the password, and then nothing may be deleted.
        let ask = |proof| self.client.delete_devices(&[], proof);
        let Err(asks) = ask(None).await else {
            anyhow::bail!("{}", words::password_not_asked());
        };
        self.answer(asks, password, ask).await?;
        // What the server says of our old identity may still be on its way. The
        // SDK would take that for news, and throw the new keys away.
        let _alone = self.making_key.lock().await;
        let connecting = self.connecting.lock().await;
        self.sync.stop().await;
        let new = self.new_identity(password).await;
        self.sync.start().await;
        drop(connecting);
        new?;
        // It opens nothing any more.
        self.key_seen().await;
        self.desk.change(|view| view.safety.new_key = None);
        self.my_devices().await
    }

    async fn new_identity(&self, password: &str) -> Result<()> {
        let recovery = self.client.encryption().recovery();
        if let Some(handle) = recovery.reset_identity().await? {
            let CrossSigningResetAuthType::Uiaa(wants) = handle.auth_type() else {
                anyhow::bail!("this server signs people in by another way");
            };
            let session = Some(wants.session().to_owned());
            handle.reset(self.password(password, session)?).await?;
        }
        Ok(())
    }

    pub async fn change_password(&self, old: &str, new: &str) -> Result<()> {
        self.prove(old, |proof| {
            let mut request = change_password::v3::Request::new(new.to_owned());
            // They would lose what they have not backed up. Those that should
            // go can be removed one by one.
            request.logout_devices = false;
            request.auth = proof;
            self.client.send(request)
        })
        .await?;
        Ok(())
    }

    /// Closes the account for good. The server takes me out of every chat. What I wrote stays with
    /// whoever got it.
    pub async fn delete_account(&self, password: &str) -> Result<()> {
        let ask = |proof| {
            let mut request = deactivate::v3::Request::new();
            request.auth = proof;
            request.erase = true;
            self.client.send(request)
        };
        let Err(asks) = ask(None).await else { return Ok(()) };
        // The others would see me in a call until they are told otherwise, and nobody could any more.
        // Only with the right password: removing no device at all is a way to ask.
        let nothing = |proof| self.client.delete_devices(&[], proof);
        if let Err(asks) = nothing(None).await {
            self.answer(asks, password, nothing).await?;
        }
        if let Some(work) = self.desk.before_sign_out.get()
            && tokio::time::timeout(Duration::from_secs(10), work()).await.is_err()
        {
            log::warn!("closing the account does not wait any longer");
        }
        self.answer(asks, password, ask).await?;
        Ok(())
    }

    /// Asks once without the password, so that the server says how it wants
    /// it, and then with it.
    async fn prove<T, Answer>(
        &self,
        password: &str,
        ask: impl Fn(Option<AuthData>) -> Answer,
    ) -> Result<T>
    where
        Answer: IntoFuture<Output = HttpResult<T>>,
    {
        match ask(None).await {
            Ok(done) => Ok(done),
            Err(asks) => self.answer(asks, password, ask).await,
        }
    }

    /// Asks again with the password, if that is what the server said it wants.
    async fn answer<T, Answer>(
        &self,
        asks: HttpError,
        password: &str,
        ask: impl Fn(Option<AuthData>) -> Answer,
    ) -> Result<T>
    where
        Answer: IntoFuture<Output = HttpResult<T>>,
    {
        let Some(wants) = asks.as_uiaa_response() else {
            return Err(asks.into());
        };
        let session = wants.session.clone();
        Ok(ask(Some(self.password(password, session)?)).await?)
    }

    fn password(&self, password: &str, session: Option<String>) -> Result<AuthData> {
        let me = self.client.user_id().context("not signed in")?;
        let mut proof =
            Password::new(UserIdentifier::Matrix(me.to_owned().into()), password.to_owned());
        proof.session = session;
        Ok(AuthData::Password(proof))
    }
}
