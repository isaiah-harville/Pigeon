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

/// The clients of `chatting` as the one that blocks and the one blocked.
fn roles(clients: (Client, Client), blocker_seed: u8) -> (Client, Client) {
    let (alice, bob) = clients;
    if blocker_seed == 1 {
        (alice, bob)
    } else {
        (bob, alice)
    }
}

/// The blocked member removes and re-adds the blocker, whose core drops her
/// KeyPackage. The blocker then unblocks her by adding her card. Returns
/// both clients and the KeyPackage the unblock sent her.
fn unblocked_after_a_dropped_re_add(blocker_seed: u8) -> (Client, Client, Vec<Vec<u8>>) {
    let blocked_seed = 3 - blocker_seed;
    let (mut blocker, mut blocked) = roles(chatting(), blocker_seed);
    blocker
        .execute(ClientCommand::block_pairwise_contact("block", member(blocked_seed)).unwrap())
        .unwrap();
    remove(&mut blocked, "blocked-removes", blocker_seed);
    let dropped = envelopes(&register(
        &mut blocked,
        "blocked-re-adds",
        card(&blocker, "Blocker"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    assert!(pump_as_host(&mut blocker, &dropped).is_empty());
    let unblock = envelopes(&register(
        &mut blocker,
        "blocker-unblocks",
        card(&blocked, "Blocked"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    (blocker, blocked, unblock)
}

/// Applies each envelope under a command id keyed by its bytes, as hosts do,
/// and returns every envelope sent in reply.
fn pump_as_host(client: &mut Client, envelopes_in: &[Vec<u8>]) -> Vec<Vec<u8>> {
    envelopes_in
        .iter()
        .flat_map(|bytes| {
            let mut hasher = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(bytes, &mut hasher);
            let id = format!("pairwise-{:x}", std::hash::Hasher::finish(&hasher));
            envelopes(&apply(client, &id, bytes).unwrap())
        })
        .collect()
}

/// Delivers `to_second` and every reply back and forth until both are quiet.
fn settle(first: &mut Client, second: &mut Client, to_second: Vec<Vec<u8>>) {
    let mut to_second = to_second;
    for _ in 0..4 {
        let to_first = pump_as_host(second, &to_second);
        to_second = pump_as_host(first, &to_first);
        if to_second.is_empty() {
            return;
        }
    }
    panic!("the clients kept exchanging envelopes");
}

#[test]
fn unblocking_by_card_opens_the_chat_whichever_member_id_is_lower() {
    for blocker_seed in [1, 2] {
        let blocked_seed = 3 - blocker_seed;
        let (mut blocker, mut blocked, unblock) = unblocked_after_a_dropped_re_add(blocker_seed);
        settle(&mut blocker, &mut blocked, unblock);
        let lower = if member(blocked_seed) < member(blocker_seed) {
            "blocked"
        } else {
            "blocking"
        };
        assert!(
            !chat_id(&blocked, member(blocker_seed)).is_empty(),
            "no chat opened when the {lower} member has the lower id"
        );
        assert_eq!(
            chat_id(&blocked, member(blocker_seed)),
            chat_id(&blocker, member(blocked_seed))
        );
        let (mut alice, mut bob) = roles((blocker, blocked), blocker_seed);
        assert_chat_works(&mut alice, &mut bob, &format!("unblocked-{blocker_seed}"));
    }
}

#[test]
fn a_member_blocked_again_before_the_chat_opens_cannot_open_it() {
    for blocker_seed in [1, 2] {
        let blocked_seed = 3 - blocker_seed;
        let (mut blocker, mut blocked, unblock) = unblocked_after_a_dropped_re_add(blocker_seed);
        blocker
            .execute(
                ClientCommand::block_pairwise_contact("block-again", member(blocked_seed)).unwrap(),
            )
            .unwrap();
        let replies = pump(&mut blocked, "blocked-in", &unblock);
        assert_eq!(replies.len(), 1);
        if let Ok(output) = apply(&mut blocker, "blocker-drops-again", &replies[0]) {
            assert!(envelopes(&output).is_empty());
        }
        assert!(
            !common::snapshot(&blocker)
                .pairwise_contacts
                .iter()
                .any(|contact| contact.member_id == member(blocked_seed).as_bytes()),
            "a member blocked again opens no chat and no request"
        );
    }
}

#[test]
fn adding_a_card_again_resends_a_key_package_that_was_lost() {
    use wire_proto::PairwiseRelationship::Contact;
    let mut alice = client(1);
    let mut bob = client(2);
    let first = envelopes(&register(&mut alice, "add", card(&bob, "Bob"), Contact));
    assert!(
        register(&mut alice, "still-pending", card(&bob, "Bob"), Contact)
            .outbound
            .is_empty()
    );
    common::fixtures::acknowledge_all(&mut alice, "the-relay-took-it-and-lost-it");
    let queued = text(&mut alice, "queued", member(2), "hello");
    assert!(queued.outbound.is_empty());

    let again = envelopes(&register(&mut alice, "again", card(&bob, "Bob"), Contact));

    assert_eq!(again.len(), 1);
    let welcome = pump(&mut bob, "in", &again);
    assert!(apply(&mut bob, "the-first-copy", &replayed(&first[0])).is_err());
    let sent = pump(&mut alice, "welcome", &welcome);
    assert_eq!(sent.len(), 1, "what waited for the chat goes out");
    apply(&mut bob, "hello", &sent[0]).unwrap();
}
