// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What makes a device list acceptable: a pinned key signed these bytes, for
//! this directory, and they keep to the format (ADR 0018).

mod common;

use common::TestIdentity;
use common::directory::*;
use pigeon_core::{
    AccountName, DeviceList, DirectoryError, MAX_CLIENT_COMMAND_BYTES, PersonId, PinnedDirectory,
    SigningKeypair, wire_proto,
};
use prost::Message;

fn refusal(signed: &[u8]) -> DirectoryError {
    verify(signed).unwrap_err()
}

fn is_invalid(signed: &[u8]) -> bool {
    matches!(refusal(signed), DirectoryError::InvalidList(_))
}

#[test]
fn a_list_a_pinned_key_signed_is_read_as_signed() {
    let signed = signed("ada", 3, &[(1, 1), (2, 3)]);

    let held = verify(&signed).unwrap();

    assert_eq!(held.list(), &list("ada", 3, &[(1, 1), (2, 3)]));
    assert_eq!(held.signed(), signed);
    assert_eq!(held.person_id(), account("ada").person_id());
}

#[test]
fn a_list_no_pinned_key_signed_is_refused() {
    let stranger = SigningKeypair::from_seed(&[9; 32]);
    let forged = list("ada", 3, &[(1, 1)]).sign(&stranger).encode();
    assert_eq!(refusal(&forged), DirectoryError::Untrusted);

    let device = TestIdentity::new(1);
    let own = list("ada", 3, &[(1, 1)]).sign(&device.root).encode();
    assert_eq!(refusal(&own), DirectoryError::Untrusted);
}

#[test]
fn changing_any_part_of_a_signed_list_is_refused() {
    let signed = signed("ada", 3, &[(1, 1), (2, 3)]);
    let parsed = wire_proto::SignedDeviceList::decode(signed.as_slice()).unwrap();
    for position in (0..parsed.body.len()).step_by(7) {
        let mut changed = parsed.clone();
        changed.body[position] ^= 1;
        assert_eq!(
            refusal(&changed.encode_to_vec()),
            DirectoryError::Untrusted,
            "byte {position}"
        );
    }
    let mut extended = parsed.clone();
    extended.body.extend([0xf8, 0x06, 0x01]);
    assert_eq!(
        refusal(&extended.encode_to_vec()),
        DirectoryError::Untrusted
    );
    let mut unsigned = parsed;
    unsigned.signature.clear();
    assert_eq!(
        refusal(&unsigned.encode_to_vec()),
        DirectoryError::Untrusted
    );
}

#[test]
fn a_signature_the_directory_key_made_for_anything_else_is_refused() {
    let body = list("ada", 3, &[(1, 1)]);
    let body = wire_proto::SignedDeviceList::decode(body.sign(&key()).encode().as_slice())
        .unwrap()
        .body;
    for domain in [
        b"".as_slice(),
        b"pigeon.device-list.v2",
        b"pigeon/mailbox-challenge/v1",
    ] {
        assert_eq!(
            refusal(&sign_body(&body, domain, &key())),
            DirectoryError::Untrusted
        );
    }
}

#[test]
fn a_list_for_another_directory_is_refused_under_the_same_key() {
    let elsewhere = AccountName::new("Other Accounts", "ada").unwrap();
    let signed = DeviceList::new(elsewhere, 1, 0, vec![device(1, 1)])
        .unwrap()
        .sign(&key())
        .encode();
    assert_eq!(refusal(&signed), DirectoryError::OtherDirectory);
}

#[test]
fn a_signed_list_that_breaks_the_format_is_refused() {
    assert!(is_invalid(&signed_after(|list| list.version = 0)));
    assert!(is_invalid(&signed_after(|list| list.issued_at_ms = -1)));
    assert!(is_invalid(&signed_after(|list| list.account = None)));
    assert!(is_invalid(&signed_after(|list| list.devices.reverse())));
    assert!(is_invalid(&signed_after(|list| {
        list.devices = vec![list.devices[0].clone(); 2];
    })));
    assert!(is_invalid(&signed_after(|list| {
        list.devices[0].added_version = 4;
    })));
    assert!(is_invalid(&signed_after(|list| {
        list.devices[0].added_version = 0;
    })));
    assert!(is_invalid(&signed_after(|list| {
        list.devices[0].contact_card.truncate(20);
    })));
    assert!(is_invalid(&sign_body(
        b"\xff not a list",
        b"pigeon.device-list.v1",
        &key()
    )));
    assert!(is_invalid(b"\xff not a signed list"));
    for name in ["", " ada", "ada\n", "ada\u{202E}", &"a".repeat(257)] {
        let signed = signed_after(|list| list.account.as_mut().unwrap().account = name.into());
        assert!(
            matches!(refusal(&signed), DirectoryError::InvalidName { .. }),
            "{name:?}"
        );
    }
}

#[test]
fn an_account_has_at_most_eight_devices() {
    let devices: Vec<_> = (1..=8).map(|seed| (seed, 1)).collect();
    assert_eq!(
        verify(&signed("ada", 1, &devices))
            .unwrap()
            .list()
            .devices()
            .len(),
        8
    );
    assert!(is_invalid(&nine_devices()));
    let devices = (1..=9).map(|seed| device(seed, 1)).collect();
    assert!(DeviceList::new(account("ada"), 1, 0, devices).is_err());
}

#[test]
fn an_oversized_list_is_refused_before_its_signature_is_checked() {
    let padded = sign_body(&vec![0; 9 * 1024], b"pigeon.device-list.v1", &key());
    assert!(is_invalid(&padded));
    assert!(is_invalid(&vec![0; MAX_CLIENT_COMMAND_BYTES]));
}

#[test]
fn fields_a_later_directory_adds_are_ignored() {
    let body = wire_proto::SignedDeviceList::decode(signed("ada", 3, &[(1, 1)]).as_slice())
        .unwrap()
        .body;
    let newer = [body.as_slice(), &[0xf8, 0x06, 0x01]].concat();
    let signed = sign_body(&newer, b"pigeon.device-list.v1", &key());
    assert_eq!(verify(&signed).unwrap().list(), &list("ada", 3, &[(1, 1)]));
}

#[test]
fn a_directory_moves_to_its_next_key_without_changing_who_people_are() {
    let next = SigningKeypair::from_seed(&NEXT_DIRECTORY_SEED);
    let both =
        PinnedDirectory::new(DIRECTORY, vec![key().public_key(), next.public_key()]).unwrap();
    let only_next = PinnedDirectory::new(DIRECTORY, vec![next.public_key()]).unwrap();
    let list = list("ada", 3, &[(1, 1)]);
    let (old, new) = (list.sign(&key()).encode(), list.sign(&next).encode());

    let (by_old, by_new) = (both.verify(&old).unwrap(), both.verify(&new).unwrap());

    assert_eq!(by_old.person_id(), by_new.person_id());
    assert_eq!(
        by_old.digest(),
        by_new.digest(),
        "peers that pin either key agree on the list"
    );
    assert_eq!(only_next.verify(&old), Err(DirectoryError::Untrusted));
    assert_eq!(only_next.verify(&new), Ok(by_new));
}

#[test]
fn a_directory_is_pinned_with_one_key_or_two_different_ones() {
    let keys = |seeds: &[u8]| {
        seeds
            .iter()
            .map(|seed| SigningKeypair::from_seed(&[*seed; 32]).public_key())
            .collect::<Vec<_>>()
    };
    for refused in [vec![], keys(&[1, 1]), keys(&[1, 2, 3])] {
        assert_eq!(
            PinnedDirectory::new(DIRECTORY, refused),
            Err(DirectoryError::KeyCount)
        );
    }
    assert!(PinnedDirectory::new(DIRECTORY, keys(&[1, 2])).is_ok());
    assert!(matches!(
        PinnedDirectory::new("", keys(&[1])),
        Err(DirectoryError::InvalidName { .. })
    ));
}

#[test]
fn a_person_is_named_by_directory_and_account() {
    let PersonId::Account(id) = account("ada").person_id() else {
        panic!("an account names a person");
    };
    let expected = {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(b"pigeon.person.v1");
        hash.update(16u32.to_be_bytes());
        hash.update(b"Example Accountsada");
        <[u8; 32]>::from(hash.finalize())
    };
    assert_eq!(id, expected);
}
