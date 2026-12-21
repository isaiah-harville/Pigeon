// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! APNs wake-up gateway shared by mailbox and group delivery.
//!
//! Only the holder of an app's APNs `.p8` key can push to that app's bundle id,
//! so only the official relay configures this gateway for Pigeon, and an app
//! that embeds the SDK runs its own relay with its own key and alert text.
//! A relay without a key never pushes.
//!
//! The push is content-free: a fixed visible alert with no sender, content, or
//! count. The gateway still learns that a device token's mailbox received mail at
//! a given time, which is more metadata than the blind relay alone holds.
//! Device tokens live in memory only and are never journaled; clients
//! re-register after each authenticated subscribe.
//!
//! A token is bound to a mailbox or group capability only after the connection
//! has proven it holds that key, so push adds no new trust path.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde::Serialize;

use crate::config::{ApnsAlert, ApnsConfig, ApnsKey};

mod window;

use window::{Due, Windows};

/// APNs tokens are 64 hex chars or somewhat longer. This cap sits well above
/// any real token while bounding memory against junk registrations.
const MAX_TOKEN_LEN: usize = 200;

/// Device tokens kept per mailbox. One user may legitimately run Pigeon on a
/// handful of devices; past that, the oldest registration for that mailbox is
/// dropped. Without a cap, a mailbox's key holder could register unbounded
/// tokens — and since keys are free to generate, so is the abuse.
const MAX_TOKENS_PER_MAILBOX: usize = 8;

/// Mailboxes tracked in the push registry at once. Registration past this is
/// refused rather than evicting someone else's wake-ups; tokens are re-sent by
/// clients after every authenticated subscribe, so a refused registration heals
/// on the next reconnect once there is room.
const MAX_PUSH_MAILBOXES: usize = 50_000;

/// The entire push payload: a fixed, visible alert that carries no sender,
/// content, or count — just a generic prompt to open the app. A *visible* alert
/// (not a silent `content-available` background push) is deliberate — iOS
/// withholds silent pushes after the user force-quits the app, so only a visible
/// alert reliably reaches a terminated app.
///
/// `mutable-content` lets the app's notification service extension run on
/// each push: it drains the still-encrypted mailbox into the device's spool so
/// the relay copy can be released while the phone is locked. The extension
/// never decrypts; if it cannot run, this fixed alert is shown unchanged.
#[derive(Serialize)]
struct Payload<'a> {
    aps: Aps<'a>,
}

#[derive(Serialize)]
struct Aps<'a> {
    alert: &'a ApnsAlert,
    #[serde(rename = "mutable-content")]
    mutable_content: u8,
}

fn payload(alert: &ApnsAlert) -> String {
    serde_json::to_string(&Payload {
        aps: Aps {
            alert,
            mutable_content: 1,
        },
    })
    .expect("the push payload always serializes")
}

/// An APNs provider JWT is valid for up to an hour; refresh comfortably inside
/// that so a cached token never expires mid-flight.
const JWT_TTL: Duration = Duration::from_secs(50 * 60);

pub fn is_valid_token(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= MAX_TOKEN_LEN
        && token.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Debug, PartialEq, Eq)]
pub enum PushOutcome {
    Delivered,
    Unregister,
    Failed,
}

/// Only APNs `410` (token no longer active) drops a token. A `400` can mean a
/// misconfigured topic as easily as a bad token, so it must not mass-evict
/// valid tokens after an operator mistake.
pub fn classify_apns_status(status: u16) -> PushOutcome {
    match status {
        200 => PushOutcome::Delivered,
        410 => PushOutcome::Unregister,
        _ => PushOutcome::Failed,
    }
}

pub struct PushRegistry {
    tokens: Mutex<HashMap<String, Vec<String>>>,
    windows: Windows,
    gateway: Option<Gateway>,
    #[cfg(test)]
    notified: Mutex<Vec<String>>,
}

enum Gateway {
    Apns(Box<ApnsGateway>),
    /// Keeps the token and time of every push instead of sending it.
    #[cfg(test)]
    Recorder(Mutex<Vec<(tokio::time::Instant, String)>>),
}

impl Gateway {
    async fn send(&self, token: &str) -> PushOutcome {
        match self {
            Self::Apns(gateway) => gateway.send(token).await,
            #[cfg(test)]
            Self::Recorder(pushes) => {
                let push = (tokio::time::Instant::now(), token.to_owned());
                pushes.lock().unwrap().push(push);
                PushOutcome::Delivered
            }
        }
    }
}

impl PushRegistry {
    pub fn new(gateway: Option<ApnsGateway>, min_interval: Duration) -> Self {
        let gateway = gateway.map(|gateway| Gateway::Apns(Box::new(gateway)));
        Self::with_gateway(gateway, min_interval)
    }

    fn with_gateway(gateway: Option<Gateway>, min_interval: Duration) -> Self {
        Self {
            tokens: Mutex::new(HashMap::new()),
            windows: Windows::new(min_interval),
            gateway,
            #[cfg(test)]
            notified: Mutex::default(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.gateway.is_some()
    }

    /// Every mailbox or group scope a deposit asked to wake, gateway or not.
    #[cfg(test)]
    pub fn notified(&self) -> Vec<String> {
        self.notified.lock().unwrap().clone()
    }

    /// The caller must already have verified that the connection owns
    /// `mailbox`. Returns false only when the registry is full; a mailbox at its
    /// token cap evicts its oldest token instead.
    pub fn register(&self, mailbox: &str, token: String) -> bool {
        let mut map = self.tokens.lock().unwrap();
        if !map.contains_key(mailbox) && map.len() >= MAX_PUSH_MAILBOXES {
            return false;
        }
        let tokens = map.entry(mailbox.to_string()).or_default();
        if tokens.iter().any(|t| t == &token) {
            return true;
        }
        tokens.push(token);
        while tokens.len() > MAX_TOKENS_PER_MAILBOX {
            tokens.remove(0);
        }
        true
    }

    pub fn unregister(&self, mailbox: &str, token: &str) {
        let mut map = self.tokens.lock().unwrap();
        let Some(tokens) = map.get_mut(mailbox) else {
            return;
        };
        tokens.retain(|t| t != token);
        if tokens.is_empty() {
            map.remove(mailbox);
            // Otherwise windows accumulate for every mailbox that ever
            // registered.
            self.windows.forget(mailbox);
        }
    }

    fn tokens_for(&self, mailbox: &str) -> Vec<String> {
        self.tokens
            .lock()
            .unwrap()
            .get(mailbox)
            .cloned()
            .unwrap_or_default()
    }
}

/// Wakes the devices registered for `mailbox`, now or when its push interval
/// ends. A push that waited is sent only if `has_mail` still says so then.
pub fn notify_deposit(
    registry: Arc<PushRegistry>,
    mailbox: String,
    has_mail: impl FnOnce() -> bool + Send + 'static,
) {
    #[cfg(test)]
    registry.notified.lock().unwrap().push(mailbox.clone());
    if !registry.enabled() || registry.tokens_for(&mailbox).is_empty() {
        return;
    }
    let due = registry
        .windows
        .deposit(&mailbox, tokio::time::Instant::now());
    if due == Due::AlreadyPending {
        return;
    }
    tokio::spawn(async move {
        if let Due::AtEndOf(opened) = due {
            tokio::time::sleep_until(registry.windows.end_of(opened)).await;
            let push = registry.windows.end_pending(&mailbox, opened)
                && has_mail()
                && registry
                    .windows
                    .reopen(&mailbox, tokio::time::Instant::now());
            if !push {
                return;
            }
        }
        push_all(&registry, &mailbox).await;
    });
}

async fn push_all(registry: &PushRegistry, mailbox: &str) {
    let Some(gateway) = &registry.gateway else {
        return;
    };
    let mut dead = Vec::new();
    for token in registry.tokens_for(mailbox) {
        if gateway.send(&token).await == PushOutcome::Unregister {
            dead.push(token);
        }
    }
    for token in dead {
        registry.unregister(mailbox, &token);
    }
}

/// APNs provider-token claims. Apple reads the rest from the JWT header `kid`
/// and the request topic.
#[derive(Serialize)]
struct Claims {
    iss: String,
    iat: u64,
}

struct CachedJwt {
    token: String,
    created: Instant,
}

pub struct ApnsGateway {
    client: reqwest::Client,
    team_id: String,
    key_id: String,
    topic: String,
    host: String,
    encoding_key: EncodingKey,
    payload: String,
    jwt: Mutex<Option<CachedJwt>>,
}

impl ApnsGateway {
    pub fn new(config: ApnsConfig) -> Option<Self> {
        let pem = match config.key {
            ApnsKey::Pem(inline) => inline.into_bytes(),
            ApnsKey::Path(path) => std::fs::read(path)
                .map_err(|_| eprintln!("pigeon-relay: cannot read APNS key"))
                .ok()?,
        };
        let encoding_key = EncodingKey::from_ec_pem(&pem)
            .map_err(|_| eprintln!("pigeon-relay: APNS key is not a valid EC .p8"))
            .ok()?;
        let client = reqwest::Client::builder()
            .build()
            .map_err(|_| eprintln!("pigeon-relay: cannot build HTTP client"))
            .ok()?;

        Some(Self {
            client,
            team_id: config.team_id,
            key_id: config.key_id,
            topic: config.topic,
            host: config.host,
            encoding_key,
            payload: payload(&config.alert),
            jwt: Mutex::new(None),
        })
    }

    fn provider_jwt(&self) -> Result<String, jsonwebtoken::errors::Error> {
        let mut cache = self.jwt.lock().unwrap();
        if let Some(cached) = cache.as_ref() {
            if cached.created.elapsed() < JWT_TTL {
                return Ok(cached.token.clone());
            }
        }
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(self.key_id.clone());
        let claims = Claims {
            iss: self.team_id.clone(),
            iat: crate::clock::now(),
        };
        let token = encode(&header, &claims, &self.encoding_key)?;
        *cache = Some(CachedJwt {
            token: token.clone(),
            created: Instant::now(),
        });
        Ok(token)
    }

    async fn send(&self, token: &str) -> PushOutcome {
        let Ok(jwt) = self.provider_jwt() else {
            return PushOutcome::Failed;
        };
        let url = format!("https://{}/3/device/{}", self.host, token);
        let resp = self
            .client
            .post(&url)
            .header("authorization", format!("bearer {jwt}"))
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header("apns-priority", "10")
            .header("content-type", "application/json")
            .body(self.payload.clone())
            .send()
            .await;
        match resp {
            Ok(r) => classify_apns_status(r.status().as_u16()),
            Err(_) => PushOutcome::Failed,
        }
    }
}

#[cfg(test)]
mod tests;
