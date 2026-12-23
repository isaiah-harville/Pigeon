// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;
use crate::limits::MAX_GROUP_FRAME_BYTES;

#[test]
fn absent_values_use_documented_defaults() {
    let config = RelayConfig::from_lookup(|_| None).unwrap();
    assert_eq!(config.bind_addr, "0.0.0.0:8080");
    assert_eq!(config.mailbox.ttl_secs, 30 * 24 * 3600);
    assert_eq!(config.group.max_capabilities_per_group, 128);
    assert_eq!(config.group.lease_secs, 30 * 24 * 3600);
    assert_eq!(config.group_admission_difficulty, 18);
    assert_eq!(config.welcome.ttl_secs, 7 * 24 * 3600);
    assert_eq!(config.welcome.max_welcome_bytes, MAX_GROUP_ITEM_BYTES);
    assert_eq!(config.welcome.max_per_group, 32);
    assert_eq!(config.welcome.max_group_bytes, 32 * 1024 * 1024);
    assert_eq!(config.welcome.max_total_bytes, 1024 * 1024 * 1024);
}

#[test]
fn welcome_drop_bounds_reject_unbounded_or_unfillable_settings() {
    for (variable, value, named) in [
        (
            "PIGEON_WELCOME_DROP_TTL_SECS",
            "31536001",
            "PIGEON_WELCOME_DROP_TTL_SECS",
        ),
        (
            "PIGEON_WELCOME_DROP_MAX_BYTES",
            "4456449",
            "PIGEON_WELCOME_DROP_MAX_BYTES",
        ),
        (
            "PIGEON_WELCOME_DROP_MAX_PER_GROUP",
            "0",
            "PIGEON_WELCOME_DROP_MAX_PER_GROUP",
        ),
        (
            "PIGEON_WELCOME_DROP_MAX_GROUP_BYTES",
            "1048576",
            "PIGEON_WELCOME_DROP_MAX_BYTES",
        ),
        (
            "PIGEON_WELCOME_DROP_MAX_TOTAL_BYTES",
            "1048576",
            "PIGEON_WELCOME_DROP_MAX_GROUP_BYTES",
        ),
    ] {
        let error = RelayConfig::from_lookup(|key| (key == variable).then(|| value.to_string()))
            .unwrap_err();
        assert_eq!(error.variable(), named, "{variable}={value}");
    }
}

#[test]
fn default_invite_entry_limit_admits_every_invite_envelope_a_client_accepts() {
    let config = RelayConfig::from_lookup(|_| None).unwrap();
    let largest = pigeon_core::MAX_GROUP_INVITE_CIPHERTEXT_BYTES
        .max(pigeon_core::MAX_GROUP_INVITE_REPLY_BYTES);
    let published = largest.div_ceil(3) * 4;
    assert!(
        config.invite.max_entry_bytes >= published,
        "a {largest}-byte invite envelope is {published} bytes of base64, over the default {}",
        config.invite.max_entry_bytes
    );
}

#[test]
fn malformed_explicit_value_is_rejected() {
    let error = RelayConfig::from_lookup(|key| {
        (key == "PIGEON_RELAY_MAX_QUEUE").then(|| "many".to_string())
    })
    .unwrap_err();
    assert_eq!(error.variable(), "PIGEON_RELAY_MAX_QUEUE");
}

#[test]
fn zero_capacity_is_rejected() {
    let error =
        RelayConfig::from_lookup(|key| (key == "PIGEON_GROUP_MAX_GROUPS").then(|| "0".to_string()))
            .unwrap_err();
    assert_eq!(error.variable(), "PIGEON_GROUP_MAX_GROUPS");
}

#[test]
fn invalid_group_admission_and_lease_settings_are_rejected() {
    for (variable, value) in [
        ("PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS", "0"),
        ("PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS", "29"),
        ("PIGEON_GROUP_LEASE_SECS", "0"),
    ] {
        let error = RelayConfig::from_lookup(|key| (key == variable).then(|| value.to_string()))
            .unwrap_err();
        assert_eq!(error.variable(), variable);
    }
}

#[test]
fn invite_and_socket_bounds_reject_undeliverable_or_unbounded_settings() {
    for (variable, value) in [
        ("PIGEON_RELAY_MAX_CONNECTIONS", "0"),
        ("PIGEON_GROUP_MAX_CAPABILITIES", "129"),
        ("PIGEON_INVITE_TTL_SECS", "31536001"),
        ("PIGEON_INVITE_MAX_ENTRY_BYTES", "262145"),
    ] {
        let error = RelayConfig::from_lookup(|key| (key == variable).then(|| value.to_string()))
            .unwrap_err();
        assert_eq!(error.variable(), variable);
    }
}

#[test]
fn group_item_limits_cannot_exceed_one_mls_object_plus_envelope() {
    for variable in [
        "PIGEON_GROUP_MAX_ENTRY_BYTES",
        "PIGEON_COORDINATOR_MAX_CANDIDATE_BYTES",
    ] {
        let error = RelayConfig::from_lookup(|key| {
            (key == variable).then(|| (MAX_GROUP_ITEM_BYTES + 1).to_string())
        })
        .unwrap_err();
        assert_eq!(error.variable(), variable);
    }
}

#[test]
fn group_items_default_to_one_mls_object_plus_envelope() {
    let config = RelayConfig::from_lookup(|_| None).unwrap();
    assert_eq!(config.group.max_entry_bytes, MAX_GROUP_ITEM_BYTES);
    assert_eq!(config.coordinator.max_candidate_bytes, MAX_GROUP_ITEM_BYTES);
}

#[test]
fn ed25519_coordinator_seed_variable_stops_startup_by_name() {
    let error = RelayConfig::from_lookup(|key| {
        (key == "PIGEON_COORDINATOR_SIGNING_SEED_HEX").then(|| "11".repeat(32))
    })
    .unwrap_err();
    assert_eq!(error.variable(), "PIGEON_COORDINATOR_SIGNING_SEED_HEX");
    assert!(
        error
            .to_string()
            .contains("PIGEON_COORDINATOR_MLDSA65_SEED_HEX")
    );
}

#[test]
fn coordinator_seed_must_be_32_hex_bytes() {
    for value in ["11".repeat(31), "11".repeat(64), "zz".repeat(32)] {
        let error = RelayConfig::from_lookup(|key| {
            (key == "PIGEON_COORDINATOR_MLDSA65_SEED_HEX").then(|| value.clone())
        })
        .unwrap_err();
        assert_eq!(error.variable(), "PIGEON_COORDINATOR_MLDSA65_SEED_HEX");
    }
}

#[test]
fn coordinator_seed_is_redacted_from_debug_output() {
    let config = RelayConfig::from_lookup(|key| {
        (key == "PIGEON_COORDINATOR_MLDSA65_SEED_HEX").then(|| "11".repeat(32))
    })
    .unwrap();
    let debug = format!("{config:?}");
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains(&"11".repeat(32)));
}

#[test]
fn shared_byte_budgets_must_hold_one_group_frame() {
    let config = RelayConfig::from_lookup(|_| None).unwrap();
    assert_eq!(config.max_inbound_bytes, 256 * 1024 * 1024);
    assert_eq!(config.max_outbound_bytes, 128 * 1024 * 1024);
    for budget in [
        "PIGEON_RELAY_MAX_INBOUND_BYTES",
        "PIGEON_RELAY_MAX_OUTBOUND_BYTES",
    ] {
        let with = |bytes: usize| {
            RelayConfig::from_lookup(|key| (key == budget).then(|| bytes.to_string()))
        };
        let error = with(MAX_GROUP_FRAME_BYTES - 1).unwrap_err();
        assert_eq!(error.variable(), budget);
        assert!(with(MAX_GROUP_FRAME_BYTES).is_ok());
    }
}

#[test]
fn one_scope_gets_64_mib_or_all_of_a_smaller_total() {
    let shares = |total: Option<usize>| {
        let config = RelayConfig::from_lookup(|key| {
            let is_total = [
                "PIGEON_RELAY_MAX_TOTAL_BYTES",
                "PIGEON_GROUP_MAX_TOTAL_BYTES",
                "PIGEON_COORDINATOR_MAX_TOTAL_BYTES",
            ]
            .contains(&key);
            total.filter(|_| is_total).map(|bytes| bytes.to_string())
        })
        .unwrap();
        [
            config.mailbox.max_mailbox_bytes,
            config.group.max_group_bytes,
            config.coordinator.max_log_bytes,
        ]
    };
    assert_eq!(shares(None), [64 * 1024 * 1024; 3]);
    let small = 8 * 1024 * 1024;
    assert_eq!(shares(Some(small)), [small; 3]);
    let error = RelayConfig::from_lookup(|key| {
        (key == "PIGEON_RELAY_MAX_MAILBOX_BYTES").then(|| "1073741824".into())
    })
    .unwrap_err();
    assert_eq!(error.variable(), "PIGEON_RELAY_MAX_MAILBOX_BYTES");
}

#[test]
fn blob_settings_default_to_30_days_1_gib_per_scope_and_10_gib_in_all() {
    let config = RelayConfig::from_lookup(|_| None).unwrap();
    assert_eq!(config.blob.ttl_secs, 30 * 24 * 3600);
    assert_eq!(config.blob.max_scope_bytes, 1024 * 1024 * 1024);
    assert_eq!(config.blob.max_total_bytes, 10 * 1024 * 1024 * 1024);
    assert_eq!(config.blob.max_blobs_per_scope, 4096);
}

#[test]
fn blob_bounds_reject_unbounded_or_unfillable_settings() {
    for (variable, value, named) in [
        (
            "PIGEON_RELAY_BLOB_TTL_SECS",
            "31536001",
            "PIGEON_RELAY_BLOB_TTL_SECS",
        ),
        (
            "PIGEON_RELAY_BLOB_TTL_SECS",
            "0",
            "PIGEON_RELAY_BLOB_TTL_SECS",
        ),
        (
            "PIGEON_RELAY_BLOB_SCOPE_BYTES",
            "1048591",
            "PIGEON_RELAY_BLOB_SCOPE_BYTES",
        ),
        (
            "PIGEON_RELAY_BLOB_TOTAL_BYTES",
            "1048576",
            "PIGEON_RELAY_BLOB_SCOPE_BYTES",
        ),
        (
            "PIGEON_RELAY_BLOB_TOTAL_BYTES",
            "lots",
            "PIGEON_RELAY_BLOB_TOTAL_BYTES",
        ),
    ] {
        let error = RelayConfig::from_lookup(|key| (key == variable).then(|| value.to_string()))
            .unwrap_err();
        assert_eq!(error.variable(), named, "{variable}={value}");
    }
    let config = RelayConfig::from_lookup(|key| {
        (key == "PIGEON_RELAY_BLOB_SCOPE_BYTES").then(|| "1048592".to_string())
    })
    .unwrap();
    assert_eq!(config.blob.max_scope_bytes, 1_048_592);
}

#[test]
fn trusted_proxies_are_addresses_or_ranges_but_never_everyone() {
    let parse = |value: &str| {
        RelayConfig::from_lookup(|key| (key == "PIGEON_TRUSTED_PROXY_IP").then(|| value.into()))
    };
    assert!(parse("10.0.0.5").is_ok());
    assert!(parse("10.0.0.5, 10.42.0.0/24").is_ok());
    for refused in ["0.0.0.0/0", "traefik"] {
        let error = parse(refused).unwrap_err();
        assert_eq!(error.variable(), "PIGEON_TRUSTED_PROXY_IP");
    }
}

#[test]
fn push_registrations_are_kept_90_days_and_at_most_a_year() {
    let days = |value: Option<&str>| {
        RelayConfig::from_lookup(|key| {
            value
                .filter(|_| key == "PIGEON_APNS_TOKEN_TTL_DAYS")
                .map(Into::into)
        })
        .map(|config| config.push.token_ttl_days)
    };
    assert_eq!(days(None).unwrap(), 90);
    assert_eq!(days(Some("365")).unwrap(), 365);
    let error = days(Some("366")).unwrap_err();
    assert_eq!(error.variable(), "PIGEON_APNS_TOKEN_TTL_DAYS");
}
