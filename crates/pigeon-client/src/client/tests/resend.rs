// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

const SENT_AT_MS: i64 = 1_700_000_000_000;

/// Every relay takes what `client` has pending and loses it.
fn lose(client: &mut Client) -> Vec<String> {
    for deposit in client.pending_deposits().unwrap() {
        client.deposit_confirmed(&deposit.item_id);
    }
    let mut sent = Vec::new();
    while let Some(event) = client.next_event().unwrap() {
        client.ack(&event.id).unwrap();
        sent.push(event.id);
    }
    sent
}

#[test]
fn a_message_the_relay_lost_arrives_once_when_sent_again() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to_bob = alice.resolve("Bob").unwrap();
    let draft = Draft::from("are you there?");
    let id = alice.send_message(&to_bob, &draft, None, None).unwrap();

    alice
        .resend(&to_bob, &id, &draft, None, SENT_AT_MS)
        .unwrap();
    assert_eq!(
        alice.pending_deposits().unwrap().len(),
        1,
        "the first copy still waits for its relay"
    );
    let first = lose(&mut alice);

    alice
        .resend(&to_bob, &id, &draft, None, SENT_AT_MS)
        .unwrap();
    let again = alice.pending_deposits().unwrap();
    assert_eq!(again.len(), 1);
    bob.receive(&decode(&again[0]));
    let second = lose(&mut alice);
    assert_ne!(
        first, second,
        "a host that skips known ids sees the new one"
    );
    let received = drain(&mut bob);
    assert!(
        matches!(&received[..], [EventBody::Message { message_id, sent_at_ms: SENT_AT_MS, .. }]
            if *message_id == id),
        "{received:?}"
    );

    lose(&mut bob);
    alice
        .resend(&to_bob, &id, &draft, None, SENT_AT_MS)
        .unwrap();
    assert!(drain_copies(&mut alice, &mut bob).is_empty(), "one copy");
    assert!(delivered_to(&deliver(&mut bob, &mut alice), "Bob"));
}

fn drain_copies(from: &mut Client, to: &mut Client) -> Vec<EventBody> {
    let mut bodies = deliver(from, to);
    bodies.retain(|body| matches!(body, EventBody::Message { .. }));
    bodies
}

#[test]
fn an_introduction_can_be_sent_again_but_not_a_second_one() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let to_bob = alice
        .add_contact(&card::share_link(&bob.card().unwrap()), false)
        .unwrap();
    let draft = Draft::from("hello from the pond");
    let id = alice.send_message(&to_bob, &draft, None, None).unwrap();
    alice
        .resend(&to_bob, &id, &draft, None, SENT_AT_MS)
        .unwrap();
    // The KeyPackage and the Welcome cross, and the introduction is lost.
    deliver(&mut alice, &mut bob);
    deliver(&mut bob, &mut alice);
    lose(&mut alice);

    alice
        .resend(&to_bob, &id, &draft, None, SENT_AT_MS)
        .unwrap();
    let bodies = settle(&mut alice, &mut bob);
    assert!(bodies
        .iter()
        .filter_map(message)
        .any(|m| m == ("Alice", "hello from the pond", true)));
    assert!(alice.send_text(&to_bob, "and another").is_err());
}
