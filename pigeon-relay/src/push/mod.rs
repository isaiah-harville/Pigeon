// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! APNs wake-up gateway shared by mailbox and group delivery.
//!
//! Only the holder of the app's APNs `.p8` key can push to the Pigeon bundle id,
//! so only the official relay configures this gateway. Other relays never push.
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
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde::Serialize;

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
const PUSH_PAYLOAD: &str = r#"{"aps":{"alert":{"title":"New message","body":"Open Pigeon to read your message."},"mutable-content":1}}"#;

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

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub struct PushRegistry {
    tokens: Mutex<HashMap<String, Vec<String>>>,
    last_push: Mutex<HashMap<String, Instant>>,
    min_interval: Duration,
    gateway: Option<ApnsGateway>,
}

impl PushRegistry {
    pub fn new(gateway: Option<ApnsGateway>, min_interval: Duration) -> Self {
        Self {
            tokens: Mutex::new(HashMap::new()),
            last_push: Mutex::new(HashMap::new()),
            min_interval,
            gateway,
        }
    }

    pub fn enabled(&self) -> bool {
        self.gateway.is_some()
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
            // Otherwise the clock accumulates for every mailbox that ever
            // registered.
            self.last_push.lock().unwrap().remove(mailbox);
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

    fn should_push_at(&self, mailbox: &str, now: Instant) -> bool {
        let mut last = self.last_push.lock().unwrap();
        match last.get(mailbox) {
            Some(t) if now.duration_since(*t) < self.min_interval => false,
            _ => {
                last.insert(mailbox.to_string(), now);
                true
            }
        }
    }
}

pub fn notify_deposit(registry: Arc<PushRegistry>, mailbox: String) {
    if !registry.enabled() {
        return;
    }
    let tokens = registry.tokens_for(&mailbox);
    if tokens.is_empty() {
        return;
    }
    if !registry.should_push_at(&mailbox, Instant::now()) {
        return;
    }
    tokio::spawn(async move {
        push_all(&registry, &mailbox, tokens).await;
    });
}

async fn push_all(registry: &PushRegistry, mailbox: &str, tokens: Vec<String>) {
    let Some(gateway) = &registry.gateway else {
        return;
    };
    let mut dead = Vec::new();
    for token in tokens {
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
    jwt: Mutex<Option<CachedJwt>>,
}

impl ApnsGateway {
    /// A partial configuration logs the names of the missing variables. Key
    /// material and other values are never logged.
    pub fn from_env() -> Option<Self> {
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let team_id = var("PIGEON_APNS_TEAM_ID");
        let key_id = var("PIGEON_APNS_KEY_ID");
        let topic = var("PIGEON_APNS_TOPIC");
        let key_pem = var("PIGEON_APNS_KEY_PEM");
        let key_path = var("PIGEON_APNS_KEY_PATH");
        let missing = missing_apns_settings(
            team_id.is_some(),
            key_id.is_some(),
            topic.is_some(),
            key_pem.is_some() || key_path.is_some(),
        );
        if !missing.is_empty() {
            if missing.len() < 4 {
                eprintln!(
                    "pigeon-relay: push gateway incomplete; missing {}",
                    missing.join(", ")
                );
            }
            return None;
        }
        let (team_id, key_id, topic) = (team_id?, key_id?, topic?);
        let host = var("PIGEON_APNS_HOST").unwrap_or_else(|| "api.push.apple.com".into());

        let pem = match (key_pem, key_path) {
            (Some(inline), _) => inline.into_bytes(),
            (None, Some(path)) => std::fs::read(path)
                .map_err(|_| eprintln!("pigeon-relay: cannot read APNS key"))
                .ok()?,
            (None, None) => return None,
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
            team_id,
            key_id,
            topic,
            host,
            encoding_key,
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
            iat: now_secs(),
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
            .body(PUSH_PAYLOAD)
            .send()
            .await;
        match resp {
            Ok(r) => classify_apns_status(r.status().as_u16()),
            Err(_) => PushOutcome::Failed,
        }
    }
}

fn missing_apns_settings(team_id: bool, key_id: bool, topic: bool, key: bool) -> Vec<&'static str> {
    [
        (team_id, "PIGEON_APNS_TEAM_ID"),
        (key_id, "PIGEON_APNS_KEY_ID"),
        (topic, "PIGEON_APNS_TOPIC"),
        (key, "PIGEON_APNS_KEY_PEM or PIGEON_APNS_KEY_PATH"),
    ]
    .into_iter()
    .filter(|(present, _)| !present)
    .map(|(_, name)| name)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> PushRegistry {
        PushRegistry::new(None, Duration::from_secs(30))
    }

    #[test]
    fn missing_apns_settings_names_only_absent_variables() {
        assert!(missing_apns_settings(true, true, true, true).is_empty());
        assert_eq!(missing_apns_settings(false, false, false, false).len(), 4);
        assert_eq!(
            missing_apns_settings(true, true, true, false),
            ["PIGEON_APNS_KEY_PEM or PIGEON_APNS_KEY_PATH"]
        );
        assert_eq!(
            missing_apns_settings(true, false, true, true),
            ["PIGEON_APNS_KEY_ID"]
        );
    }

    #[test]
    fn push_payload_is_content_free_and_mutable() {
        let payload: serde_json::Value = serde_json::from_str(PUSH_PAYLOAD).unwrap();
        assert_eq!(payload["aps"]["mutable-content"], 1);
        assert_eq!(payload.as_object().unwrap().len(), 1);
        let aps = payload["aps"].as_object().unwrap();
        assert_eq!(
            aps.keys().map(String::as_str).collect::<Vec<_>>(),
            ["alert", "mutable-content"]
        );
        assert_eq!(payload["aps"]["alert"]["title"], "New message");
    }

    #[test]
    fn valid_token_requires_nonempty_bounded_hex() {
        assert!(is_valid_token("00aabb"));
        assert!(!is_valid_token(""));
        assert!(!is_valid_token("zz"));
        assert!(!is_valid_token(&"a".repeat(MAX_TOKEN_LEN + 1)));
    }

    #[test]
    fn register_and_unregister_track_tokens() {
        let r = registry();
        assert!(r.register("mb", "aa".into()));
        assert!(r.register("mb", "bb".into()));
        assert!(r.register("mb", "aa".into()));
        let mut tokens = r.tokens_for("mb");
        tokens.sort();
        assert_eq!(tokens, vec!["aa".to_string(), "bb".to_string()]);

        r.unregister("mb", "aa");
        assert_eq!(r.tokens_for("mb"), vec!["bb".to_string()]);
        r.unregister("mb", "bb");
        assert!(r.tokens_for("mb").is_empty());
        assert!(r.tokens.lock().unwrap().get("mb").is_none());
    }

    #[test]
    fn a_mailbox_keeps_only_its_most_recent_tokens() {
        let r = registry();
        for i in 0..(MAX_TOKENS_PER_MAILBOX + 5) {
            assert!(r.register("mb", format!("{i:02x}")));
        }
        let tokens = r.tokens_for("mb");
        assert_eq!(tokens.len(), MAX_TOKENS_PER_MAILBOX);
        assert!(!tokens.contains(&"00".to_string()));
        assert!(tokens.contains(&format!("{:02x}", MAX_TOKENS_PER_MAILBOX + 4)));
    }

    #[test]
    fn unregistering_the_last_token_clears_the_coalescing_clock() {
        let r = registry();
        r.register("mb", "aa".into());
        assert!(r.should_push_at("mb", Instant::now()));
        assert!(r.last_push.lock().unwrap().contains_key("mb"));

        r.unregister("mb", "aa");
        assert!(!r.last_push.lock().unwrap().contains_key("mb"));
    }

    #[test]
    fn coalescing_suppresses_pushes_inside_the_window() {
        let r = registry();
        let t0 = Instant::now();
        assert!(r.should_push_at("mb", t0));
        assert!(!r.should_push_at("mb", t0 + Duration::from_secs(5)));
        assert!(r.should_push_at("mb", t0 + Duration::from_secs(31)));
    }

    #[test]
    fn classify_only_drops_token_on_410() {
        assert_eq!(classify_apns_status(200), PushOutcome::Delivered);
        assert_eq!(classify_apns_status(410), PushOutcome::Unregister);
        assert_eq!(classify_apns_status(400), PushOutcome::Failed);
        assert_eq!(classify_apns_status(429), PushOutcome::Failed);
        assert_eq!(classify_apns_status(500), PushOutcome::Failed);
    }
}
