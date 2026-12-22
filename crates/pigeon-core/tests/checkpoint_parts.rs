//! A checkpoint a store keeps in parts holds the same client as one stored
//! whole, and a set of parts that is not one generation is refused.

mod common;

use common::chat::*;
use common::{TestClient, TestIdentity, TestStore, checkpoint, sealed};
use pigeon_core::{Error, StateStore, StorageError, StoredCheckpoint, wire_proto};
use prost::Message;

/// Alice's half of an established chat, moved to a store that keeps parts.
fn alice_in_parts() -> (TestStore, Client) {
    let (alice, bob) = chatting();
    let store = TestStore::from_checkpoint(sealed(&checkpoint(&alice)));
    let mut alice = TestClient::new(store.clone(), TestIdentity::new(1)).unwrap();
    alice
        .execute(
            pigeon_core::ClientCommand::acknowledge_effects("take-apart", vec![], vec![]).unwrap(),
        )
        .unwrap();
    (store, bob)
}

fn parts_of(store: &TestStore) -> (u64, Vec<u8>, Vec<pigeon_core::StoredPart>) {
    match store.load().unwrap().unwrap() {
        StoredCheckpoint::Parts {
            generation,
            main,
            parts,
        } => (generation, main, parts),
        StoredCheckpoint::Whole(_) => panic!("expected parts"),
    }
}

/// A store that always loads the same checkpoint.
struct Holding(StoredCheckpoint);

impl StateStore for Holding {
    fn load(&self) -> Result<Option<StoredCheckpoint>, StorageError> {
        Ok(Some(self.0.clone()))
    }
    fn replace(&mut self, _: u64, _: &pigeon_core::NextCheckpoint) -> Result<(), StorageError> {
        Err(StorageError::Unavailable)
    }
}

fn is_refused(generation: u64, main: Vec<u8>, parts: Vec<pigeon_core::StoredPart>) -> bool {
    let store = Holding(StoredCheckpoint::Parts {
        generation,
        main,
        parts,
    });
    matches!(
        TestClient::new(store, TestIdentity::new(1)),
        Err(Error::Persistence(StorageError::Corrupt))
    )
}

#[test]
fn a_whole_checkpoint_taken_apart_still_chats() {
    let (store, mut bob) = alice_in_parts();
    let mut alice = TestClient::new(store.clone(), TestIdentity::new(1)).unwrap();
    let sent = alice
        .execute(
            pigeon_core::ClientCommand::send_direct_text("hi", member(2), "still here", "", 1)
                .unwrap(),
        )
        .unwrap();
    let received = apply(&mut bob, "in", &envelopes(&sent)[0]).unwrap();
    assert_eq!(received_texts(&received), ["still here"]);

    drop(alice);
    let mut alice = TestClient::new(store, TestIdentity::new(1)).unwrap();
    let reply = text(&mut bob, "reply", member(1), "so am I");
    let received = alice
        .execute(
            pigeon_core::ClientCommand::apply_pairwise_control("in", envelopes(&reply)[0].clone())
                .unwrap(),
        )
        .unwrap();
    assert_eq!(received_texts(&received), ["so am I"]);
}

#[test]
fn a_chat_is_one_part_and_nothing_of_it_is_in_the_main_part() {
    let (store, _bob) = alice_in_parts();
    let (_, main, parts) = parts_of(&store);
    assert_eq!(parts.len(), 1);
    let chat = wire_proto::CheckpointPart::decode(parts[0].bytes.as_slice()).unwrap();
    assert!(chat.contact.is_some() && chat.mls.is_some());
    let main = wire_proto::CheckpointMain::decode(main.as_slice()).unwrap();
    let state = main.state.unwrap();
    assert!(state.pairwise_contacts.is_empty() && state.openmls_checkpoint.is_empty());
}

#[test]
fn parts_that_are_not_one_generation_are_refused() {
    let (store, _bob) = alice_in_parts();
    let (generation, main, parts) = parts_of(&store);
    assert!(!is_refused(generation, main.clone(), parts.clone()));

    assert!(is_refused(generation + 1, main.clone(), parts.clone()));
    assert!(is_refused(generation, main.clone(), vec![]));
    let twice = [parts.clone(), parts.clone()].concat();
    assert!(is_refused(generation, main.clone(), twice));
    let mut renamed = parts.clone();
    renamed[0].id[1] ^= 1;
    assert!(is_refused(generation, main.clone(), renamed.clone()));
    let mut names_the_renamed = wire_proto::CheckpointMain::decode(main.as_slice()).unwrap();
    names_the_renamed.part_ids = vec![renamed[0].id.clone()];
    assert!(is_refused(
        generation,
        names_the_renamed.encode_to_vec(),
        renamed
    ));
    let mut torn = parts;
    torn[0].bytes.truncate(100);
    assert!(is_refused(generation, main, torn));
}

#[test]
fn a_client_kept_in_parts_goes_on_from_its_whole_checkpoint() {
    let (store, mut bob) = alice_in_parts();
    let alice = TestClient::new(store, TestIdentity::new(1)).unwrap();
    let whole = alice.whole_checkpoint().unwrap();
    assert_eq!(whole.generation, alice.checkpoint_generation());
    drop(alice);

    let moved = TestStore::from_checkpoint(whole.clone());
    let mut moved = TestClient::new(moved, TestIdentity::new(1)).unwrap();
    assert_eq!(moved.whole_checkpoint().unwrap(), whole);
    let reply = text(&mut bob, "reply", member(1), "found you");
    let received = moved
        .execute(
            pigeon_core::ClientCommand::apply_pairwise_control("in", envelopes(&reply)[0].clone())
                .unwrap(),
        )
        .unwrap();
    assert_eq!(received_texts(&received), ["found you"]);
}
