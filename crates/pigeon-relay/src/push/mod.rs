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
//! Device tokens are kept in memory and in one owner-only database, so alerts
//! keep working after a restart, and only while the relay has a gateway (see
//! `registrations`). They are never logged. Clients re-register after each
//! authenticated subscribe, which renews them.
//!
//! A token is bound to a mailbox or group capability only after the connection
//! has proven it holds that key, so push adds no new trust path.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde::Serialize;

use crate::config::{ApnsAlert, ApnsConfig, ApnsKey, PushConfig};
use crate::durable::{DurableError, PushJournal};
use crate::source::Source;

mod registrations;
mod window;

use registrations::Registrations;
use window::{Due, Windows};

/// APNs tokens are 64 hex chars or somewhat longer. This cap sits well above
/// any real token while bounding memory against junk registrations.
const MAX_TOKEN_LEN: usize = 200;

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

/// A relay without a gateway has neither registrations nor windows.
pub struct PushRegistry {
    active: Option<Active>,
    #[cfg(test)]
    notified: Mutex<Vec<String>>,
}

struct Active {
    gateway: Gateway,
    registrations: Mutex<Registrations>,
    windows: Windows,
}

enum Gateway {
    Apns(Box<ApnsGateway>),
    /// Keeps the token and time of every push instead of sending it, and
    /// reports `tests::DEAD_TOKEN` as no longer active.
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
                if token == tests::DEAD_TOKEN {
                    PushOutcome::Unregister
                } else {
                    PushOutcome::Delivered
                }
            }
        }
    }
}

impl PushRegistry {
    pub fn disabled() -> Self {
        Self {
            active: None,
            #[cfg(test)]
            notified: Mutex::default(),
        }
    }

    pub fn open(
        gateway: ApnsGateway,
        config: &PushConfig,
        dir: &Path,
        now: u64,
    ) -> Result<Self, DurableError> {
        Self::with_gateway(Gateway::Apns(Box::new(gateway)), config, dir, now)
    }

    fn with_gateway(
        gateway: Gateway,
        config: &PushConfig,
        dir: &Path,
        now: u64,
    ) -> Result<Self, DurableError> {
        let journal = PushJournal::open(dir)?;
        let registrations = Registrations::open(journal, config.token_ttl_days, now)?;
        Ok(Self {
            active: Some(Active {
                gateway,
                registrations: Mutex::new(registrations),
                windows: Windows::new(config.min_interval),
            }),
            #[cfg(test)]
            notified: Mutex::default(),
        })
    }

    pub fn enabled(&self) -> bool {
        self.active.is_some()
    }

    /// Every mailbox or group scope a deposit asked to wake, gateway or not.
    #[cfg(test)]
    pub fn notified(&self) -> Vec<String> {
        self.notified.lock().unwrap().clone()
    }

    /// The caller must already have verified that the connection owns
    /// `mailbox`. Returns false only when there is no room for another
    /// mailbox; one at its token cap drops the token renewed longest ago.
    pub fn register(&self, source: &Source, mailbox: &str, token: String, now: u64) -> bool {
        self.active.as_ref().is_some_and(|active| {
            let mut registrations = active.registrations.lock().unwrap();
            registrations.register(source, mailbox, token, now)
        })
    }

    pub fn unregister(&self, mailbox: &str, token: &str) {
        if let Some(active) = &self.active {
            active.unregister(mailbox, token);
        }
    }

    pub fn expire(&self, now: u64) {
        if let Some(active) = &self.active {
            for mailbox in active.registrations.lock().unwrap().expire(now) {
                active.windows.forget(&mailbox);
            }
        }
    }
}

impl Active {
    fn unregister(&self, mailbox: &str, token: &str) {
        if self
            .registrations
            .lock()
            .unwrap()
            .unregister(mailbox, token)
        {
            self.windows.forget(mailbox);
        }
    }

    fn tokens_for(&self, mailbox: &str) -> Vec<String> {
        self.registrations.lock().unwrap().tokens(mailbox)
    }

    async fn push_all(&self, mailbox: &str) {
        for token in self.tokens_for(mailbox) {
            if self.gateway.send(&token).await == PushOutcome::Unregister {
                self.unregister(mailbox, &token);
            }
        }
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
    let Some(active) = &registry.active else {
        return;
    };
    if active.tokens_for(&mailbox).is_empty() {
        return;
    }
    let due = active
        .windows
        .deposit(&mailbox, tokio::time::Instant::now());
    if due == Due::AlreadyPending {
        return;
    }
    let registry = registry.clone();
    tokio::spawn(async move {
        let Some(active) = &registry.active else {
            return;
        };
        if let Due::AtEndOf(opened) = due {
            tokio::time::sleep_until(active.windows.end_of(opened)).await;
            let push = active.windows.end_pending(&mailbox, opened)
                && has_mail()
                && active.windows.reopen(&mailbox, tokio::time::Instant::now());
            if !push {
                return;
            }
        }
        active.push_all(&mailbox).await;
    });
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

/// Why the relay runs without push. The message leaves out the cause, which
/// [`source`](std::error::Error::source) has.
#[derive(Debug)]
pub enum GatewayError {
    KeyUnreadable(std::io::Error),
    KeyInvalid(jsonwebtoken::errors::Error),
    HttpClient(reqwest::Error),
}

impl std::fmt::Display for GatewayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::KeyUnreadable(_) => "cannot read APNS key",
            Self::KeyInvalid(_) => "APNS key is not a valid EC .p8",
            Self::HttpClient(_) => "cannot build HTTP client",
        })
    }
}

impl std::error::Error for GatewayError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::KeyUnreadable(error) => Some(error),
            Self::KeyInvalid(error) => Some(error),
            Self::HttpClient(error) => Some(error),
        }
    }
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
    pub fn new(config: ApnsConfig) -> Result<Self, GatewayError> {
        let pem = match config.key {
            ApnsKey::Pem(inline) => inline.into_bytes(),
            ApnsKey::Path(path) => std::fs::read(path).map_err(GatewayError::KeyUnreadable)?,
        };
        let encoding_key = EncodingKey::from_ec_pem(&pem).map_err(GatewayError::KeyInvalid)?;
        let client = reqwest::Client::builder()
            .build()
            .map_err(GatewayError::HttpClient)?;

        Ok(Self {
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
