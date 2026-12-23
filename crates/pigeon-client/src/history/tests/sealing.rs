// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What entries show and when they open.

use super::super::fact::{FactId, HistoryFact, MessageFact};
use super::super::key::{EntryKeys, writer};
use super::*;

fn key() -> HistoryKey {
    HistoryKey::generate(None, START).unwrap()
}

fn message(id: &str, text: &str) -> HistoryFact {
    HistoryFact::Message(MessageFact {
        reference: MessageRef::direct(member(ALICE), id),
        mine: false,
        group_person: None,
        conversation: chat_with(ALICE),
        recorded_at_ms: START,
        sent_at_ms: 0,
        content: text_content(text),
    })
}

fn seal(keys: &EntryKeys, fact: &HistoryFact) -> SealedEntry {
    keys.seal(fact.id(), &fact.encode()).unwrap()
}

fn open(keys: &EntryKeys, entry: &SealedEntry) -> Option<HistoryFact> {
    HistoryFact::decode(&keys.open(entry.name, &entry.bytes)?)
}

#[test]
fn an_entry_opens_only_under_its_key_name_and_key_id() {
    let keys = EntryKeys::of(&key());
    let fact = message("1", "hello");
    let entry = seal(&keys, &fact);
    assert_eq!(open(&keys, &entry), Some(fact));

    assert!(open(&EntryKeys::of(&key()), &entry).is_none());
    let mut renamed = entry.clone();
    renamed.name.0[0] ^= 1;
    assert!(open(&keys, &renamed).is_none());
    for at in 0..entry.bytes.len() {
        let mut changed = entry.clone();
        changed.bytes[at] ^= 1;
        assert!(open(&keys, &changed).is_none(), "byte {at}");
    }
    for length in 0..entry.bytes.len() {
        assert!(keys.open(entry.name, &entry.bytes[..length]).is_none());
    }
}

#[test]
fn an_entry_shows_only_the_next_power_of_two_of_its_size() {
    let keys = EntryKeys::of(&key());
    let size = |text: &str| seal(&keys, &message("1", text)).bytes.len();
    let overhead = 1 + 24 + 16;
    assert_eq!(size("hi"), 256 + overhead);
    assert_eq!(size("hi"), size("a longer message"));
    assert_eq!(size(&"x".repeat(300)), 512 + overhead);
    assert_eq!(size(&"x".repeat(60_000)), 65_536 + overhead);
}

#[test]
fn a_fact_too_large_for_any_client_to_send_is_refused() {
    let keys = EntryKeys::of(&key());
    let fact = message("1", &"x".repeat(300_000));
    assert!(matches!(
        keys.seal(fact.id(), &fact.encode()),
        Err(HistoryError::TooLarge)
    ));
}

#[test]
fn two_devices_name_a_fact_alike_only_under_the_same_key() {
    let (first, second) = (key(), key());
    let id = message("6f9619ff-8b86-4d01-b42d-00cf4fc964ff", "x").id();
    let again = message("6F9619FF-8B86-4D01-B42D-00CF4FC964FF", "y").id();
    assert_eq!(id, again, "the letter case of a message id does not count");
    assert_eq!(
        EntryKeys::of(&first).name(id),
        EntryKeys::of(&first.clone()).name(again)
    );
    assert_ne!(
        EntryKeys::of(&first).name(id),
        EntryKeys::of(&second).name(id)
    );
}

#[test]
fn messages_with_one_id_from_two_senders_or_two_groups_are_two_messages() {
    let ids: Vec<FactId> = [
        MessageRef::direct(member(ALICE), "1"),
        MessageRef::direct(member(BOB), "1"),
        MessageRef::group([1; 32], member(ALICE), "1"),
        MessageRef::group([2; 32], member(ALICE), "1"),
        MessageRef::group([1; 32], member(BOB), "1"),
        MessageRef::direct(member(ALICE), "2"),
    ]
    .iter()
    .map(MessageRef::fact_id)
    .collect();
    let distinct: BTreeSet<_> = ids.iter().collect();
    assert_eq!(distinct.len(), ids.len());
}

#[test]
fn a_sealed_entry_is_the_form_that_can_be_stored() {
    let entry = seal(&EntryKeys::of(&key()), &message("1", "hello"));
    let json = serde_json::to_string(&entry).unwrap();
    assert!(!json.contains("hello"));
    assert_eq!(serde_json::from_str::<SealedEntry>(&json).unwrap(), entry);
}

#[test]
fn every_device_writes_with_the_newest_key_and_the_lowest_id_breaks_a_tie() {
    let old = HistoryKey::generate(None, START).unwrap();
    let ahead = HistoryKey::generate(Some(&old), START + 1_000_000).unwrap();
    let behind = HistoryKey::generate(Some(&ahead), START).unwrap();
    assert!(behind.created_at_ms() > ahead.created_at_ms());
    assert_eq!(
        writer(&[behind.clone(), old.clone(), ahead]),
        Some(&behind),
        "a key made on a slow clock still replaces the one before it"
    );
    let twin = HistoryKey::generate(None, START).unwrap();
    let lowest = if old.id() < twin.id() { &old } else { &twin };
    assert_eq!(writer(&[old.clone(), twin.clone()]), Some(lowest));
    assert_eq!(writer(&[twin.clone(), old.clone()]), Some(lowest));
}

#[test]
fn a_key_survives_its_own_encoding_and_prints_no_secret() {
    let key = key();
    let bytes = key.to_secret_bytes();
    assert_eq!(HistoryKey::from_secret_bytes(&bytes), Some(key.clone()));
    assert_eq!(HistoryKey::from_secret_bytes(&bytes[1..]), None);
    let secret = hex::encode(&bytes[bytes.len() - 32..]);
    assert!(!format!("{key:?}").contains(&secret));
}

/// Entries last for years, so what one version sealed every later one opens.
/// The name comes from Python's `hmac` and `hashlib`.
#[test]
fn an_entry_sealed_by_the_first_version_opens_forever() {
    let mut secret = vec![1];
    secret.extend([0x11; 16]);
    secret.extend(START.to_be_bytes());
    secret.extend([0x5a; 32]);
    let keys = EntryKeys::of(&HistoryKey::from_secret_bytes(&secret).unwrap());
    let fact = message("1", "hello");
    let name = hex::encode(keys.name(fact.id()).0);
    assert_eq!(name, "ff4b96d4801fd5f1dab1d348f94c1fde");
    let sealed = hex::decode(include_str!("entry_v1.hex").trim()).unwrap();
    let entry = SealedEntry {
        name: keys.name(fact.id()),
        key_id: HistoryKeyId([0x11; 16]),
        bytes: sealed,
    };
    assert_eq!(open(&keys, &entry), Some(fact));
}
