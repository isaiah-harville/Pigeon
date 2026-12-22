//! A host that joins a checkpoint and a key store can tell whether they belong
//! together before it relies on either.

mod common;

use common::chat::*;
use common::{TestIdentity, checkpoint, sealed};
use pigeon_core::{Error, MemoryStateStore, PigeonClient, WholeStateStore, wire_proto};

fn opened_with(state: wire_proto::ClientCheckpoint, identity: TestIdentity) -> Client {
    let mut state = state;
    state.generation = 1;
    let mut store = MemoryStateStore::default();
    store.replace(0, sealed(&state)).unwrap();
    PigeonClient::new(store, identity).unwrap()
}

#[test]
fn a_checkpoint_belongs_to_the_keys_that_made_its_chats() {
    let (alice, _bob) = chatting();
    assert!(alice.verify_identity().is_ok());

    let mut another_mls_key = TestIdentity::new(1);
    another_mls_key.mls = TestIdentity::new(3).mls;
    for keys in [TestIdentity::new(3), another_mls_key] {
        let refused = opened_with(checkpoint(&alice), keys).verify_identity();
        assert!(matches!(refused, Err(Error::InvalidKey)), "{refused:?}");
    }
}

#[test]
fn a_checkpoint_with_no_chats_fits_any_identity() {
    assert!(client(1).verify_identity().is_ok());
}
