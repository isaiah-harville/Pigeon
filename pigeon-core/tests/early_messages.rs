//! Someone can hold this user's card, open the chat, and write before the user
//! adds them back. What they sent waits, unseen, and arrives with the consent.

mod common;

use common::chat::*;
use common::fixtures::acknowledge_all;
use common::*;
use pigeon_core::{ClientCommand, ClientOutput, Error, wire_proto};
use wire_proto::PairwiseRelationship::{Contact, IncomingRequest, OutgoingRequest};

/// Alice (seed 1) added Bob (seed 2) and the chat is open, but Bob has not
/// added Alice.
fn alice_added_bob() -> (Client, Client) {
    let mut alice = client(1);
    let mut bob = client(2);
    let sent = register(&mut alice, "add", card(&bob, "Bob"), Contact);
    let welcome = pump(&mut bob, "in", &envelopes(&sent));
    pump(&mut alice, "welcome", &welcome);
    acknowledge_all(&mut alice, "alice-setup");
    acknowledge_all(&mut bob, "bob-setup");
    (alice, bob)
}

fn write(alice: &mut Client, bob: &mut Client, bodies: &[&str]) {
    for body in bodies {
        let sent = text(alice, body, member(2), body);
        let arrived = apply(bob, &format!("in-{body}"), &envelopes(&sent)[0]).unwrap();
        assert!(arrived.events.is_empty(), "{body} is not shown yet");
        assert!(arrived.outbound.is_empty(), "{body} gets no receipt yet");
    }
}

fn accept(bob: &mut Client, id: &str) -> ClientOutput {
    bob.execute(ClientCommand::set_pairwise_relationship(id, member(1), Contact).unwrap())
        .unwrap()
}

fn relaunch(client: &Client, seed: u8) -> Client {
    launched(checkpoint(client), seed)
}

fn held(client: &Client) -> usize {
    checkpoint(client)
        .pairwise_contacts
        .iter()
        .map(|contact| contact.held_payloads.len())
        .sum()
}

#[test]
fn messages_sent_before_the_card_is_added_arrive_in_order_once_it_is() {
    let (mut alice, mut bob) = alice_added_bob();
    write(&mut alice, &mut bob, &["one", "two"]);
    let mut bob = relaunch(&bob, 2);
    write(&mut alice, &mut bob, &["three"]);
    let waiting = contact(&bob, member(1));
    assert_eq!(waiting.relationship, IncomingRequest as i32);
    assert!(!waiting.introduction_received, "the request shows nothing");

    let added = register(&mut bob, "bob-adds", card(&alice, "Alice"), Contact);

    assert_eq!(received_texts(&added), ["one", "two", "three"]);
    assert_eq!(held(&bob), 0);
    assert_eq!(snapshot(&bob).pending_events.len(), 3);
    assert_chat_works(&mut alice, &mut bob, "after");
}

#[test]
fn an_introduction_is_shown_and_what_follows_it_waits_for_acceptance() {
    let (mut alice, mut bob) = alice_added_bob();
    alice
        .execute(
            ClientCommand::set_pairwise_relationship("ask", member(2), OutgoingRequest).unwrap(),
        )
        .unwrap();
    let alice_card = card(&alice, "Alice");
    let hello = alice
        .execute(
            ClientCommand::send_direct_message_request("hello", member(2), "hello", 1, alice_card)
                .unwrap(),
        )
        .unwrap();
    let shown = apply(&mut bob, "hello", &envelopes(&hello)[0]).unwrap();
    assert_eq!(received_texts(&shown), ["hello"]);
    let mut state = checkpoint(&alice);
    state.pairwise_contacts[0].relationship = Contact as i32;
    let mut alice = launched(state, 1);
    write(&mut alice, &mut bob, &["one", "two"]);

    let refreshed = register(&mut bob, "refresh", card(&alice, "Alice"), Contact);
    assert!(
        refreshed.events.is_empty(),
        "a shown request needs an answer"
    );
    let accepted = accept(&mut bob, "accept");

    assert_eq!(received_texts(&accepted), ["one", "two"]);
}

#[test]
fn both_adding_each_other_first_holds_nothing() {
    let (mut alice, mut bob) = chatting();
    let sent = text(&mut alice, "hi", member(2), "hi");

    let arrived = apply(&mut bob, "in", &envelopes(&sent)[0]).unwrap();

    assert_eq!(received_texts(&arrived), ["hi"]);
    assert_eq!(held(&bob), 0);
}

#[test]
fn a_group_invitation_waits_for_the_contact_and_is_then_answered() {
    let (mut alice, mut bob) = alice_added_bob();
    let asked = alice
        .execute(
            ClientCommand::create_group(
                "group",
                "Friends",
                vec![TestIdentity::new(2).root_public()],
                RELAY,
                TestIdentity::new(COORDINATOR).root_public(),
                false,
            )
            .unwrap(),
        )
        .unwrap();
    let arrived = apply(&mut bob, "in", &envelopes(&asked)[0]).unwrap();
    assert!(arrived.outbound.is_empty(), "a stranger cannot ask");

    let accepted = accept(&mut bob, "accept");
    apply(&mut alice, "material", &envelopes(&accepted)[0]).unwrap();

    assert_eq!(snapshot(&alice).groups[0].member_identities.len(), 2);
}

#[test]
fn past_the_bound_the_relay_keeps_the_message_and_it_applies_after_acceptance() {
    let (mut alice, mut bob) = alice_added_bob();
    let large = "x".repeat(60 * 1024);
    let mut refused = Vec::new();
    for index in 0..10 {
        let sent = text(&mut alice, &format!("m{index}"), member(2), &large);
        let envelope = envelopes(&sent).remove(0);
        if let Err(error) = apply(&mut bob, &format!("large-{index}"), &envelope) {
            assert!(matches!(error, Error::ClientFull(_)), "{error:?}");
            refused.push(envelope);
        }
    }
    assert_eq!((held(&bob), refused.len()), (8, 2));

    assert_eq!(received_texts(&accept(&mut bob, "accept")).len(), 8);
    for (index, envelope) in refused.iter().enumerate() {
        let redelivered = apply(&mut bob, &format!("again-{index}"), envelope).unwrap();
        assert_eq!(received_texts(&redelivered).len(), 1);
    }
}

#[test]
fn declining_or_blocking_deletes_what_was_held() {
    for block in [false, true] {
        let (mut alice, mut bob) = alice_added_bob();
        write(&mut alice, &mut bob, &["one"]);
        let command = if block {
            ClientCommand::block_pairwise_contact("remove", member(1))
        } else {
            ClientCommand::remove_pairwise_contact("remove", member(1))
        };
        bob.execute(command.unwrap()).unwrap();

        let added = register(&mut bob, "add", card(&alice, "Alice"), Contact);

        assert!(added.events.is_empty());
        assert_eq!(held(&bob), 0);
    }
}

#[test]
fn messages_released_while_the_queue_is_full_arrive_after_the_host_acknowledges() {
    let (mut alice, mut bob) = alice_added_bob();
    write(&mut alice, &mut bob, &["one", "two"]);
    let mut state = checkpoint(&bob);
    state.pending_events = (0..1023)
        .map(|index| wire_proto::AppEvent {
            version: pigeon_core::PROTOCOL_VERSION,
            event_id: format!("waiting-{index}"),
            body: Some(wire_proto::app_event::Body::GroupTypingChanged(
                Default::default(),
            )),
        })
        .collect();
    let mut bob = launched(state, 2);
    assert!(accept(&mut bob, "accept").events.is_empty());
    let sent = text(&mut alice, "three", member(2), "three");
    apply(&mut bob, "in-three", &envelopes(&sent)[0]).unwrap();

    let drained = bob
        .execute(
            ClientCommand::acknowledge_effects(
                "ack",
                Vec::new(),
                (0..3).map(|index| format!("waiting-{index}")).collect(),
            )
            .unwrap(),
        )
        .unwrap();

    assert_eq!(received_texts(&drained), ["one", "two", "three"]);
}

#[test]
fn a_silent_request_with_messages_waiting_outlasts_one_without() {
    let (mut alice, mut bob) = alice_added_bob();
    write(&mut alice, &mut bob, &["one"]);
    for seed in 100..150 {
        let asked = register(&mut client(seed), "ask", card(&bob, "Bob"), OutgoingRequest);
        apply(&mut bob, &format!("ask-{seed}"), &envelopes(&asked)[0]).unwrap();
    }

    let added = register(&mut bob, "add", card(&alice, "Alice"), Contact);

    assert_eq!(received_texts(&added), ["one"]);
}
