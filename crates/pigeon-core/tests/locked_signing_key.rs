//! A phone that locks keeps receiving, but its MLS signing key is unavailable
//! until it unlocks. Input that needs the key is kept, not refused for good.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use common::TestIdentity;
use common::chat::*;
use pigeon_core::{
    ClientCommand, Error, IdentityError, IdentityPurpose, MemoryStateStore, PigeonClient,
    SecureIdentity, Signature, SigningPublicKey, wire_proto,
};

struct LockableIdentity {
    identity: TestIdentity,
    locked: Arc<AtomicBool>,
}

impl SecureIdentity for LockableIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        self.identity.ensure_public_key(purpose)
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        if purpose == IdentityPurpose::Mls && self.locked.load(Ordering::Relaxed) {
            return Err(IdentityError::Unavailable);
        }
        self.identity.sign(purpose, message)
    }
}

#[test]
fn a_key_package_that_arrives_while_the_signing_key_is_locked_opens_the_chat_after_unlock() {
    let locked = Arc::new(AtomicBool::new(true));
    let mut bob = PigeonClient::new(
        MemoryStateStore::default(),
        LockableIdentity {
            identity: TestIdentity::new(2),
            locked: locked.clone(),
        },
    )
    .unwrap();
    let bob_card = bob.contact_card("Bob", vec![RELAY.to_owned()]).unwrap();
    let asked = register(
        &mut client(1),
        "add",
        bob_card,
        wire_proto::PairwiseRelationship::Contact,
    );
    let key_package = envelopes(&asked).remove(0);
    let apply = || ClientCommand::apply_pairwise_control("in", key_package.clone()).unwrap();

    let kept = bob.execute(apply()).unwrap_err();

    assert!(
        matches!(kept, Error::Identity(IdentityError::Unavailable)),
        "{kept:?}"
    );
    assert!(kept.may_clear());
    locked.store(false, Ordering::Relaxed);
    assert!(is_welcome(&envelopes(&bob.execute(apply()).unwrap())[0]));
}
