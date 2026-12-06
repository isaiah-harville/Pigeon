// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

/// `from` adds `to`'s card without meeting them and sends `text` as a
/// message request; every resulting frame is carried both ways.
fn request(from: &mut Client, to: &mut Client, text: &str) -> Vec<EventBody> {
    let contact = from
        .add_contact(&card::qr_payload(&to.card().unwrap()), false)
        .unwrap();
    from.send_text(&contact, text).unwrap();
    settle(from, to)
}

/// `from` drops `to` and adds their card again, so `from`'s next KeyPackage
/// is a fresh one, as when a blocked sender tries to reach someone anew.
fn readd(from: &mut Client, to: &Client, text: &str) {
    let contact = from.resolve(to.name()).unwrap();
    from.block(&contact).unwrap();
    let contact = from
        .add_contact(&card::qr_payload(&to.card().unwrap()), false)
        .unwrap();
    from.send_text(&contact, text).unwrap();
}

/// Carries `from`'s pending frames to `to` without letting `to` drain.
fn deliver_unread(from: &mut Client, to: &mut Client) {
    for deposit in from.pending_deposits().unwrap() {
        assert!(matches!(to.receive(&decode(&deposit)), Received::Applied));
        from.deposit_confirmed(&deposit.item_id);
    }
}

fn has_core_contact(client: &Client, member: &MemberId) -> bool {
    client
        .snapshot()
        .unwrap()
        .pairwise_contacts
        .iter()
        .any(|state| state.member_id == member.as_bytes())
}

fn requests(client: &Client) -> Vec<String> {
    client
        .requests()
        .map(|contact| contact.name.clone())
        .collect()
}

fn blocked(client: &Client) -> Vec<String> {
    client
        .blocked()
        .iter()
        .map(|entry| entry.name.clone())
        .collect()
}

fn has_message(bodies: &[EventBody], expected: (&str, &str, bool)) -> bool {
    bodies.iter().filter_map(message).any(|m| m == expected)
}

#[test]
fn an_incoming_request_is_listed_until_it_is_accepted() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");

    let bodies = request(&mut alice, &mut bob, "hi bob");
    assert!(has_message(&bodies, ("Alice", "hi bob", true)));
    assert_eq!(requests(&bob), ["Alice"]);
    assert!(
        requests(&alice).is_empty(),
        "an outgoing request is not listed"
    );

    bob.accept_request(&bob.resolve("alice").unwrap()).unwrap();
    assert!(requests(&bob).is_empty());
    let again = bob.accept_request(&bob.resolve("alice").unwrap());
    assert!(matches!(again, Err(ClientError::NotAllowed(_))));
}

#[test]
fn a_declined_request_is_forgotten_with_its_unacknowledged_events() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let contact = alice
        .add_contact(&card::qr_payload(&bob.card().unwrap()), false)
        .unwrap();
    alice.send_text(&contact, "hi bob").unwrap();
    deliver(&mut alice, &mut bob);
    deliver(&mut bob, &mut alice);
    deliver_unread(&mut alice, &mut bob);
    let pending = bob.next_event().unwrap().expect("the request event");
    assert_eq!(requests(&bob), ["Alice"]);

    bob.decline_request(&bob.resolve("alice").unwrap()).unwrap();
    assert!(requests(&bob).is_empty());
    assert!(bob.resolve("alice").is_err());
    assert!(bob.blocked().is_empty(), "declining is not blocking");
    assert!(!has_core_contact(&bob, &alice.member_id()));
    assert!(bob.next_event().unwrap().is_none());
    bob.ack(&pending.id).unwrap();
    drop(bob);
    assert!(reopen(b_dir.path()).resolve("alice").is_err());
}

#[test]
fn a_blocked_members_key_package_opens_no_chat_and_other_delivery_continues() {
    let dirs: Vec<_> = (0..3).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut mallory = client(dirs[0].path(), "Mallory", "wss://m.relay.example/ws");
    let mut bob = client(dirs[1].path(), "Bob", "wss://b.relay.example/ws");
    let mut carol = client(dirs[2].path(), "Carol", "wss://c.relay.example/ws");
    request(&mut mallory, &mut bob, "hi");

    bob.block(&bob.resolve("mallory").unwrap()).unwrap();
    assert!(bob.resolve("mallory").is_err());
    assert!(requests(&bob).is_empty());
    assert_eq!(blocked(&bob), ["Mallory"]);
    assert!(!has_core_contact(&bob, &mallory.member_id()));

    readd(&mut mallory, &bob, "after the block");
    let key_package = mallory.pending_deposits().unwrap();
    assert_eq!(key_package.len(), 1, "a fresh KeyPackage");
    let received = bob.receive(&decode(&key_package[0]));
    assert_eq!(received.disposition(), Disposition::Consumed);
    assert!(bob.next_event().unwrap().is_none());
    assert!(
        bob.pending_deposits().unwrap().is_empty(),
        "no Welcome goes back"
    );
    assert!(!has_core_contact(&bob, &mallory.member_id()));

    let bodies = request(&mut carol, &mut bob, "hello");
    assert!(has_message(&bodies, ("Carol", "hello", true)));
    drop(bob);
    assert_eq!(blocked(&reopen(dirs[1].path())), ["Mallory"]);
}

#[test]
fn blocking_drops_the_members_unacknowledged_events_and_their_later_frames() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    send_unread(&mut alice, &mut bob, "unread");
    let pending = bob.next_event().unwrap().expect("alice's message");
    let alice_contact = bob.resolve("alice").unwrap();

    bob.block(&alice_contact).unwrap();
    assert!(bob.next_event().unwrap().is_none());
    bob.ack(&pending.id).unwrap();
    bob.block(&alice_contact).unwrap();
    assert_eq!(blocked(&bob), ["Alice"], "blocking twice is a no-op");

    let contact = alice.resolve("bob").unwrap();
    alice.send_text(&contact, "after the block").unwrap();
    for deposit in alice.pending_deposits().unwrap() {
        let received = bob.receive(&decode(&deposit));
        assert_eq!(received.disposition(), Disposition::Consumed);
    }
    assert!(bob.next_event().unwrap().is_none());
}

#[test]
fn unblock_followed_by_a_fresh_key_package_opens_a_chat() {
    let (m_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut mallory = client(m_dir.path(), "Mallory", "wss://m.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    request(&mut mallory, &mut bob, "hi");
    bob.block(&bob.resolve("mallory").unwrap()).unwrap();

    let mallory_id = hex::encode(mallory.member_id().as_bytes());
    assert!(bob.is_blocked(&mallory_id));
    assert!(!bob.is_blocked(&hex::encode(bob.member_id().as_bytes())));

    let entry = bob.blocked()[0].clone();
    bob.unblock(&entry).unwrap();
    assert!(bob.blocked().is_empty());
    assert!(!bob.is_blocked(&mallory_id));
    readd(&mut mallory, &bob, "hello again");
    let bodies = settle(&mut mallory, &mut bob);
    assert!(has_message(&bodies, ("Mallory", "hello again", true)));
    assert_eq!(requests(&bob), ["Mallory"]);
}

#[test]
fn adding_a_blocked_members_card_unblocks_them_and_the_chat_opens() {
    let (m_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut mallory = client(m_dir.path(), "Mallory", "wss://m.relay.example/ws");
    let mut bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    request(&mut mallory, &mut bob, "hi");
    bob.block(&bob.resolve("mallory").unwrap()).unwrap();

    let contact = bob
        .add_contact(&card::qr_payload(&mallory.card().unwrap()), true)
        .unwrap();
    assert!(bob.blocked().is_empty());
    settle(&mut bob, &mut mallory);
    bob.send_text(&contact, "you are back").unwrap();
    let bodies = settle(&mut bob, &mut mallory);
    assert!(has_message(&bodies, ("Bob", "you are back", false)));
    let bob_contact = mallory.resolve("bob").unwrap();
    mallory.send_text(&bob_contact, "thanks").unwrap();
    let bodies = settle(&mut mallory, &mut bob);
    assert!(has_message(&bodies, ("Mallory", "thanks", false)));
}

#[test]
fn the_request_cap_refuses_a_stranger_with_a_typed_error_until_one_is_declined() {
    let bob_dir = tempfile::tempdir().unwrap();
    let mut bob = client(bob_dir.path(), "Bob", "wss://b.relay.example/ws");
    let dirs: Vec<_> = (0..52).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut strangers: Vec<_> = dirs
        .iter()
        .enumerate()
        .map(|(n, dir)| client(dir.path(), &format!("S{n}"), "wss://s.relay.example/ws"))
        .collect();
    request(&mut strangers[0], &mut bob, "hi");
    // The core admits a requester when their KeyPackage arrives; the rest of
    // the exchange is not needed to fill the cap.
    let key_package_from = |stranger: &mut Client, bob: &Client| {
        stranger
            .add_contact(&card::qr_payload(&bob.card().unwrap()), false)
            .unwrap();
        let deposits = stranger.pending_deposits().unwrap();
        assert_eq!(deposits.len(), 1);
        decode(&deposits[0])
    };
    for stranger in &mut strangers[1..50] {
        let frame = key_package_from(stranger, &bob);
        assert!(matches!(bob.receive(&frame), Received::Applied));
    }

    let frame = key_package_from(&mut strangers[50], &bob);
    let received = bob.receive(&frame);
    assert_eq!(received.disposition(), Disposition::Consumed);
    let Received::Refused(error @ ClientError::RequestsFull) = received else {
        panic!("expected RequestsFull, got {received:?}");
    };
    assert!(error.to_string().contains("too many requests are waiting"));
    assert!(!has_core_contact(&bob, &strangers[50].member_id()));

    bob.decline_request(&bob.resolve("S0").unwrap()).unwrap();
    let frame = key_package_from(&mut strangers[51], &bob);
    assert!(matches!(bob.receive(&frame), Received::Applied));
    assert!(has_core_contact(&bob, &strangers[51].member_id()));
}
