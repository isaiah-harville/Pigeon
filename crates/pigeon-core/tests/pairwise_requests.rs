//! Strangers cannot use up what contacts need, whatever relay they name and
//! however often they ask.

mod common;

use common::chat::*;
use common::*;
use pigeon_core::{ClientCommand, Error, wire_proto};

/// Asks `target` for a chat from `stranger`, as a new KeyPackage.
fn ask(stranger: &mut Client, target: &Client, index: usize) -> Vec<u8> {
    std::thread::sleep(std::time::Duration::from_millis(2));
    let asked = register(
        stranger,
        &format!("ask-{index}"),
        card(target, "Bob"),
        wire_proto::PairwiseRelationship::OutgoingRequest,
    );
    envelopes(&asked).remove(0)
}

fn withdraw(stranger: &mut Client, target: u8, index: usize) {
    stranger
        .execute(
            ClientCommand::remove_pairwise_contact(format!("withdraw-{index}"), member(target))
                .unwrap(),
        )
        .unwrap();
}

fn introduce(stranger: &mut Client, seed: u8, target: u8) -> Vec<u8> {
    let own_card = card(stranger, &format!("Stranger {seed}"));
    let sent = stranger
        .execute(
            ClientCommand::send_direct_message_request("hello", member(target), "hi", 1, own_card)
                .unwrap(),
        )
        .unwrap();
    envelopes(&sent).remove(0)
}

#[test]
fn a_stranger_who_keeps_asking_holds_one_welcome() {
    let (mut alice, mut bob) = chatting();
    let mut mallory = client(9);
    let mut newest = Vec::new();
    for index in 0..20 {
        let key_package = ask(&mut mallory, &bob, index);
        newest = envelopes(&apply(&mut bob, &format!("in-{index}"), &key_package).unwrap());
        if index < 19 {
            withdraw(&mut mallory, 2, index);
        }
    }

    let pending = snapshot(&bob).pending_outbound;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].payload, newest[0]);
    pump(&mut mallory, "joined", &newest);
    assert!(contact(&mallory, member(2)).established);
    assert_chat_works(&mut alice, &mut bob, "after");
}

#[test]
fn a_contact_whose_key_packages_cross_holds_one_answer() {
    let mut alice = client(3);
    let mut bob = client(2);
    // The higher member id answers a crossing KeyPackage with its own again.
    if member(3) < member(2) {
        std::mem::swap(&mut alice, &mut bob);
    }
    let (high, low) = (&mut alice, &mut bob);
    register(
        high,
        "add",
        card(low, "Low"),
        wire_proto::PairwiseRelationship::Contact,
    );
    let high_member = high.member_id().unwrap();
    for index in 0..5 {
        let key_package = ask(low, high, index);
        apply(high, &format!("in-{index}"), &key_package).unwrap();
        low.execute(
            ClientCommand::remove_pairwise_contact(format!("x-{index}"), high_member).unwrap(),
        )
        .unwrap();
    }

    assert_eq!(snapshot(high).pending_outbound.len(), 1);
}

#[test]
fn silent_requests_make_room_for_the_next_and_introduced_ones_do_not() {
    let mut bob = client(2);
    let mut introduced = client(100);
    let key_package = ask(&mut introduced, &bob, 0);
    let welcome = pump(&mut bob, "introduced", &[key_package]);
    pump(&mut introduced, "welcome", &welcome);
    let hello = introduce(&mut introduced, 100, 2);
    assert_eq!(
        received_texts(&apply(&mut bob, "hello", &hello).unwrap()),
        ["hi"]
    );
    for seed in 101..150 {
        let key_package = ask(&mut client(seed), &bob, 0);
        apply(&mut bob, &format!("silent-{seed}"), &key_package).unwrap();
    }
    assert_eq!(snapshot(&bob).pairwise_contacts.len(), 50);

    let mut alice = client(1);
    let key_package = ask(&mut alice, &bob, 0);
    let welcome = pump(&mut bob, "alice", &[key_package]);
    pump(&mut alice, "alice-welcome", &welcome);
    let hello = introduce(&mut alice, 1, 2);
    let received = apply(&mut bob, "alice-hello", &hello).unwrap();

    assert_eq!(received_texts(&received), ["hi"]);
    let members: Vec<_> = snapshot(&bob)
        .pairwise_contacts
        .into_iter()
        .map(|contact| contact.member_id)
        .collect();
    assert_eq!(members.len(), 50);
    assert!(members.contains(&member(100).as_bytes().to_vec()));
    assert!(!members.contains(&member(101).as_bytes().to_vec()));
}

#[test]
fn an_evicted_request_cannot_be_reopened_by_a_replay() {
    let mut bob = client(2);
    let first = ask(&mut client(100), &bob, 0);
    apply(&mut bob, "first", &first).unwrap();
    for seed in 101..151 {
        let key_package = ask(&mut client(seed), &bob, 0);
        apply(&mut bob, &format!("silent-{seed}"), &key_package).unwrap();
    }

    let replay = apply(&mut bob, "replay", &replayed(&first));

    assert!(matches!(replay, Err(Error::InvalidSignature)));
}

#[test]
fn receipts_to_a_contact_whose_relay_never_answers_stop_at_their_share() {
    let (mut alice, mut bob) = chatting();
    let waiting = text(&mut bob, "waiting", member(1), "hi");
    let mut state = checkpoint(&bob);
    state.pending_outbound = (0..126)
        .map(|index| wire_proto::OutboundItem {
            item_id: format!("waiting-{index}"),
            ..decode_outbound(&waiting.outbound[0])
        })
        .collect();
    let mut bob = launched(state, 2);
    for index in 0..4 {
        let id = format!("text-{index}");
        let sent = text(&mut alice, &id, member(2), "hi");
        apply(&mut bob, &format!("in-{index}"), &envelopes(&sent)[0]).unwrap();
        bob.execute(
            ClientCommand::send_direct_acknowledgement(format!("receipt-{index}"), member(1), id)
                .unwrap(),
        )
        .unwrap();
    }

    assert_eq!(snapshot(&bob).pending_outbound.len(), 128);
    text(&mut bob, "still-sends", member(1), "hi");
    assert_eq!(snapshot(&bob).pending_outbound.len(), 129);
}

#[test]
fn a_contact_whose_relay_never_answers_leaves_room_to_write_to_others() {
    let (_, mut bob) = chatting();
    let mut carol = client(3);
    common::fixtures::register_pairwise_peers(&mut bob, &mut carol, "carol");
    let waiting = text(&mut bob, "waiting", member(1), "hi");
    for (count, body_bytes) in [(256, 1), (80, 60 * 1024)] {
        let mut state = checkpoint(&bob);
        state.pending_outbound = (0..count)
            .map(|index| {
                let mut item = decode_outbound(&waiting.outbound[0]);
                item.item_id = format!("waiting-{index}");
                item.payload.resize(item.payload.len().max(body_bytes), 0);
                item
            })
            .collect();
        let mut bob = launched(state, 2);

        let refused = bob
            .execute(ClientCommand::send_direct_text("more", member(1), "hi", "", 1).unwrap())
            .unwrap_err();

        assert!(matches!(refused, Error::ClientFull(_)), "{refused:?}");
        assert!(refused.may_clear());
        assert_eq!(snapshot(&bob).pending_outbound.len(), count);
        assert_eq!(
            text(&mut bob, "to-carol", member(3), "hi").outbound.len(),
            1
        );
    }
}

#[test]
fn fifty_requests_the_user_can_see_refuse_the_next_until_one_is_declined() {
    let mut bob = client(2);
    for seed in 100..150 {
        let key_package = ask(&mut client(seed), &bob, 0);
        apply(&mut bob, &format!("ask-{seed}"), &key_package).unwrap();
    }
    let mut state = checkpoint(&bob);
    for contact in &mut state.pairwise_contacts {
        contact.introduction_received = true;
    }
    let mut bob = launched(state, 2);
    let key_package = ask(&mut client(1), &bob, 0);

    let refused = apply(&mut bob, "one-too-many", &key_package).unwrap_err();

    assert!(
        matches!(refused, Error::ResourceLimit("incoming message requests")),
        "{refused:?}"
    );
    bob.execute(ClientCommand::remove_pairwise_contact("decline", member(100)).unwrap())
        .unwrap();
    apply(&mut bob, "after-declining", &key_package).unwrap();
}
