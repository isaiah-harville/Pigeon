// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::Path;

use super::registrations::{MAX_PUSH_MAILBOXES, MAX_TOKENS_PER_MAILBOX};
use super::*;
use crate::durable::PUSH_DATABASE;
use crate::source::tests::source;

pub(super) const DEAD_TOKEN: &str = "dead";

const DAY: u64 = 24 * 3600;
const TTL_DAYS: u64 = 90;
const NOW: u64 = 20_000 * DAY;

fn open(dir: &Path, now: u64) -> PushRegistry {
    let config = PushConfig {
        min_interval: INTERVAL,
        token_ttl_days: TTL_DAYS,
    };
    PushRegistry::with_gateway(Gateway::Recorder(Mutex::default()), &config, dir, now).unwrap()
}

fn register(registry: &PushRegistry, mailbox: &str, token: &str, now: u64) -> bool {
    registry.register(&source(), mailbox, token.into(), now)
}

fn tokens(registry: &PushRegistry, mailbox: &str) -> Vec<String> {
    let mut tokens = registry.active.as_ref().unwrap().tokens_for(mailbox);
    tokens.sort();
    tokens
}

/// Whether any of the push database's files holds `text`.
fn on_disk(dir: &Path, text: &str) -> bool {
    ["", "-wal", "-shm"].iter().any(|suffix| {
        std::fs::read(dir.join(format!("{PUSH_DATABASE}{suffix}")))
            .is_ok_and(|file| file.windows(text.len()).any(|part| part == text.as_bytes()))
    })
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
fn a_registration_survives_a_restart_and_an_unregistered_one_does_not_come_back() {
    let dir = tempfile::tempdir().unwrap();
    let registry = open(dir.path(), NOW);
    assert!(register(&registry, "mb", "aa", NOW));
    assert!(register(&registry, "mb", "bb", NOW));
    assert!(register(&registry, "group:reader", "cc", NOW));
    registry.unregister("mb", "aa");
    drop(registry);

    let registry = open(dir.path(), NOW);
    assert_eq!(tokens(&registry, "mb"), ["bb"]);
    assert_eq!(tokens(&registry, "group:reader"), ["cc"]);
    registry.unregister("mb", "bb");
    assert!(tokens(&registry, "mb").is_empty());
    drop(registry);
    assert!(tokens(&open(dir.path(), NOW), "mb").is_empty());
}

#[test]
fn a_deleted_token_is_gone_from_every_file_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let registry = open(dir.path(), NOW);
    let (kept, unregistered, expired) = ("a1".repeat(32), "b2".repeat(32), "c3".repeat(32));
    register(&registry, "old", &expired, NOW);
    register(&registry, "mb", &unregistered, NOW);
    let later = NOW + (TTL_DAYS + 1) * DAY;
    register(&registry, "mb", &kept, later);
    for token in [&kept, &unregistered, &expired] {
        assert!(on_disk(dir.path(), token));
    }
    registry.unregister("mb", &unregistered);
    assert!(!on_disk(dir.path(), &unregistered));
    registry.expire(later);
    assert!(!on_disk(dir.path(), &expired));
    assert!(on_disk(dir.path(), &kept));
}

#[test]
fn a_registration_expires_after_its_days_without_renewal() {
    let dir = tempfile::tempdir().unwrap();
    let registry = open(dir.path(), NOW);
    register(&registry, "renewed", "aa", NOW);
    register(&registry, "left", "bb", NOW);
    register(&registry, "renewed", "aa", NOW + DAY);
    registry.expire(NOW + TTL_DAYS * DAY);
    assert_eq!(tokens(&registry, "left"), ["bb"]);
    let past = NOW + (TTL_DAYS + 1) * DAY;
    registry.expire(past);
    assert!(tokens(&registry, "left").is_empty());
    assert_eq!(tokens(&registry, "renewed"), ["aa"]);
    drop(registry);
    assert_eq!(tokens(&open(dir.path(), past), "renewed"), ["aa"]);
    assert!(tokens(&open(dir.path(), past + DAY), "renewed").is_empty());
}

#[test]
fn only_the_day_of_a_registration_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let registry = open(dir.path(), NOW);
    register(&registry, "mb", "aa", NOW + 12_345);
    register(&registry, "mb", "aa", NOW + 23_456);
    drop(registry);
    let records = PushJournal::open(dir.path()).unwrap().load().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].day, NOW / DAY);
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_the_push_database() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join(PUSH_DATABASE);
    std::fs::write(&database, b"").unwrap();
    std::fs::set_permissions(&database, std::fs::Permissions::from_mode(0o644)).unwrap();
    let registry = open(dir.path(), NOW);
    register(&registry, "mb", "aa", NOW);
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let file = file.unwrap();
        let mode = file.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{:?}", file.file_name());
    }
}

#[test]
fn a_mailbox_drops_the_token_renewed_longest_ago() {
    let dir = tempfile::tempdir().unwrap();
    let registry = open(dir.path(), NOW);
    for index in 0..MAX_TOKENS_PER_MAILBOX {
        register(&registry, "mb", &format!("{index:02x}"), NOW);
    }
    register(&registry, "mb", "00", NOW);
    register(&registry, "mb", "ff", NOW);
    let kept = tokens(&registry, "mb");
    assert_eq!(kept.len(), MAX_TOKENS_PER_MAILBOX);
    assert!(kept.contains(&"00".to_owned()) && kept.contains(&"ff".to_owned()));
    assert!(!kept.contains(&"01".to_owned()));
    drop(registry);
    assert_eq!(tokens(&open(dir.path(), NOW), "mb"), kept);
}

#[test]
fn one_source_cannot_use_up_the_registrations_left_for_others() {
    let dir = tempfile::tempdir().unwrap();
    let journal = PushJournal::open(dir.path()).unwrap();
    let mut registrations = Registrations::open(journal, TTL_DAYS, NOW).unwrap();
    let half = MAX_PUSH_MAILBOXES / 2;
    registrations.fill_for_test(half, NOW / DAY);
    let greedy = source();
    let mut taken = 0;
    while registrations.register(&greedy, &format!("greedy-{taken}"), "aa".into(), NOW) {
        taken += 1;
    }
    assert_eq!(taken, MAX_PUSH_MAILBOXES / 64);
    assert!(registrations.register(&greedy, "greedy-0", "bb".into(), NOW));
    assert!(registrations.register(&source(), "other", "aa".into(), NOW));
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
    let registry = open(&tempfile::tempdir().unwrap().keep(), NOW);
    assert!(register(&registry, "mb", "aa", NOW));
    Arc::new(registry)
}

/// Seconds from `start` at which each push went out.
fn pushes(registry: &PushRegistry, start: tokio::time::Instant) -> Vec<u64> {
    let Some(Active {
        gateway: Gateway::Recorder(pushes),
        ..
    }) = &registry.active
    else {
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
    assert_eq!(registry.active.as_ref().unwrap().windows.len(), 0);
    at(start, 40).await;
    assert_eq!(pushes(&registry, start), [0]);
}

#[tokio::test(start_paused = true)]
async fn a_token_apns_reports_dead_is_deleted_for_good() {
    let dir = tempfile::tempdir().unwrap();
    let registry = Arc::new(open(dir.path(), NOW));
    register(&registry, "mb", DEAD_TOKEN, NOW);
    register(&registry, "mb", "aa", NOW);
    notify_deposit(registry.clone(), "mb".into(), || true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(tokens(&registry, "mb"), ["aa"]);
    assert!(!on_disk(dir.path(), DEAD_TOKEN));
}

#[test]
fn an_unreadable_key_keeps_its_cause_out_of_the_message() {
    let config = ApnsConfig {
        team_id: "team".into(),
        key_id: "key".into(),
        topic: "topic".into(),
        host: "localhost".into(),
        key: ApnsKey::Path("/nonexistent/key.p8".into()),
        alert: ApnsAlert::default(),
    };

    let error = ApnsGateway::new(config).err().unwrap();

    assert_eq!(error.to_string(), "cannot read APNS key");
    assert!(matches!(
        error,
        GatewayError::KeyUnreadable(cause) if cause.kind() == std::io::ErrorKind::NotFound
    ));
}
