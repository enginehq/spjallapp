//! Which devices may be in a call.

use futures_util::StreamExt;
use matrix_rtc_core::{EventOrigin, JoinedMembership};
use matrix_sdk::Client;
use matrix_sdk::ruma::{DeviceId, UserId};

/// Whether `device` belongs to `person` for certain: they have signed it. A server can add a
/// device to anybody's account, but it cannot sign it.
///
/// The library sends keys only to such devices, and the SDK does not decrypt what others say. This
/// asks once more, because it decides who is heard.
pub async fn signed(client: &Client, person: &str, device: &str) -> bool {
    let Ok(person) = UserId::parse(person) else { return false };
    let encryption = client.encryption();
    // Somebody whose identity was checked and is another one now: perhaps not the same person.
    match encryption.get_user_identity(&person).await {
        Ok(Some(identity)) if !identity.has_verification_violation() => {}
        _ => return false,
    }
    match encryption.get_device(&person, <&DeviceId>::from(device)).await {
        Ok(Some(device)) => device.is_cross_signed_by_owner(),
        _ => false,
    }
}

/// The same for somebody in a call. That they are there must have been said encrypted, or it was
/// not they who said it.
pub async fn trusted(client: &Client, member: &JoinedMembership) -> bool {
    match &member.origin {
        EventOrigin::Encrypted { sender_device_id: Some(device) } => {
            signed(client, &member.sender, device).await
        }
        _ => false,
    }
}

/// Calls `news` when something about somebody's devices has changed.
pub async fn watch(client: Client, news: impl Fn()) {
    let encryption = client.encryption();
    let (Ok(devices), Ok(people)) =
        (encryption.devices_stream().await, encryption.user_identities_stream().await)
    else {
        return;
    };
    let mut changes =
        futures_util::stream::select(devices.map(|_| ()).boxed(), people.map(|_| ()).boxed());
    while changes.next().await.is_some() {
        news();
    }
}
