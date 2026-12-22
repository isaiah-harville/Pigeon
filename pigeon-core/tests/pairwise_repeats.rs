//! What a repeated application id and an undecodable envelope do. The peer
//! picks both, so neither may bring back a settled event or be retried.

mod common;

use common::chat::*;
use common::fixtures::acknowledge_all;
use common::*;
use pigeon_core::{Error, wire_proto};
use prost::Message;
use wire_proto::pairwise_envelope::Body;

/// Sends the text `id` again as a new envelope, as a resend does.
fn resend(alice: &mut Client, label: &str, id: &str, body: &str) -> Vec<u8> {
    use wire_proto::client_command::Body;
    let command = pigeon_core::ClientCommand::send_direct_text(id, member(2), body, "", 1).unwrap();
    let mut wire = wire_proto::ClientCommand::decode(command.encode().as_slice()).unwrap();
    wire.command_id = label.to_owned();
    assert!(matches!(wire.body, Some(Body::SendDirectApplication(_))));
    let sent = alice
        .execute(pigeon_core::ClientCommand::decode(&wire.encode_to_vec()).unwrap())
        .unwrap();
    envelopes(&sent).remove(0)
}

#[test]
fn a_reused_application_id_raises_no_second_event() {
    let (mut alice, mut bob) = chatting();
    let first = resend(&mut alice, "one", "id", "first");
    assert_eq!(
        received_texts(&apply(&mut bob, "in-1", &first).unwrap()),
        ["first"]
    );

    let waiting = resend(&mut alice, "two", "id", "second");
    let waiting = apply(&mut bob, "in-2", &waiting).unwrap();
    assert!(waiting.events.is_empty());
    assert!(
        waiting.outbound.is_empty(),
        "the host still owes the receipt"
    );
    acknowledge_all(&mut bob, "host-recorded-it");

    let settled = resend(&mut alice, "three", "id", "third");
    assert!(apply(&mut bob, "in-3", &settled).unwrap().events.is_empty());
    assert!(snapshot(&bob).pending_events.is_empty());
    assert_chat_works(&mut alice, &mut bob, "after");
}

#[test]
fn a_resend_of_a_recorded_message_settles_it_for_its_sender() {
    let (mut alice, mut bob) = chatting();
    let first = resend(&mut alice, "one", "id", "hello");
    apply(&mut bob, "in-1", &first).unwrap();
    acknowledge_all(&mut bob, "host-recorded-it");
    acknowledge_all(&mut alice, "the-relay-took-it");
    let again = resend(&mut alice, "two", "id", "hello");
    assert_eq!(snapshot(&alice).pending_outbound.len(), 1);

    let receipt = apply(&mut bob, "in-2", &again).unwrap();
    let settled = apply(&mut alice, "receipt", &envelopes(&receipt)[0]).unwrap();

    assert!(snapshot(&alice).pending_outbound.is_empty());
    let Some(wire_proto::app_event::Body::DirectApplicationReceived(received)) =
        event(&settled, 0).body
    else {
        panic!("expected an application");
    };
    assert_eq!(
        received.application.unwrap().body,
        Some(wire_proto::direct_application::Body::Acknowledgement(
            wire_proto::DirectAcknowledgement {
                message_id: "id".into()
            }
        ))
    );
}

#[test]
fn an_id_that_aged_out_raises_the_same_event_id_and_can_be_acknowledged() {
    let (mut alice, mut bob) = chatting();
    let first = resend(&mut alice, "one", "id", "hello");
    let first = event(&apply(&mut bob, "in-1", &first).unwrap(), 0).event_id;
    acknowledge_all(&mut bob, "host-recorded-it");
    let mut state = checkpoint(&bob);
    state.consumed_pairwise_envelope_hashes = vec![vec![0; 32]; 1024];
    let mut bob = launched(state, 2);

    let again = resend(&mut alice, "again", "id", "hello");
    let again = event(&apply(&mut bob, "in-again", &again).unwrap(), 0).event_id;

    assert_eq!(again, first);
    acknowledge_all(&mut bob, "host-recorded-it");
    assert!(snapshot(&bob).pending_events.is_empty());
}

#[test]
fn undecodable_peer_bytes_are_refused_for_good() {
    let mut bob = client(2);
    let junk = vec![0xff; 40];
    for body in [
        Body::KeyPackage(wire_proto::PairwiseKeyPackage {
            key_package: junk.clone(),
            relay_urls: Vec::new(),
        }),
        Body::Welcome(junk.clone()),
        Body::Message(junk),
    ] {
        let envelope = wire_proto::PairwiseEnvelope {
            version: pigeon_core::PROTOCOL_VERSION,
            body: Some(body),
        };
        let refused = apply(&mut bob, "junk", &envelope.encode_to_vec()).unwrap_err();
        assert!(matches!(refused, Error::MalformedBundle), "{refused:?}");
        assert!(!refused.may_clear());
    }
}
