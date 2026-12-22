//! 1:1 chats as two-member MLS groups: first contact, replies, crossing
//! requests, ordering, and the cards that start them (ADR 0004).

mod common;

use common::chat::*;
use pigeon_core::{ClientCommand, ContactCard, Error, wire_proto};
use prost::Message;

#[test]
fn first_contact_sends_a_key_package_and_delivers_the_request_after_the_welcome() {
    let mut alice = client(1);
    let mut bob = client(2);
    let added = register(
        &mut alice,
        "alice-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::OutgoingRequest,
    );
    let key_package = envelopes(&added);
    assert_eq!(key_package.len(), 1);
    assert!(is_key_package(&key_package[0]));
    let request = alice
        .execute(
            ClientCommand::send_direct_message_request(
                "hello",
                member(2),
                "hi Bob",
                1,
                card(&alice, "Alice"),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(
        envelopes(&request).is_empty(),
        "queued until the chat exists"
    );

    let welcome = pump(&mut bob, "bob-in", &key_package);
    assert_eq!(welcome.len(), 1);
    assert!(is_welcome(&welcome[0]));
    let requester = contact(&bob, member(1));
    assert_eq!(
        requester.relationship,
        wire_proto::PairwiseRelationship::IncomingRequest as i32
    );
    assert!(requester.established && !requester.introduction_received);

    let released = pump(&mut alice, "alice-in", &welcome);
    assert_eq!(released.len(), 1, "the queued request goes out on the chat");
    assert!(contact(&alice, member(2)).established);
    assert_eq!(
        contact(&alice, member(2)).identity,
        common::TestIdentity::new(2).root_public().to_vec(),
        "the Welcome taught Alice Bob's root key"
    );

    let delivered = apply(&mut bob, "bob-reads", &released[0]).unwrap();
    assert_eq!(received_texts(&delivered), ["hi Bob"]);
    let event = wire_proto::AppEvent::decode(delivered.events[0].encode().as_slice()).unwrap();
    let Some(wire_proto::app_event::Body::DirectApplicationReceived(received)) = event.body else {
        panic!("expected a direct application");
    };
    assert_eq!(received.sender_member_id, member(1).as_bytes());
    assert_eq!(
        ContactCard::decode(&received.sender_contact_card)
            .unwrap()
            .name(),
        "Alice"
    );
    assert!(contact(&bob, member(1)).introduction_received);

    let second =
        alice.execute(ClientCommand::send_direct_text("again", member(2), "?", "", 2).unwrap());
    assert!(matches!(second, Err(Error::InvalidSignature)));
}

#[test]
fn accepting_a_request_lets_both_sides_message() {
    let mut alice = client(1);
    let mut bob = client(2);
    let key_package = envelopes(&register(
        &mut alice,
        "alice-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::OutgoingRequest,
    ));
    alice
        .execute(
            ClientCommand::send_direct_message_request(
                "hello",
                member(2),
                "hi",
                1,
                card(&alice, "A"),
            )
            .unwrap(),
        )
        .unwrap();
    let welcome = pump(&mut bob, "bob-in", &key_package);
    let request = pump(&mut alice, "alice-in", &welcome);
    pump(&mut bob, "bob-reads", &request);

    bob.execute(
        ClientCommand::set_pairwise_relationship(
            "bob-accepts",
            member(1),
            wire_proto::PairwiseRelationship::Contact,
        )
        .unwrap(),
    )
    .unwrap();
    let accepted = bob
        .execute(ClientCommand::send_direct_contact_acceptance("acceptance", member(1)).unwrap())
        .unwrap();
    pump(&mut alice, "alice-accepted", &envelopes(&accepted));
    assert_eq!(
        contact(&alice, member(2)).relationship,
        wire_proto::PairwiseRelationship::Contact as i32
    );
    assert_chat_works(&mut alice, &mut bob, "after-acceptance");
}

#[test]
fn a_reply_acknowledgement_clears_the_pending_message() {
    let (mut alice, mut bob) = chatting();
    let sent = text(&mut alice, "message-1", member(2), "hello");
    assert_eq!(common::snapshot(&alice).pending_outbound.len(), 1);
    pump(&mut bob, "bob-reads", &envelopes(&sent));
    let ack = bob
        .execute(
            ClientCommand::send_direct_acknowledgement("ack-1", member(1), "message-1").unwrap(),
        )
        .unwrap();
    pump(&mut alice, "alice-reads-ack", &envelopes(&ack));
    assert!(common::snapshot(&alice).pending_outbound.is_empty());
}

#[test]
fn crossing_key_packages_converge_on_the_chat_the_lower_member_id_creates() {
    let mut alice = client(1);
    let mut bob = client(2);
    let to_bob = envelopes(&register(
        &mut alice,
        "alice-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let to_alice = envelopes(&register(
        &mut bob,
        "bob-adds-alice",
        card(&alice, "Alice"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let from_bob = pump(&mut bob, "bob-in", &to_bob);
    let from_alice = pump(&mut alice, "alice-in", &to_alice);
    let alice_is_lower = member(1) < member(2);
    let (welcome, again) = if alice_is_lower {
        (&from_alice, &from_bob)
    } else {
        (&from_bob, &from_alice)
    };
    assert!(welcome.len() == 1 && is_welcome(&welcome[0]));
    assert!(
        again.len() == 1 && is_key_package(&again[0]),
        "the higher side sends its outstanding KeyPackage again"
    );
    assert_eq!(again, if alice_is_lower { &to_alice } else { &to_bob });

    let (lower, higher) = if alice_is_lower {
        (&mut alice, &mut bob)
    } else {
        (&mut bob, &mut alice)
    };
    pump(higher, "higher-welcome", welcome);
    let chat = chat_id(lower, member(if alice_is_lower { 2 } else { 1 }));
    let ignored = apply(lower, "lower-again", &again[0]).unwrap();
    assert!(
        envelopes(&ignored).is_empty(),
        "the lower side already used that KeyPackage and ignores the copy"
    );
    let refused = apply(lower, "lower-again-reencoded", &replayed(&again[0]));
    assert!(matches!(refused, Err(Error::InvalidSignature)));
    assert_eq!(
        chat_id(lower, member(if alice_is_lower { 2 } else { 1 })),
        chat
    );
    assert_eq!(chat_id(&alice, member(2)), chat_id(&bob, member(1)));
    assert_chat_works(&mut alice, &mut bob, "after-glare");
}

#[test]
fn a_crossing_key_package_that_arrives_after_the_welcome_is_refused() {
    let (mut lower, lower_seed, mut higher, higher_seed) = if member(1) < member(2) {
        (client(1), 1, client(2), 2)
    } else {
        (client(2), 2, client(1), 1)
    };
    let to_higher = envelopes(&register(
        &mut lower,
        "lower-adds",
        card(&higher, "H"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let to_lower = envelopes(&register(
        &mut higher,
        "higher-adds",
        card(&lower, "L"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let welcome = pump(&mut lower, "lower-in", &to_lower);
    assert_eq!(welcome.len(), 1);
    pump(&mut higher, "higher-welcome", &welcome);
    let chat = chat_id(&higher, member(lower_seed));

    let late = apply(&mut higher, "higher-late", &to_higher[0]);
    assert!(matches!(late, Err(Error::InvalidSignature)));
    assert_eq!(chat_id(&higher, member(lower_seed)), chat);
    assert_eq!(chat_id(&lower, member(higher_seed)), chat);
}

#[test]
fn messages_decrypt_out_of_order_and_a_duplicate_is_ignored() {
    let (mut alice, mut bob) = chatting();
    let messages: Vec<_> = ["one", "two", "three"]
        .iter()
        .map(|body| envelopes(&text(&mut alice, body, member(2), body)).remove(0))
        .collect();
    for (label, index) in [("third", 2), ("first", 0), ("second", 1)] {
        let read = apply(&mut bob, label, &messages[index]).unwrap();
        assert_eq!(received_texts(&read).len(), 1);
    }
    let duplicate = apply(&mut bob, "duplicate", &messages[0]).unwrap();
    assert!(duplicate.events.is_empty());
}

#[test]
fn an_olm_era_contact_card_is_refused_by_name() {
    let mut alice = client(1);
    let legacy = wire_proto::ContactCard {
        version: 3,
        name: "Bob".into(),
        ..Default::default()
    }
    .encode_to_vec();
    let result =
        alice.execute(ClientCommand::register_pairwise_contact("legacy", legacy, RELAY).unwrap());
    assert!(matches!(result, Err(Error::LegacyContactCard)));
}

#[test]
fn a_key_package_issued_for_someone_else_is_refused() {
    let mut alice = client(1);
    let mut bob = client(2);
    let carol = client(3);
    let for_carol = envelopes(&register(
        &mut alice,
        "alice-adds-carol",
        card(&carol, "Carol"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let forwarded = apply(&mut bob, "bob-gets-carols", &for_carol[0]);
    assert!(matches!(forwarded, Err(Error::InvalidSignature)));
    assert!(common::snapshot(&bob).pairwise_contacts.is_empty());
}

#[test]
fn a_card_fits_a_qr_code_and_the_safety_number_is_shared() {
    let alice = client(1);
    let encoded = card(&alice, "Alice Example");
    assert!(encoded.len() < 600, "{} bytes", encoded.len());
    let parsed = ContactCard::decode(&encoded).unwrap();
    assert_eq!(parsed.member_id(), member(1));
    assert_eq!(
        parsed.mailbox_address(),
        pigeon_core::mailbox_address(&common::TestIdentity::new(1).root_public())
    );
    assert_eq!(
        pigeon_core::safety_number(&member(1), &member(2)),
        pigeon_core::safety_number(&member(2), &member(1))
    );
}
