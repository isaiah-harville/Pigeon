//! How a 1:1 chat recovers from removal and lost state, and why a replayed
//! KeyPackage or Welcome cannot reopen one (ADR 0004).

mod common;

use common::chat::*;
use pigeon_core::{ClientCommand, Error, wire_proto};

fn remove(client: &mut Client, id: &str, seed: u8) {
    client
        .execute(ClientCommand::remove_pairwise_contact(id, member(seed)).unwrap())
        .unwrap();
}

/// Alice sends Bob a message request; Bob's core opens the chat. Returns the
/// clients and the KeyPackage and Welcome envelopes that did it.
fn opened_by_request() -> (Client, Client, Vec<u8>, Vec<u8>) {
    let mut alice = client(1);
    let mut bob = client(2);
    let key_package = envelopes(&register(
        &mut alice,
        "alice-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ))
    .remove(0);
    let welcome = pump(&mut bob, "bob-in", std::slice::from_ref(&key_package)).remove(0);
    pump(&mut alice, "alice-in", std::slice::from_ref(&welcome));
    (alice, bob, key_package, welcome)
}

#[test]
fn removing_and_re_adding_a_contact_reopens_the_chat_from_either_side() {
    let (mut alice, mut bob) = chatting();
    let before = chat_id(&bob, member(1));
    remove(&mut alice, "alice-removes-bob", 2);
    let key_package = envelopes(&register(
        &mut alice,
        "alice-re-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let welcome = pump(&mut bob, "bob-replaces", &key_package);
    assert_eq!(
        welcome.len(),
        1,
        "Bob replaces the chat without re-adding Alice"
    );
    pump(&mut alice, "alice-joins", &welcome);
    assert_ne!(chat_id(&bob, member(1)), before);
    assert_chat_works(&mut alice, &mut bob, "after-alice-re-adds");

    remove(&mut bob, "bob-removes-alice", 1);
    let key_package = envelopes(&register(
        &mut bob,
        "bob-re-adds-alice",
        card(&alice, "Alice"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let welcome = pump(&mut alice, "alice-replaces", &key_package);
    pump(&mut bob, "bob-joins", &welcome);
    assert_chat_works(&mut alice, &mut bob, "after-bob-re-adds");
}

#[test]
fn a_client_that_lost_its_state_reopens_the_chat_alone() {
    let (_, mut bob) = chatting();
    let mut restored_alice = client(1);
    let key_package = envelopes(&register(
        &mut restored_alice,
        "restored-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let welcome = pump(&mut bob, "bob-replaces", &key_package);
    pump(&mut restored_alice, "restored-joins", &welcome);
    assert_eq!(
        chat_id(&restored_alice, member(2)),
        chat_id(&bob, member(1))
    );
    assert_chat_works(&mut restored_alice, &mut bob, "after-restore");
}

#[test]
fn a_replayed_key_package_does_not_replace_a_live_chat() {
    let (mut alice, mut bob, key_package, _) = opened_by_request();
    let chat = chat_id(&bob, member(1));
    let replay = apply(&mut bob, "replay", &replayed(&key_package));
    assert!(matches!(replay, Err(Error::InvalidSignature)));
    assert_eq!(chat_id(&bob, member(1)), chat);
    bob.execute(
        ClientCommand::set_pairwise_relationship(
            "accept",
            member(1),
            wire_proto::PairwiseRelationship::Contact,
        )
        .unwrap(),
    )
    .unwrap();
    assert_chat_works(&mut alice, &mut bob, "after-replay");
}

#[test]
fn a_replayed_key_package_does_not_reopen_a_removed_chat() {
    let (_, mut bob, key_package, _) = opened_by_request();
    remove(&mut bob, "bob-removes-alice", 1);
    let replay = apply(&mut bob, "replay", &replayed(&key_package));
    assert!(matches!(replay, Err(Error::InvalidSignature)));
    assert!(common::snapshot(&bob).pairwise_contacts.is_empty());
}

#[test]
fn a_replayed_welcome_is_refused() {
    let (mut alice, bob, _, welcome) = opened_by_request();
    let chat = chat_id(&alice, member(2));
    let replay = apply(&mut alice, "replay", &replayed(&welcome));
    assert!(matches!(replay, Err(Error::InvalidSignature)));
    assert_eq!(chat_id(&alice, member(2)), chat);

    remove(&mut alice, "alice-removes-bob", 2);
    register(
        &mut alice,
        "alice-re-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    );
    let stale = apply(&mut alice, "stale-welcome", &replayed(&replayed(&welcome)));
    assert!(
        stale.is_err(),
        "a Welcome for an earlier KeyPackage never opens the new attempt"
    );
    assert!(!contact(&alice, member(2)).established);
}

#[test]
fn a_blocked_member_cannot_reopen_a_chat_until_unblocked() {
    let (mut alice, mut bob) = chatting();
    bob.execute(ClientCommand::block_pairwise_contact("bob-blocks-alice", member(1)).unwrap())
        .unwrap();
    remove(&mut alice, "alice-removes-bob", 2);
    let key_package = envelopes(&register(
        &mut alice,
        "alice-re-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    assert!(pump(&mut bob, "bob-drops", &key_package).is_empty());
    assert!(
        !common::snapshot(&bob)
            .pairwise_contacts
            .iter()
            .any(|contact| contact.member_id == member(1).as_bytes()),
        "a blocked member's KeyPackage opens no chat and no request"
    );

    bob.execute(ClientCommand::unblock_pairwise_contact("bob-unblocks-alice", member(1)).unwrap())
        .unwrap();
    remove(&mut alice, "alice-removes-bob-again", 2);
    let key_package = envelopes(&register(
        &mut alice,
        "alice-retries",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let welcome = pump(&mut bob, "bob-accepts", &key_package);
    assert_eq!(
        welcome.len(),
        1,
        "an unblocked member can open a chat again"
    );
}

#[test]
fn adding_a_blocked_members_card_unblocks_them() {
    let mut alice = client(1);
    let mut bob = client(2);
    bob.execute(ClientCommand::block_pairwise_contact("bob-blocks-alice", member(1)).unwrap())
        .unwrap();
    register(
        &mut bob,
        "bob-adds-alice",
        card(&alice, "Alice"),
        wire_proto::PairwiseRelationship::Contact,
    );
    let key_package = envelopes(&register(
        &mut alice,
        "alice-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    assert_eq!(pump(&mut bob, "bob-in", &key_package).len(), 1);
}
