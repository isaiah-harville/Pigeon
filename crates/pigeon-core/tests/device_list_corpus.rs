// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The golden device lists in `proto/directory/device-list-v1/`, which a
//! directory in any language tests against. `PIGEON_WRITE_CORPUS=1` rewrites
//! them from the cases below.

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use common::TestIdentity;
use common::directory::*;
use pigeon_core::{AccountName, DeviceList, PersonId, PinnedDirectory, SigningKeypair, wire_proto};
use prost::Message;
use serde_json::{Value, json};

fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../proto/directory/device-list-v1")
}

fn read(name: &str) -> Value {
    let path = directory().join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// Compares `expected` with the golden file, or writes it.
fn check(name: &str, expected: &Value) {
    if std::env::var_os("PIGEON_WRITE_CORPUS").is_some() {
        let text = serde_json::to_string_pretty(expected).unwrap() + "\n";
        std::fs::write(directory().join(name), text).unwrap();
    }
    assert_eq!(&read(name), expected, "{name}");
}

fn text(value: &Value, field: &str) -> String {
    value[field].as_str().unwrap().to_owned()
}

fn next_key() -> SigningKeypair {
    SigningKeypair::from_seed(&NEXT_DIRECTORY_SEED)
}

fn keys() -> Value {
    let key = |seed: [u8; 32]| {
        json!({
            "seed": hex::encode(seed),
            "public_key": hex::encode(SigningKeypair::from_seed(&seed).public_key().as_slice()),
        })
    };
    json!({
        "directory": DIRECTORY,
        "current": key(DIRECTORY_SEED),
        "next": key(NEXT_DIRECTORY_SEED),
    })
}

fn accepted(list: &DeviceList, signed_by: &str) -> Value {
    let key = if signed_by == "next" {
        next_key()
    } else {
        key()
    };
    let signed = list.sign(&key).encode();
    let parts = wire_proto::SignedDeviceList::decode(signed.as_slice()).unwrap();
    let held = PinnedDirectory::new(DIRECTORY, vec![key.public_key()])
        .unwrap()
        .verify(&signed)
        .unwrap();
    let PersonId::Account(person_id) = held.person_id() else {
        panic!("a list names an account");
    };
    json!({
        "signed_by": signed_by,
        "account": list.account().account(),
        "version": list.version(),
        "issued_at_ms": list.issued_at_ms(),
        "devices": list
            .devices()
            .iter()
            .map(|device| {
                json!({
                    "member_id": hex::encode(device.member_id().as_bytes()),
                    "contact_card": hex::encode(device.card.encode()),
                    "added_version": device.added_version,
                })
            })
            .collect::<Vec<_>>(),
        "person_id": hex::encode(person_id),
        "body": hex::encode(&parts.body),
        "digest": hex::encode(held.digest()),
        "deterministic_signature": hex::encode(&parts.signature),
        "signed_list": hex::encode(&signed),
    })
}

fn accepted_cases() -> [(&'static str, Value); 5] {
    let two = list("ada", 3, &[(1, 1), (2, 3)]);
    [
        (
            "accepted-one-device.json",
            accepted(&list("ada", 1, &[(1, 1)]), "current"),
        ),
        ("accepted-two-devices.json", accepted(&two, "current")),
        ("accepted-two-devices-next-key.json", accepted(&two, "next")),
        (
            "accepted-eight-devices.json",
            accepted(
                &list("ada", 8, &[1, 2, 3, 4, 5, 6, 7, 8].map(|n| (n, n.into()))),
                "current",
            ),
        ),
        (
            "accepted-no-devices.json",
            accepted(&list("ada", 9, &[]), "current"),
        ),
    ]
}

fn refused_cases() -> Vec<(&'static str, &'static str, Vec<u8>)> {
    let domain = b"pigeon.device-list.v1";
    let good = signed("ada", 3, &[(1, 1), (2, 3)]);
    let mut changed = wire_proto::SignedDeviceList::decode(good.as_slice()).unwrap();
    let body = changed.body.clone();
    *changed.body.last_mut().unwrap() ^= 1;
    let elsewhere = AccountName::new("Other Accounts", "ada").unwrap();
    let elsewhere = DeviceList::new(elsewhere, 3, 0, vec![device(1, 1)]).unwrap();
    vec![
        (
            "refused-changed-body.json",
            "one bit of the body differs from what was signed",
            changed.encode_to_vec(),
        ),
        (
            "refused-no-domain.json",
            "the signature covers the body without \"pigeon.device-list.v1\"",
            sign_body(&body, b"", &key()),
        ),
        (
            "refused-other-key.json",
            "a device signed the list, not the directory",
            sign_body(&body, domain, &TestIdentity::new(1).root),
        ),
        (
            "refused-other-directory.json",
            "the list is for a directory of another name",
            elsewhere.sign(&key()).encode(),
        ),
        (
            "refused-version-zero.json",
            "versions start at 1",
            signed_after(|list| list.version = 0),
        ),
        (
            "refused-unsorted.json",
            "devices are not in ascending order of member id",
            signed_after(|list| list.devices.reverse()),
        ),
        (
            "refused-duplicate.json",
            "one device is listed twice",
            signed_after(|list| list.devices = vec![list.devices[0].clone(); 2]),
        ),
        (
            "refused-added-after-version.json",
            "a device's added version is above the list's version",
            signed_after(|list| list.devices[0].added_version = 4),
        ),
        (
            "refused-nine-devices.json",
            "an account has at most 8 devices",
            nine_devices(),
        ),
    ]
}

#[test]
fn every_golden_list_is_what_this_core_signs_and_accepts() {
    check("keys.json", &keys());
    for (name, expected) in accepted_cases() {
        check(name, &expected);
    }
}

#[test]
fn every_golden_refusal_is_refused() {
    for (name, why, signed) in refused_cases() {
        check(
            name,
            &json!({ "why": why, "signed_list": hex::encode(&signed) }),
        );
        assert!(verify(&signed).is_err(), "{name}");
    }
}

#[test]
fn a_list_signed_by_gos_standard_library_verifies() {
    let go = read("accepted-signed-by-go.json");
    let signed = hex::decode(text(&go, "signed_list")).unwrap();

    let held = verify(&signed).unwrap();

    let two = read("accepted-two-devices.json");
    assert_eq!(hex::encode(held.digest()), text(&two, "digest"));
    assert_ne!(
        text(&go, "signed_list"),
        text(&two, "signed_list"),
        "Go signed with its own randomness"
    );
}

#[test]
fn the_tests_name_every_golden_file() {
    let named: BTreeSet<String> = accepted_cases()
        .iter()
        .map(|(name, _)| *name)
        .chain(refused_cases().iter().map(|(name, _, _)| *name))
        .chain(["keys.json", "accepted-signed-by-go.json", "README.md"])
        .map(str::to_owned)
        .collect();
    let present: BTreeSet<String> = std::fs::read_dir(directory())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(present, named);
}
