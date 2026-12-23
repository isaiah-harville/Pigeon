// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The header a 1:1 payload carries: a device joins a person only when the
//! list names it and it names the account itself (ADR 0018).

mod common;

use common::chat::*;
use common::checkpoint;
use common::directory::*;
use pigeon_core::{ClientCommand, ClientOutput, DirectoryError, Error, Person, wire_proto};
use prost::Message;

const ALICE: u8 = 1;
const BOB: u8 = 2;

fn set_account(client: &mut Client, name: &str) -> Result<ClientOutput, Error> {
    client.pin_directory(pinned());
    client.execute(ClientCommand::set_own_account(format!("account-{name}"), name).unwrap())
}

fn apply_list(client: &mut Client, id: &str, signed: Vec<u8>) {
    client.pin_directory(pinned());
    client
        .execute(ClientCommand::apply_device_list(id, signed, None, 1).unwrap())
        .unwrap();
}

fn person(client: &Client, name: &str) -> Person {
    client.person(&account(name).person_id()).unwrap().unwrap()
}

fn say(from: &mut Client, id: &str, to: &mut Client, to_seed: u8) -> Result<Vec<String>, Error> {
    let sent = envelopes(&text(from, id, member(to_seed), id)).remove(0);
    apply(to, &format!("in-{id}"), &sent).map(|output| received_texts(&output))
}

/// The account `client`'s contact last named as its own.
fn claim(client: &Client) -> Option<String> {
    let contact = &checkpoint(client).pairwise_contacts[0];
    contact
        .claimed_account
        .as_ref()
        .map(|name| name.account.clone())
}

#[test]
fn a_listed_device_joins_the_person_once_it_names_the_account() {
    let (mut alice, mut bob) = chatting();
    apply_list(&mut alice, "bob-v1", signed("bob", 1, &[(BOB, 1)]));
    say(&mut bob, "before", &mut alice, ALICE).unwrap();
    assert!(!person(&alice, "bob").speaks_through(&member(BOB)));

    set_account(&mut bob, "bob").unwrap();
    assert_eq!(
        say(&mut bob, "after", &mut alice, ALICE).unwrap(),
        ["after"]
    );

    assert!(person(&alice, "bob").speaks_through(&member(BOB)));
}

#[test]
fn a_device_someone_lists_under_their_own_account_does_not_join_it() {
    let (mut alice, mut bob) = chatting();
    set_account(&mut bob, "bob").unwrap();
    say(&mut bob, "hello", &mut alice, ALICE).unwrap();

    apply_list(&mut alice, "mallory-v1", signed("mallory", 1, &[(BOB, 1)]));

    assert!(!person(&alice, "mallory").speaks_through(&member(BOB)));
}

#[test]
fn a_device_that_names_an_account_whose_list_leaves_it_out_does_not_join_it() {
    let (mut alice, mut mallory) = chatting();
    set_account(&mut mallory, "ada").unwrap();
    say(&mut mallory, "I am Ada", &mut alice, ALICE).unwrap();
    assert_eq!(claim(&alice).as_deref(), Some("ada"));

    apply_list(&mut alice, "ada-v1", signed("ada", 1, &[(7, 1)]));

    let ada = person(&alice, "ada");
    assert!(!ada.speaks_through(&member(BOB)));
    assert_eq!(ada.effective_devices(), [member(7)]);
}

#[test]
fn a_removed_device_stops_speaking_for_the_person() {
    let (mut alice, mut bob) = chatting();
    set_account(&mut bob, "bob").unwrap();
    say(&mut bob, "hello", &mut alice, ALICE).unwrap();
    apply_list(&mut alice, "v1", signed("bob", 1, &[(BOB, 1)]));
    assert!(person(&alice, "bob").speaks_through(&member(BOB)));

    apply_list(&mut alice, "v2", signed("bob", 2, &[(7, 2)]));

    assert!(!person(&alice, "bob").speaks_through(&member(BOB)));
}

#[test]
fn a_payload_for_another_account_is_refused_and_later_ones_still_open() {
    let (mut alice, mut bob) = chatting();
    set_account(&mut alice, "alice").unwrap();
    set_account(&mut bob, "bob").unwrap();
    say(&mut bob, "hello", &mut alice, ALICE).unwrap();
    // Alice believes the device is Mallory's, as a list that names it would say.
    let mut state = checkpoint(&alice);
    let claimed = state.pairwise_contacts[0].claimed_account.as_mut().unwrap();
    claimed.account = "mallory".into();
    let mut misled = launched(state, ALICE);

    let refused = say(&mut misled, "for Mallory", &mut bob, BOB);
    assert!(
        matches!(refused, Err(Error::InvalidSignature)),
        "{refused:?}"
    );

    say(&mut bob, "it is Bob", &mut misled, ALICE).unwrap();
    assert_eq!(
        say(&mut misled, "for Bob", &mut bob, BOB).unwrap(),
        ["for Bob"]
    );
}

#[test]
fn a_list_that_puts_a_contact_under_another_account_does_not_misaddress_messages() {
    let (mut alice, mut bob) = chatting();
    set_account(&mut alice, "alice").unwrap();
    set_account(&mut bob, "bob").unwrap();
    apply_list(&mut alice, "v1", signed("mallory", 1, &[(BOB, 1)]));

    assert_eq!(say(&mut alice, "one", &mut bob, BOB).unwrap(), ["one"]);
    say(&mut bob, "hello", &mut alice, ALICE).unwrap();
    assert_eq!(say(&mut alice, "two", &mut bob, BOB).unwrap(), ["two"]);
}

#[test]
fn a_device_without_an_account_takes_messages_for_any() {
    let (mut alice, mut bob) = chatting();
    set_account(&mut alice, "alice").unwrap();
    assert_eq!(say(&mut alice, "hi", &mut bob, BOB).unwrap(), ["hi"]);
    assert_eq!(claim(&bob).as_deref(), Some("alice"));
}

/// The payload `from` sends, as `to` keeps it while the sender is a request.
fn payload(from: &mut Client, to: &Client, to_seed: u8) -> wire_proto::PairwisePayload {
    let mut state = checkpoint(to);
    state.pairwise_contacts[0].relationship =
        wire_proto::PairwiseRelationship::IncomingRequest as i32;
    let mut to = launched(state, to_seed);
    assert!(say(from, "kept", &mut to, to_seed).unwrap().is_empty());
    let held = &checkpoint(&to).pairwise_contacts[0].held_payloads;
    wire_proto::PairwisePayload::decode(held[0].as_slice()).unwrap()
}

#[test]
fn a_header_names_both_accounts_and_the_newest_lists_held() {
    let (mut alice, mut bob) = chatting();
    set_account(&mut alice, "alice").unwrap();
    set_account(&mut bob, "bob").unwrap();
    say(&mut bob, "hello", &mut alice, ALICE).unwrap();
    apply_list(&mut alice, "alice-v4", signed("alice", 4, &[(ALICE, 1)]));
    apply_list(&mut alice, "bob-v2", signed("bob", 2, &[(BOB, 1)]));
    let stamp = |client: &Client, name| {
        let person = person(client, name);
        let held = person.list().unwrap();
        Some(wire_proto::ListStamp {
            version: held.list().version(),
            digest: held.digest().to_vec(),
        })
    };
    let expected = wire_proto::PersonHeader {
        sender: checkpoint(&alice).own_account,
        recipient: checkpoint(&bob).own_account,
        sender_list: stamp(&alice, "alice"),
        recipient_list: stamp(&alice, "bob"),
        conversation_id: String::new(),
    };

    assert_eq!(payload(&mut alice, &bob, BOB).person, Some(expected));
}

#[test]
fn a_client_without_an_account_sends_what_released_clients_send() {
    let (mut alice, bob) = chatting();
    assert_eq!(payload(&mut alice, &bob, BOB).person, None);
}

#[test]
fn an_account_is_set_once_and_only_for_a_pinned_directory() {
    let mut unpinned = client(5);
    let command = ClientCommand::set_own_account("early", "ada").unwrap();
    assert!(matches!(
        unpinned.execute(command),
        Err(Error::Directory(DirectoryError::NotPinned))
    ));

    let mut ada = client(5);
    set_account(&mut ada, "ada").unwrap();
    let again = ClientCommand::set_own_account("again", "ada").unwrap();
    ada.execute(again).unwrap();
    assert!(matches!(
        set_account(&mut ada, "bob"),
        Err(Error::Directory(DirectoryError::AccountAlreadySet))
    ));
    let mut relaunched = launched(checkpoint(&ada), 5);
    assert_eq!(relaunched.own_account().unwrap(), Some(account("ada")));
    assert!(set_account(&mut relaunched, "carol").is_err());
}

#[test]
fn a_checkpoint_from_before_device_lists_opens() {
    let (alice, _bob) = chatting();
    let state = checkpoint(&alice);
    assert_eq!(state.own_account, None);
    assert_eq!(state.persons, Vec::<wire_proto::StoredPerson>::new());
    assert_eq!(launched(state, ALICE).own_account().unwrap(), None);
}
