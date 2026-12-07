//! Sealed sender in 1:1 chats (ADR 0016): once a peer has said it opens
//! sealed messages, a chat message names only its recipient's mailbox.

mod common;

use common::chat::*;
use common::{TestClient, TestIdentity, TestStore, checkpoint};
use pigeon_core::{ClientCommand, Error, wire_proto};
use prost::Message;
use sha2::{Digest, Sha256};

fn is_sealed(bytes: &[u8]) -> bool {
    matches!(
        envelope(bytes).body,
        Some(wire_proto::pairwise_envelope::Body::Sealed(_))
    )
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn sent(client: &mut Client, id: &str, to: u8, body: &str) -> Vec<u8> {
    envelopes(&text(client, id, member(to), body)).remove(0)
}

#[test]
fn chat_messages_are_sealed_once_the_peer_has_said_it_opens_them() {
    let (mut alice, mut bob) = chatting();
    let chat = chat_id(&alice, member(2));

    let first = sent(&mut alice, "a1", 2, "hello");
    assert!(!is_sealed(&first), "Alice has not heard from Bob yet");
    assert!(contains(&first, &chat));
    let received = apply(&mut bob, "b-in-1", &first).unwrap();
    assert_eq!(received_texts(&received), ["hello"]);

    let reply = sent(&mut bob, "b1", 1, "hi");
    assert!(is_sealed(&reply));
    assert!(
        !contains(&reply, &chat),
        "a sealed message hides the chat id"
    );
    let received = apply(&mut alice, "a-in-1", &reply).unwrap();
    assert_eq!(received_texts(&received), ["hi"]);

    let next = sent(&mut alice, "a2", 2, "sealed both ways");
    assert!(is_sealed(&next));
    let received = apply(&mut bob, "b-in-2", &next).unwrap();
    assert_eq!(received_texts(&received), ["sealed both ways"]);
}

#[test]
fn a_changed_sealed_message_is_refused() {
    let (mut alice, mut bob) = chatting();
    apply(&mut bob, "b-in", &sent(&mut alice, "a1", 2, "hello")).unwrap();
    let mut reply = envelope(&sent(&mut bob, "b1", 1, "hi"));
    let Some(wire_proto::pairwise_envelope::Body::Sealed(sealed)) = reply.body.as_mut() else {
        panic!("Bob seals once Alice has said she opens sealed messages");
    };
    let last = sealed.len() - 1;
    sealed[last] ^= 1;

    let result = apply(&mut alice, "a-in", &reply.encode_to_vec());

    assert!(matches!(result, Err(Error::InvalidKey)));
}

#[test]
fn a_sealed_message_opens_only_in_its_recipients_mailbox() {
    let (mut alice, mut bob) = chatting();
    apply(&mut alice, "a-in", &sent(&mut bob, "b1", 1, "hello")).unwrap();
    let to_bob = sent(&mut alice, "a1", 2, "for Bob");
    assert!(is_sealed(&to_bob));

    let result = apply(&mut alice, "a-reflected", &to_bob);

    assert!(matches!(result, Err(Error::InvalidKey)));
}

#[test]
fn a_replaced_chat_seals_again_only_after_the_peer_speaks_in_it() {
    let (mut alice, mut bob) = chatting();
    apply(&mut bob, "b-in", &sent(&mut alice, "a1", 2, "before")).unwrap();
    assert!(is_sealed(&sent(&mut bob, "b1", 1, "sealed")));
    let mut restored = client(1);
    let key_package = envelopes(&register(
        &mut restored,
        "restored-adds-bob",
        card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let welcome = pump(&mut bob, "bob-replaces", &key_package);
    pump(&mut restored, "restored-joins", &welcome);

    let first = sent(&mut bob, "b2", 1, "new chat");
    assert!(
        !is_sealed(&first),
        "Bob has not heard from Alice in this chat"
    );
    let received = apply(&mut restored, "a-in-new", &first).unwrap();
    assert_eq!(received_texts(&received), ["new chat"]);
    apply(&mut bob, "b-in-new", &sent(&mut restored, "a2", 2, "back")).unwrap();
    let sealed = sent(&mut bob, "b3", 1, "sealed again");
    assert!(is_sealed(&sealed));
    let received = apply(&mut restored, "a-in-sealed", &sealed).unwrap();
    assert_eq!(received_texts(&received), ["sealed again"]);
}

/// Reloads `client` from its checkpoint with every stored seal key cleared,
/// as a chat opened before sealing is stored.
fn without_seal_keys(client: &Client, seed: u8) -> TestClient<TestStore> {
    let mut state = checkpoint(client);
    for contact in &mut state.pairwise_contacts {
        contact.seal_key.clear();
    }
    let bytes = state.encode_to_vec();
    let sealed = pigeon_core::SealedCheckpoint {
        generation: state.generation,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    };
    TestClient::new(TestStore::from_checkpoint(sealed), TestIdentity::new(seed)).unwrap()
}

#[test]
fn a_chat_opened_before_sealing_derives_its_key_when_a_sealed_message_arrives() {
    let (mut alice, mut bob) = chatting();
    apply(&mut bob, "b-in", &sent(&mut alice, "a1", 2, "hello")).unwrap();
    let mut upgraded = without_seal_keys(&alice, 1);
    let sealed = sent(&mut bob, "b1", 1, "sealed");
    assert!(is_sealed(&sealed));

    let received = upgraded
        .execute(ClientCommand::apply_pairwise_control("a-in", sealed).unwrap())
        .unwrap();

    assert_eq!(received_texts(&received), ["sealed"]);
    assert!(
        !checkpoint(&upgraded).pairwise_contacts[0]
            .seal_key
            .is_empty()
    );
}
