//! What the other two servers are asked: the chat server who somebody is, and the call server to
//! make a room, to say who is in it, and to put everybody out.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::Settings;
use crate::book::now;

/// How long somebody has to join with the permission they got. Once they are in, the call server
/// gives them new ones for when the connection is lost.
const TO_JOIN: Duration = Duration::from_secs(120);
const ANSWER: usize = 256 * 1024;

/// The call server's name for the call of a link. It gets no id to write into its log, or to send
/// to the chat server: whoever reads those cannot join.
pub fn room_of(id: &str) -> String {
    let hash = Sha256::new().chain_update("spjallapp call link\0").chain_update(id).finalize();
    format!("link-{}", BASE64_URL_SAFE_NO_PAD.encode(hash))
}

pub fn random<const N: usize>() -> Result<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

pub struct Calls {
    client: Client,
    calls: String,
    chat: String,
    server_name: String,
    api_key: String,
    api_secret: String,
    people: u32,
}

impl Calls {
    pub fn new(settings: &Settings) -> Result<Self> {
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()?;
        Ok(Self {
            client,
            calls: settings.calls_inside.trim_end_matches('/').to_owned(),
            chat: settings.chat_inside.trim_end_matches('/').to_owned(),
            server_name: settings.server_name.clone(),
            api_key: settings.api_key.clone(),
            api_secret: settings.api_secret.clone(),
            people: settings.limits.people,
        })
    }

    /// Whose OpenID token this is; nothing when the chat server does not know it. Only our own
    /// chat server is asked, whatever the token says of where it is from.
    pub async fn who(&self, token: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct Somebody {
            sub: String,
        }
        let url = format!("{}/_matrix/federation/v1/openid/userinfo", self.chat);
        let answer = self
            .client
            .get(url)
            .query(&[("access_token", token)])
            .send()
            .await
            // The address has the token in it.
            .map_err(reqwest::Error::without_url)
            .context("the chat server")?;
        match answer.status() {
            StatusCode::OK => {}
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
                return Ok(None);
            }
            status => bail!("the chat server answered {status}"),
        }
        let somebody: Somebody = serde_json::from_slice(&whole(answer).await?)?;
        let name = somebody.sub.strip_prefix('@').and_then(|name| name.split_once(':'));
        Ok(name.is_some_and(|(_, server)| server == self.server_name).then_some(somebody.sub))
    }

    /// Makes the room of a link, or finds the one that is there.
    pub async fn open(&self, room: &str) -> Result<()> {
        let ask = json!({ "name": room, "max_participants": self.people });
        match self.ask("CreateRoom", json!({ "roomCreate": true }), ask).await? {
            Some(_) => Ok(()),
            None => bail!("the call server cannot make rooms"),
        }
    }

    /// Whether nobody else fits in. The room has to be there: without one nobody can join.
    pub async fn is_full(&self, room: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct There {
            #[serde(default)]
            participants: Vec<Participant>,
        }
        #[derive(Deserialize)]
        struct Participant {
            identity: String,
        }
        let grant = json!({ "roomAdmin": true, "room": room });
        let answer = self.ask("ListParticipants", grant, json!({ "room": room })).await?;
        let there = answer.context("the room of a call is gone")?;
        let there: There = serde_json::from_value(there)?;
        let there: BTreeSet<_> = there.participants.into_iter().map(|one| one.identity).collect();
        Ok(there.len() >= self.people as usize)
    }

    /// Puts everybody out and closes the room.
    pub async fn close(&self, room: &str) -> Result<()> {
        // Nothing means that there is no such room, which is just as well.
        self.ask("DeleteRoom", json!({ "roomCreate": true }), json!({ "room": room })).await?;
        Ok(())
    }

    /// The permission to join: this room only, to listen and look, and to send a microphone, a
    /// camera and a screen.
    pub fn permission(&self, room: &str, who: &str, name: &str) -> Result<String> {
        let sources = ["camera", "microphone", "screen_share"];
        self.sign(
            TO_JOIN,
            json!({
                "sub": who,
                "name": name,
                "video": {
                    "room": room,
                    "roomJoin": true,
                    "canSubscribe": true,
                    "canPublish": true,
                    "canPublishSources": sources,
                    // Left out, this one would be allowed.
                    "canPublishData": false,
                    "canUpdateOwnMetadata": false,
                },
            }),
        )
    }

    /// Asks the call server; nothing when it says that there is no such thing.
    async fn ask(&self, what: &str, grant: Value, ask: Value) -> Result<Option<Value>> {
        let token = self.sign(Duration::from_secs(30), json!({ "video": grant }))?;
        let answer = self
            .client
            .post(format!("{}/twirp/livekit.RoomService/{what}", self.calls))
            .bearer_auth(token)
            .json(&ask)
            .send()
            .await
            .context("the call server")?;
        match answer.status() {
            StatusCode::OK => Ok(Some(serde_json::from_slice(&whole(answer).await?)?)),
            StatusCode::NOT_FOUND => {
                // The same number when the address is wrong and there is no call server there.
                let answer: Value = serde_json::from_slice(&whole(answer).await?)
                    .context("there is no call server where it should be")?;
                if answer["code"] != "not_found" {
                    bail!("the call server does not know {what}");
                }
                Ok(None)
            }
            status => bail!("the call server answered {status} to {what}"),
        }
    }

    /// A JWT with HMAC-SHA256, which is what LiveKit reads.
    fn sign(&self, lasts: Duration, mut claims: Value) -> Result<String> {
        claims["iss"] = self.api_key.as_str().into();
        claims["exp"] = (now() / 1000 + lasts.as_secs()).into();
        let part = |value: &Value| BASE64_URL_SAFE_NO_PAD.encode(value.to_string());
        let text = format!("{}.{}", part(&json!({ "alg": "HS256", "typ": "JWT" })), part(&claims));
        let mut mac = Hmac::<Sha256>::new_from_slice(self.api_secret.as_bytes())?;
        mac.update(text.as_bytes());
        let signature = BASE64_URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        Ok(format!("{text}.{signature}"))
    }
}

async fn whole(mut answer: reqwest::Response) -> Result<Vec<u8>> {
    let mut all = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(reqwest::Error::without_url)? {
        all.extend_from_slice(&part);
        if all.len() > ANSWER {
            bail!("an answer is far too long");
        }
    }
    Ok(all)
}
