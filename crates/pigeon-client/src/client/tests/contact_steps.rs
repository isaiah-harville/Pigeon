// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The directory and the core agree about every contact, however often one
//! is accepted, declined, or blocked, and wherever a crash stopped a change.

use super::*;
use crate::directory::{ContactChange, ContactStep};

const ALICE: &str = "wss://a.relay.example/ws";
const BOB: &str = "wss://b.relay.example/ws";

fn request(from: &mut Client, to: &mut Client, text: &str) {
    let contact = from
        .add_contact(&card::qr_payload(&to.card().unwrap()), false)
        .unwrap();
    from.send_text(&contact, text).unwrap();
    settle(from, to);
}

/// `from` drops `to` and asks again with a fresh KeyPackage.
fn request_again(from: &mut Client, to: &mut Client, text: &str) {
    from.block(&from.resolve(to.name()).unwrap()).unwrap();
    request(from, to, text);
}

fn core_relationship(client: &Client, of: &Client) -> Option<proto::PairwiseRelationship> {
    client
        .snapshot()
        .unwrap()
        .pairwise_contacts
        .iter()
        .find(|state| state.member_id == of.member_id().as_bytes())
        .map(|state| state.relationship())
}

/// Leaves the vault as a crash would between writing `change` down and
/// finishing it, after `core` ran.
fn crash_during(mut client: Client, change: ContactChange, core: impl FnOnce(&mut Client)) {
    client.directory.contact_step = Some(ContactStep {
        id: new_uuid(),
        change,
        from_own_device: false,
    });
    client.save().unwrap();
    core(&mut client);
}

fn chat_works(alice: &mut Client, bob: &mut Client) {
    let to_alice = bob.resolve("alice").unwrap();
    bob.send_text(&to_alice, "from bob").unwrap();
    let to_bob = alice.resolve("bob").unwrap();
    settle(alice, bob);
    alice.send_text(&to_bob, "from alice").unwrap();
    let bodies = settle(alice, bob);
    assert!(
        bodies
            .iter()
            .filter_map(message)
            .any(|m| m == ("Alice", "from alice", false))
    );
}

#[test]
fn a_requester_accepted_again_after_a_block_is_a_usable_contact() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", ALICE);
    let mut bob = client(b_dir.path(), "Bob", BOB);
    request(&mut alice, &mut bob, "hi");
    bob.accept_request(&bob.resolve("alice").unwrap()).unwrap();
    settle(&mut alice, &mut bob);

    bob.block(&bob.resolve("alice").unwrap()).unwrap();
    let entry = bob.blocked()[0].clone();
    bob.unblock(&entry).unwrap();
    request_again(&mut alice, &mut bob, "hi again");
    bob.accept_request(&bob.resolve("alice").unwrap()).unwrap();

    assert_eq!(
        core_relationship(&bob, &alice),
        Some(proto::PairwiseRelationship::Contact)
    );
    settle(&mut alice, &mut bob);
    chat_works(&mut alice, &mut bob);
}

#[test]
fn a_requester_accepted_after_being_declined_is_a_usable_contact() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", ALICE);
    let mut bob = client(b_dir.path(), "Bob", BOB);
    for text in ["one", "two", "three"] {
        if alice.resolve("bob").is_ok() {
            request_again(&mut alice, &mut bob, text);
        } else {
            request(&mut alice, &mut bob, text);
        }
        bob.decline_request(&bob.resolve("alice").unwrap()).unwrap();
        assert_eq!(core_relationship(&bob, &alice), None);
    }
    request_again(&mut alice, &mut bob, "four");
    bob.accept_request(&bob.resolve("alice").unwrap()).unwrap();
    settle(&mut alice, &mut bob);
    chat_works(&mut alice, &mut bob);
}

#[test]
fn adding_someone_whose_key_package_came_first_opens_the_chat() {
    for (in_person, trust) in [
        (true, TrustLevel::VerifiedInPerson),
        (false, TrustLevel::Unverified),
    ] {
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut alice = client(a_dir.path(), "Alice", ALICE);
        let mut bob = client(b_dir.path(), "Bob", BOB);
        alice
            .add_contact(&card::qr_payload(&bob.card().unwrap()), in_person)
            .unwrap();
        carry(&mut alice, &mut bob);
        assert_eq!(
            core_relationship(&bob, &alice),
            Some(proto::PairwiseRelationship::IncomingRequest)
        );

        let added = bob
            .add_contact(&card::qr_payload(&alice.card().unwrap()), in_person)
            .unwrap();
        assert_eq!(added.relationship, Relationship::Contact);
        assert_eq!(added.trust, trust);
        assert_eq!(
            core_relationship(&bob, &alice),
            Some(proto::PairwiseRelationship::Contact)
        );
        settle(&mut alice, &mut bob);
        chat_works(&mut alice, &mut bob);
    }
}

#[test]
fn reopening_a_vault_where_the_core_missed_an_acceptance_lets_the_user_accept_again() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", ALICE);
    let mut bob = client(b_dir.path(), "Bob", BOB);
    request(&mut alice, &mut bob, "hi");
    let member = hex::encode(alice.member_id().as_bytes());
    bob.directory.find_mut(&member).unwrap().relationship = Relationship::Contact;
    bob.save().unwrap();
    drop(bob);

    let mut bob = reopen(b_dir.path());
    let waiting = bob.resolve("alice").unwrap();
    assert_eq!(waiting.relationship, Relationship::IncomingRequest);
    bob.accept_request(&waiting).unwrap();
    settle(&mut alice, &mut bob);
    chat_works(&mut alice, &mut bob);
}

#[test]
fn an_acceptance_a_crash_interrupted_reaches_the_requester_once() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", ALICE);
    let mut bob = client(b_dir.path(), "Bob", BOB);
    request(&mut alice, &mut bob, "hi");
    let member_id = bob.resolve("alice").unwrap().member_id;
    crash_during(
        bob,
        ContactChange::Accept {
            member_id,
            quiet: false,
        },
        |bob| {
            let step = bob.directory.contact_step.clone().unwrap();
            bob.apply_contact_step(&step).unwrap();
        },
    );

    let mut bob = reopen(b_dir.path());
    assert_eq!(
        bob.resolve("alice").unwrap().relationship,
        Relationship::Contact
    );
    let bodies = settle(&mut bob, &mut alice);
    let accepted = bodies
        .iter()
        .filter(|body| matches!(body, EventBody::Accepted { .. }))
        .count();
    assert_eq!(accepted, 1);
    chat_works(&mut alice, &mut bob);
}

#[test]
fn a_block_a_crash_interrupted_is_finished_when_the_client_reopens() {
    for core_ran in [false, true] {
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
        send_unread(&mut alice, &mut bob, "unread");
        let contact = bob.resolve("alice").unwrap();
        let change = ContactChange::Block {
            member_id: contact.member_id.clone(),
            name: contact.name.clone(),
            account: None,
        };
        crash_during(bob, change, |bob| {
            if core_ran {
                let step = bob.directory.contact_step.clone().unwrap();
                bob.apply_contact_step(&step).unwrap();
            }
        });

        let mut bob = reopen(b_dir.path());
        assert!(bob.is_blocked(&contact.member_id));
        assert!(bob.resolve("alice").is_err());
        assert_eq!(core_relationship(&bob, &alice), None);
        assert!(bob.next_event().unwrap().is_none());
    }
}

#[test]
fn a_contact_whose_addition_a_crash_interrupted_still_delivers_messages() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", ALICE);
    let mut bob = client(b_dir.path(), "Bob", BOB);
    let scanned = card::verify(&alice.card().unwrap()).unwrap();
    let contact = Contact {
        member_id: hex::encode(scanned.member_id.as_bytes()),
        name: scanned.name,
        relays: scanned.relay_urls,
        relationship: Relationship::Contact,
        trust: TrustLevel::VerifiedInPerson,
        preferred_relay: None,
        account: None,
    };
    let change = ContactChange::Add {
        contact,
        card: scanned.encoded,
    };
    crash_during(bob, change, |bob| {
        let step = bob.directory.contact_step.clone().unwrap();
        bob.apply_contact_step(&step).unwrap();
    });

    bob = reopen(b_dir.path());
    alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut bob);
    assert_eq!(
        bob.resolve("alice").unwrap().trust,
        TrustLevel::VerifiedInPerson
    );
    chat_works(&mut alice, &mut bob);
}

fn vouch(client: &mut Client, of: &Client, account: &str) -> Contact {
    let attestation = Attestation::new(&of.card().unwrap(), "Swings", account).unwrap();
    client.add_vouched_contact(&attestation).unwrap()
}

/// Applies `from`'s frames on `to`, whose host has not drained.
fn carry(from: &mut Client, to: &mut Client) {
    for deposit in from.pending_deposits().unwrap() {
        to.receive(&decode(&deposit));
        from.deposit_confirmed(&deposit.item_id);
    }
}

#[test]
fn accounts_that_vouch_for_each_other_can_chat_in_every_arrival_order() {
    for order in [
        "alice's key package first",
        "both at once",
        "one after the other",
    ] {
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut alice = client(a_dir.path(), "Alice", ALICE);
        let mut bob = client(b_dir.path(), "Bob", BOB);
        vouch(&mut alice, &bob, "bob");
        match order {
            "alice's key package first" => carry(&mut alice, &mut bob),
            "one after the other" => {
                settle(&mut alice, &mut bob);
            }
            _ => {}
        }
        let added = vouch(&mut bob, &alice, "alice");
        assert_eq!(added.relationship, Relationship::Contact, "{order}");
        assert_eq!(
            core_relationship(&bob, &alice),
            Some(proto::PairwiseRelationship::Contact),
            "{order}"
        );
        settle(&mut alice, &mut bob);
        chat_works(&mut alice, &mut bob);
    }
}
