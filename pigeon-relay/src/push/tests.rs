// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

fn registry() -> PushRegistry {
    PushRegistry::new(None, Duration::from_secs(30))
}

#[test]
fn signing_a_provider_token_does_not_panic() {
    let claims = Claims {
        iss: "TEAMID".into(),
        iat: 0,
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(b"relay-test"),
    );
    assert!(token.is_ok());
}

#[test]
fn default_alert_text_matches_the_released_payload_byte_for_byte() {
    assert_eq!(
        payload(&ApnsAlert::default()),
        r#"{"aps":{"alert":{"title":"New message","body":"Open Pigeon to read your message."},"mutable-content":1}}"#
    );
}

#[test]
fn alert_text_from_config_keeps_the_payload_content_free_and_mutable() {
    let alert = ApnsAlert {
        title: "Acme Chat".into(),
        body: "You have a \"new\" message".into(),
    };
    let payload: serde_json::Value = serde_json::from_str(&payload(&alert)).unwrap();
    assert_eq!(
        payload,
        serde_json::json!({"aps": {
            "alert": {"title": "Acme Chat", "body": "You have a \"new\" message"},
            "mutable-content": 1,
        }})
    );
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
fn classify_only_drops_token_on_410() {
    assert_eq!(classify_apns_status(200), PushOutcome::Delivered);
    assert_eq!(classify_apns_status(410), PushOutcome::Unregister);
    assert_eq!(classify_apns_status(400), PushOutcome::Failed);
    assert_eq!(classify_apns_status(429), PushOutcome::Failed);
    assert_eq!(classify_apns_status(500), PushOutcome::Failed);
}

const INTERVAL: Duration = Duration::from_secs(30);

fn recording() -> Arc<PushRegistry> {
    let recorder = Gateway::Recorder(Mutex::default());
    let registry = PushRegistry::with_gateway(Some(recorder), INTERVAL);
    assert!(registry.register("mb", "aa".into()));
    Arc::new(registry)
}

/// Seconds from `start` at which each push went out.
fn pushes(registry: &PushRegistry, start: tokio::time::Instant) -> Vec<u64> {
    let Some(Gateway::Recorder(pushes)) = &registry.gateway else {
        panic!("not a recording registry")
    };
    let pushes = pushes.lock().unwrap();
    pushes
        .iter()
        .map(|(at, _)| (*at - start).as_secs())
        .collect()
}

async fn at(start: tokio::time::Instant, seconds: u64) {
    tokio::time::sleep_until(start + Duration::from_secs(seconds)).await;
}

#[tokio::test(start_paused = true)]
async fn a_deposit_inside_the_interval_is_pushed_once_when_it_ends() {
    let registry = recording();
    let start = tokio::time::Instant::now();
    for second in [0, 5, 6, 29] {
        at(start, second).await;
        notify_deposit(registry.clone(), "mb".into(), || true);
    }
    at(start, 200).await;
    assert_eq!(pushes(&registry, start), [0, 30]);
}

#[tokio::test(start_paused = true)]
async fn steady_deposits_never_push_more_than_once_an_interval() {
    let registry = recording();
    let start = tokio::time::Instant::now();
    for second in 0..=95 {
        at(start, second).await;
        notify_deposit(registry.clone(), "mb".into(), || true);
    }
    at(start, 300).await;
    assert_eq!(pushes(&registry, start), [0, 30, 60, 90, 120]);
}

#[tokio::test(start_paused = true)]
async fn a_waiting_push_is_skipped_once_the_mailbox_is_empty() {
    let registry = recording();
    let start = tokio::time::Instant::now();
    notify_deposit(registry.clone(), "mb".into(), || true);
    at(start, 5).await;
    notify_deposit(registry.clone(), "mb".into(), || false);
    at(start, 40).await;
    assert_eq!(pushes(&registry, start), [0]);
    notify_deposit(registry.clone(), "mb".into(), || true);
    at(start, 41).await;
    assert_eq!(pushes(&registry, start), [0, 40]);
}

#[tokio::test(start_paused = true)]
async fn a_waiting_push_ends_with_its_last_token() {
    let registry = recording();
    let start = tokio::time::Instant::now();
    notify_deposit(registry.clone(), "mb".into(), || true);
    at(start, 5).await;
    notify_deposit(registry.clone(), "mb".into(), || true);
    registry.unregister("mb", "aa");
    assert_eq!(registry.windows.len(), 0);
    at(start, 40).await;
    assert_eq!(pushes(&registry, start), [0]);
}
