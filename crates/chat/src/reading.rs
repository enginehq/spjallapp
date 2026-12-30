//! Whether others are told what I have read. It is kept with the account, so that a message read on
//! the phone is not told of when the computer was asked to be quiet.

use crate::account::House;
use anyhow::Result;
use matrix_sdk::ruma::events::{AnyGlobalAccountDataEvent, GlobalAccountDataEventType};
use matrix_sdk::ruma::serde::Raw;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const KIND: &str = "app.spjall.reading";

#[derive(Default, Serialize, Deserialize)]
struct Reading {
    #[serde(default)]
    quiet: bool,
}

/// Before anything is said to be read.
pub async fn watch(house: &Arc<House>) {
    house.find_quiet().await;
    let weak = Arc::downgrade(house);
    house.client.add_event_handler(async move |event: AnyGlobalAccountDataEvent| {
        if let Some(house) = weak.upgrade()
            && event.event_type() == GlobalAccountDataEventType::from(KIND)
        {
            house.find_quiet().await;
        }
    });
}

impl House {
    async fn find_quiet(&self) {
        let kept = self.client.account().account_data_raw(KIND.into()).await;
        let quiet = match kept {
            Ok(Some(kept)) => serde_json::from_str::<Reading>(kept.json().get()),
            Ok(None) => return,
            Err(error) => return log::warn!("whether to say what is read: {error}"),
        };
        self.now_quiet(quiet.unwrap_or_default().quiet).await;
    }

    async fn now_quiet(&self, quiet: bool) {
        if self.quiet.swap(quiet, Ordering::Relaxed) != quiet {
            self.desk.change(|view| view.reads_quietly = quiet);
            if let Ok(here) = self.here().await {
                here.look_again();
            }
        }
    }

    /// Whether to say what is read, also on my other devices.
    pub async fn read_quietly(&self, quiet: bool) -> Result<()> {
        let before = self.quiet.load(Ordering::Relaxed);
        self.now_quiet(quiet).await;
        let content = Raw::new(&Reading { quiet })?.cast_unchecked();
        let kept = self.client.account().set_account_data_raw(KIND.into(), content).await;
        if let Err(error) = kept {
            self.now_quiet(before).await;
            return Err(error.into());
        }
        Ok(())
    }
}
