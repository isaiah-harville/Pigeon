// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn registration_admission_limits_one_window_and_recovers_next_window() {
    let mut admission = RegistrationAdmission::default();
    for _ in 0..60 {
        assert!(admission.admit(100));
    }
    assert!(!admission.admit(159));
    assert!(admission.admit(160));
}

#[test]
fn socket_registration_attempts_are_bounded() {
    let mut attempts = RegistrationAttempts::default();
    for _ in 0..8 {
        assert!(attempts.admit());
    }
    assert!(!attempts.admit());
}

#[test]
fn existing_registration_is_visible_to_admission_check() {
    let (_directory, mut store) = temp_store(config());
    let registration = registration(3);
    assert!(!store.contains_group(&registration.coordination_id));
    store.register_at(registration.clone(), 0).unwrap();
    assert!(store.contains_group(&registration.coordination_id));
}

#[test]
fn group_rejects_the_129th_capability() {
    let (_directory, mut store) = temp_store(config());
    assert_eq!(
        store.register_at(registration(129), 0),
        Err(StoreError::CapabilityLimit)
    );
}

#[test]
fn identical_group_registration_retry_is_idempotent_but_conflicts_fail() {
    let (_directory, mut store) = temp_store(config());
    let original = registration(3);

    store.register_at(original.clone(), 0).unwrap();
    store.register_at(original, 0).unwrap();

    let mut conflicting = registration(3);
    conflicting.capabilities[0].capability_id = [99; 32];
    assert_eq!(
        store.register_at(conflicting, 0),
        Err(StoreError::AlreadyRegistered)
    );
}

#[test]
fn expired_registration_id_remains_bound_to_original_controller() {
    let (_directory, mut store) = temp_store(config());
    let original = registration(3);
    store.register_at(original.clone(), 0).unwrap();
    store.expire_at(62);

    let mut takeover = original.clone();
    takeover.permanent_controller_public_key = test_key(2);
    takeover.capabilities[1].can_control = true;
    assert_eq!(
        store.register_at(takeover, 0),
        Err(StoreError::AlreadyRegistered)
    );
    assert!(store.register_at(original, 0).is_ok());
}
