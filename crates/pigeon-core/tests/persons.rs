// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! An account's devices as one client sees them: which lists it takes, which
//! devices count, and who may reject one (ADR 0018).

mod common;

use common::chat::*;
use common::directory::*;
use common::{checkpoint, snapshot};
use pigeon_core::wire_proto::app_event::Body;
use pigeon_core::{
    ClientCommand, DirectoryError, Error, MemberId, Person, PigeonClient, WholeStateStore,
    wire_proto,
};

const ME: u8 = 50;

fn apply_list(client: &mut Client, id: &str, signed: &[u8]) -> Result<(), Error> {
    apply_with_vouched(client, id, signed, None)
}

fn apply_with_vouched(
    client: &mut Client,
    id: &str,
    signed: &[u8],
    vouched: Option<MemberId>,
) -> Result<(), Error> {
    client
        .execute(ClientCommand::apply_device_list(id, signed.to_vec(), vouched, 1).unwrap())
        .map(drop)
}

fn refused(client: &mut Client, id: &str, signed: &[u8]) -> DirectoryError {
    match apply_list(client, id, signed) {
        Err(Error::Directory(error)) => error,
        other => panic!("expected a directory error, got {other:?}"),
    }
}

fn pinning(seed: u8) -> Client {
    let mut client = client(seed);
    client.pin_directory(pinned());
    client
}

fn ada(client: &Client) -> Person {
    client
        .person(&account("ada").person_id())
        .unwrap()
        .expect("Ada has a device list")
}

fn devices(client: &Client) -> Vec<MemberId> {
    ada(client).effective_devices()
}

fn members(seeds: &[u8]) -> Vec<MemberId> {
    seeds.iter().map(|seed| member(*seed)).collect()
}

/// This client's own account is Ada's, so its word counts without a chat.
fn as_ada(seed: u8, versions: &[(u64, &[(u8, u64)])]) -> Client {
    let mut client = pinning(seed);
    set_account(&mut client, "ada");
    for (version, devices) in versions {
        apply_list(
            &mut client,
            &format!("v{version}"),
            &signed("ada", *version, devices),
        )
        .unwrap();
    }
    client
}

fn set_account(client: &mut Client, name: &str) {
    client
        .execute(ClientCommand::set_own_account(format!("account-{name}"), name).unwrap())
        .unwrap();
}

#[test]
fn without_a_pinned_directory_no_list_is_taken() {
    let mut client = client(ME);
    assert_eq!(
        refused(&mut client, "list", &signed("ada", 1, &[(1, 1)])),
        DirectoryError::NotPinned
    );
}

#[test]
fn a_newer_list_replaces_the_devices_and_may_skip_versions() {
    let mut client = pinning(ME);
    apply_list(&mut client, "v1", &signed("ada", 1, &[(1, 1)])).unwrap();
    assert_eq!(devices(&client), members(&[1]));
    apply_list(
        &mut client,
        "v7",
        &signed("ada", 7, &[(1, 1), (2, 4), (3, 7)]),
    )
    .unwrap();
    assert_eq!(devices(&client), members(&[1, 2, 3]));
    apply_list(&mut client, "v8", &signed("ada", 8, &[(3, 7)])).unwrap();
    assert_eq!(devices(&client), members(&[3]));
    apply_list(&mut client, "v9", &signed("ada", 9, &[])).unwrap();
    assert_eq!(devices(&client), members(&[]));
}

#[test]
fn an_older_list_never_brings_a_removed_device_back() {
    let mut client = pinning(ME);
    let before = signed("ada", 2, &[(1, 1), (2, 2)]);
    apply_list(&mut client, "before", &before).unwrap();
    apply_list(&mut client, "after", &signed("ada", 3, &[(1, 1)])).unwrap();

    assert_eq!(
        refused(&mut client, "replayed", &before),
        DirectoryError::Older {
            held: 3,
            offered: 2
        }
    );
    assert_eq!(devices(&client), members(&[1]));
}

#[test]
fn a_second_list_with_the_same_version_is_reported_and_the_first_stays() {
    let mut client = pinning(ME);
    apply_list(&mut client, "first", &signed("ada", 2, &[(1, 1)])).unwrap();
    let other = signed("ada", 2, &[(1, 1), (2, 2)]);
    for id in ["second", "again"] {
        apply_list(&mut client, id, &other).unwrap();
    }
    let events = common::snapshot(&client).pending_events;
    let conflicts: Vec<_> = events
        .into_iter()
        .filter_map(|event| match event.body? {
            Body::DirectoryConflict(conflict) => Some(conflict.version),
            _ => None,
        })
        .collect();
    assert_eq!(conflicts, [2], "it is reported once");
    assert_eq!(devices(&client), members(&[1]));
}

#[test]
fn the_list_already_held_changes_only_when_it_was_last_fetched() {
    let mut client = pinning(ME);
    let list = signed("ada", 2, &[(1, 1)]);
    apply_list(&mut client, "first", &list).unwrap();
    let held = ada(&client);
    let again = ClientCommand::apply_device_list("again", list, None, 9).unwrap();
    let output = client.execute(again).unwrap();
    assert!(output.events.is_empty());
    assert_eq!(ada(&client), held);
    assert_eq!(client.list_refreshed_at_ms(&account("ada")), Some(9));
}

#[test]
fn a_list_survives_a_relaunch_and_still_refuses_older_ones() {
    let mut client = pinning(ME);
    apply_list(&mut client, "v5", &signed("ada", 5, &[(1, 1), (2, 5)])).unwrap();
    let held = ada(&client);

    let mut client = launched(checkpoint(&client), ME);
    assert_eq!(ada(&client), held, "reading needs no pinned key");
    client.pin_directory(pinned());
    assert_eq!(
        refused(&mut client, "v4", &signed("ada", 4, &[(1, 1)])),
        DirectoryError::Older {
            held: 5,
            offered: 4
        }
    );
}

#[test]
fn a_list_adds_no_contact_lifts_no_block_and_sends_nothing() {
    let mut client = pinning(ME);
    client
        .execute(ClientCommand::block_pairwise_contact("block", member(2)).unwrap())
        .unwrap();
    let output = client
        .execute(
            ClientCommand::apply_device_list("v1", signed("ada", 1, &[(1, 1), (2, 1)]), None, 1)
                .unwrap(),
        )
        .unwrap();
    assert!(output.outbound.is_empty() && output.events.is_empty());
    assert!(snapshot(&client).pairwise_contacts.is_empty());
    assert_eq!(
        checkpoint(&client).blocked_pairwise_members,
        [member(2).as_bytes().to_vec()]
    );
}

#[test]
fn a_contact_without_an_account_is_a_person_of_one_device() {
    let (alice, _bob) = chatting();
    let bob = alice
        .person(&pigeon_core::PersonId::Device(member(2)))
        .unwrap()
        .expect("a contact");
    assert_eq!(bob.effective_devices(), members(&[2]));
    assert!(bob.speaks_through(&member(2)) && !bob.speaks_through(&member(3)));
    assert!(bob.list().is_none() && bob.account().is_none());
    let stranger = pigeon_core::PersonId::Device(member(9));
    assert_eq!(alice.person(&stranger).unwrap(), None);
}

#[test]
fn an_older_device_rejects_a_newer_one_and_never_the_reverse() {
    let client = as_ada(1, &[(1, &[(1, 1)]), (2, &[(1, 1), (2, 2)])]);
    let mut person = ada(&client);
    person.reject(member(2), member(1)).unwrap();
    assert_eq!(person.effective_devices(), members(&[1]));
    assert!(!person.speaks_through(&member(2)));

    let client = as_ada(2, &[(1, &[(1, 1)]), (2, &[(1, 1), (2, 2)])]);
    let mut person = ada(&client);
    assert_eq!(
        person.reject(member(1), member(2)),
        Err(DirectoryError::RejectionRefused)
    );
    assert_eq!(person.effective_devices(), members(&[1, 2]));
}

#[test]
fn a_device_the_directory_backdates_is_still_newer_than_those_already_seen() {
    let client = as_ada(9, &[(3, &[(1, 3)]), (4, &[(1, 3), (9, 1)])]);
    let mut person = ada(&client);
    assert!(person.speaks_through(&member(9)));
    assert_eq!(
        person.reject(member(1), member(9)),
        Err(DirectoryError::RejectionRefused)
    );
}

#[test]
fn a_device_dropped_and_listed_again_is_as_old_as_it_was() {
    let client = as_ada(1, &[(1, &[(1, 1)]), (2, &[(9, 2)]), (3, &[(1, 3), (9, 2)])]);
    let mut person = ada(&client);
    person.reject(member(9), member(1)).unwrap();
    assert_eq!(person.effective_devices(), members(&[1]));
}

#[test]
fn the_member_a_host_already_vouched_for_is_older_than_any_listed_device() {
    let mut client = pinning(1);
    set_account(&mut client, "ada");
    let list = signed("ada", 6, &[(1, 6), (9, 1)]);
    apply_with_vouched(&mut client, "v6", &list, Some(member(1))).unwrap();
    let mut person = ada(&client);
    person.reject(member(9), member(1)).unwrap();
    assert_eq!(person.effective_devices(), members(&[1]));
}

#[test]
fn devices_added_together_cannot_reject_each_other() {
    let client = as_ada(1, &[(1, &[(1, 1), (2, 1)])]);
    assert_eq!(
        ada(&client).reject(member(2), member(1)),
        Err(DirectoryError::RejectionRefused)
    );
}

#[test]
fn a_device_that_never_named_the_account_cannot_reject_anyone() {
    let client = as_ada(9, &[(1, &[(1, 1)]), (2, &[(1, 1), (2, 2)])]);
    assert_eq!(
        ada(&client).reject(member(2), member(1)),
        Err(DirectoryError::RejectionRefused)
    );
}

/// A client that holds `rejections`, each a rejected device and who said so.
fn holding(client: &Client, rejections: &[(u8, u8)]) -> Client {
    let mut state = checkpoint(client);
    state.persons[0].rejections = rejections
        .iter()
        .map(|(device, by)| wire_proto::DeviceRejection {
            member_id: member(*device).as_bytes().to_vec(),
            rejected_by: member(*by).as_bytes().to_vec(),
        })
        .collect();
    let mut client = launched(state, ME);
    client.pin_directory(pinned());
    client
}

#[test]
fn a_rejection_counts_only_while_its_sender_is_listed() {
    let mut client = pinning(ME);
    apply_list(&mut client, "v2", &signed("ada", 2, &[(1, 1), (2, 2)])).unwrap();
    let mut client = holding(&client, &[(2, 1)]);
    assert_eq!(devices(&client), members(&[1]));

    apply_list(&mut client, "v3", &signed("ada", 3, &[(2, 2)])).unwrap();
    assert_eq!(
        devices(&client),
        members(&[2]),
        "a lost phone cannot keep the new one out"
    );
    apply_list(&mut client, "v4", &signed("ada", 4, &[(1, 1), (2, 2)])).unwrap();
    assert_eq!(
        devices(&client),
        members(&[1]),
        "a directory cannot shed a rejection by dropping its sender for a while"
    );
}

#[test]
fn a_rejected_device_cannot_reject_others() {
    let mut client = pinning(ME);
    let list = signed("ada", 3, &[(1, 1), (9, 2), (3, 3)]);
    apply_list(&mut client, "v3", &list).unwrap();
    assert_eq!(devices(&holding(&client, &[(3, 9)])), members(&[1, 9]));
    assert_eq!(
        devices(&holding(&client, &[(3, 9), (9, 1)])),
        members(&[1, 3])
    );
}

#[test]
fn a_directory_that_lists_new_keys_without_end_cannot_outgrow_or_outlast_the_first_device() {
    let mut client = pinning(ME);
    apply_list(&mut client, "v1", &signed("ada", 1, &[(1, 1)])).unwrap();
    for version in 2..=60_u64 {
        let ghost = 100 + version as u8;
        let list = signed("ada", version, &[(ghost, version)]);
        apply_list(&mut client, &format!("v{version}"), &list).unwrap();
    }
    let seen = &checkpoint(&client).persons[0].seen;
    assert_eq!(seen.len(), 32);
    assert!(
        seen.iter()
            .any(|seen| seen.member_id == member(1).as_bytes() && seen.first_seen == 1)
    );
}

#[test]
fn a_malformed_stored_person_is_corrupt_state() {
    let mut client = pinning(ME);
    apply_list(&mut client, "v1", &signed("ada", 1, &[(1, 1)])).unwrap();
    let mut state = checkpoint(&client);
    state.persons[0].seen[0].member_id.pop();
    let mut store = pigeon_core::MemoryStateStore::default();
    state.generation = 1;
    store.replace(0, common::sealed(&state)).unwrap();
    assert!(matches!(
        PigeonClient::new(store, common::TestIdentity::new(ME)),
        Err(Error::Persistence(_))
    ));
}
