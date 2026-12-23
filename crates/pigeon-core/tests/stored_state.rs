// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! State an earlier version wrote still opens. `data/` holds what commit
//! 53853158 stored for Alice and Bob. To replace it, check out the version to
//! hold on to, add this file, and run it with `--ignored`.

mod common;

use common::chat::*;
use common::directory::*;
use common::{checkpoint, snapshot};
use pigeon_core::{ClientCommand, wire_proto};
use prost::Message;

const ALICE: &[u8] = include_bytes!("data/alice.checkpoint");
const BOB: &[u8] = include_bytes!("data/bob.checkpoint");

fn opened(bytes: &[u8], seed: u8) -> Client {
    launched(wire_proto::ClientCheckpoint::decode(bytes).unwrap(), seed)
}

#[test]
fn a_chat_an_earlier_version_stored_goes_on_both_ways() {
    let (mut alice, mut bob) = (opened(ALICE, 1), opened(BOB, 2));

    let kept = &snapshot(&alice).pending_outbound[0];
    assert_eq!(kept.item_id, "kept");
    let received = apply(&mut bob, "in", &kept.payload).unwrap();
    assert_eq!(received_texts(&received), ["on its way"]);
    assert_chat_works(&mut alice, &mut bob, "after");
}

#[test]
fn what_an_earlier_version_queued_for_a_chat_goes_out_when_it_opens() {
    let mut alice = opened(ALICE, 1);
    let mut carol = client(3);
    let mut texts = Vec::new();
    let mut to_alice = envelopes(&register(
        &mut carol,
        "carol-adds-alice",
        card(&alice, "Alice"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    for round in 0..3 {
        let to_carol = pump(&mut alice, &format!("alice-{round}"), &to_alice);
        to_alice.clear();
        for (index, bytes) in to_carol.iter().enumerate() {
            let output = apply(&mut carol, &format!("carol-{round}-{index}"), bytes).unwrap();
            texts.extend(received_texts(&output));
            to_alice.extend(envelopes(&output));
        }
    }
    assert_eq!(texts, ["first", "second"]);
}

#[test]
fn a_person_an_earlier_version_stored_keeps_their_devices() {
    let mut alice = opened(ALICE, 1);
    let bob = |alice: &Client| {
        let person = alice.person(&account("bob").person_id()).unwrap().unwrap();
        (
            person.effective_devices(),
            person.speaks_through(&member(2)),
        )
    };
    let mut both = vec![member(2), member(7)];
    both.sort();
    assert_eq!(bob(&alice), (both, true));
    alice.pin_directory(pinned());

    let next = signed("bob", 2, &[(2, 1)]);
    let apply = ClientCommand::apply_device_list("v2", next, None, 5).unwrap();
    alice.execute(apply).unwrap();

    assert_eq!(bob(&alice), (vec![member(2)], true));
}

#[test]
#[ignore = "writes the state the other tests read"]
fn write_state() {
    let (mut alice, mut bob) = chatting();
    alice.pin_directory(pinned());
    bob.pin_directory(pinned());
    let run = |client: &mut Client, command: ClientCommand| client.execute(command).unwrap();
    run(
        &mut bob,
        ClientCommand::set_own_account("own", "bob").unwrap(),
    );
    let hello = envelopes(&text(&mut bob, "hello", member(1), "hello")).remove(0);
    apply(&mut alice, "hello", &hello).unwrap();
    run(
        &mut alice,
        ClientCommand::apply_device_list("v1", signed("bob", 1, &[(2, 1), (7, 1)]), None, 1)
            .unwrap(),
    );
    common::fixtures::acknowledge_all(&mut alice, "alice-ack");
    common::fixtures::acknowledge_all(&mut bob, "bob-ack");
    text(&mut alice, "kept", member(2), "on its way");
    register(
        &mut alice,
        "alice-adds-carol",
        card(&client(3), "Carol"),
        wire_proto::PairwiseRelationship::Contact,
    );
    text(&mut alice, "first", member(3), "first");
    text(&mut alice, "second", member(3), "second");
    for (name, client) in [("alice", &alice), ("bob", &bob)] {
        let path = format!(
            "{}/tests/data/{name}.checkpoint",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::write(path, checkpoint(client).encode_to_vec()).unwrap();
    }
}
