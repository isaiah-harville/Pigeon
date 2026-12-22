mod common;

use common::{TestIdentity, TestStore, public_key};
use pigeon_core::{
    CoordinatorReceipt, Error, GroupId, GroupInviteInbox, GroupInviteMode, GroupJoinRequest,
    GroupMemberKeys, IdentityError, IdentityPurpose, MemoryStateStore, PigeonClient,
    SIGNATURE_BYTES, SIGNING_PUBLIC_KEY_BYTES, SealedCheckpoint, SecureIdentity, Signature,
    SigningKeypair, SigningPublicKey, coordinator_receipt_transcript, mailbox_challenge_transcript,
    wire_proto,
};
use prost::Message;
use sha2::{Digest, Sha256};

const GROUP: GroupId = GroupId::from_bytes([5; 32]);

/// Advertises the right root key but signs root transcripts with another
/// purpose's key, as a confused or compromised platform signer would.
struct CrossedPurposeIdentity(TestIdentity);

impl SecureIdentity for CrossedPurposeIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        self.0.ensure_public_key(purpose)
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        match purpose {
            IdentityPurpose::Root => self
                .0
                .sign(IdentityPurpose::GroupCapability(*GROUP.as_bytes()), message),
            other => self.0.sign(other, message),
        }
    }
}

fn receipt(signer: &SigningKeypair, transcript_domain_swap: bool) -> (CoordinatorReceipt, Vec<u8>) {
    let candidate = b"commit".to_vec();
    let entry_hash: [u8; 32] = Sha256::digest(&candidate).into();
    let mut transcript = coordinator_receipt_transcript([1; 32], 1, [0; 32], 0, entry_hash);
    if transcript_domain_swap {
        let domain = b"pigeon.relay.coordinator.receipt.v1".len();
        transcript.splice(..domain, b"pigeon.relay.group.challenge.v2".iter().copied());
    }
    (
        CoordinatorReceipt {
            coordination_id: [1; 32],
            sequence: 1,
            prior_receipt_hash: [0; 32],
            claimed_base_epoch: 0,
            entry_hash,
            signature: signer.sign(&transcript),
        },
        candidate,
    )
}

#[test]
fn root_signed_member_keys_verify_and_capability_signed_ones_do_not() {
    let owner = TestIdentity::new(1);
    let member = TestIdentity::new(2);
    GroupMemberKeys::issue(&member, owner.root_public(), GROUP)
        .unwrap()
        .verify(owner.root_public(), GROUP)
        .unwrap();

    let crossed = GroupMemberKeys::issue(
        &CrossedPurposeIdentity(TestIdentity::new(2)),
        owner.root_public(),
        GROUP,
    )
    .unwrap();
    assert!(matches!(
        crossed.verify(owner.root_public(), GROUP),
        Err(Error::InvalidSignature)
    ));
}

#[test]
fn coordinator_receipt_verifies_only_under_its_own_domain_and_key() {
    let coordinator = SigningKeypair::from_seed(&[60; 32]);
    let (valid, candidate) = receipt(&coordinator, false);
    assert!(valid.verify(&coordinator.public_key(), &candidate));
    assert!(!valid.verify(&public_key(61), &candidate));

    let (other_domain, candidate) = receipt(&coordinator, true);
    assert!(!other_domain.verify(&coordinator.public_key(), &candidate));
}

#[test]
fn invite_mailbox_challenge_is_signed_by_the_ticket_address() {
    let (ticket, inbox) = GroupInviteInbox::create(
        GROUP,
        [2; 32],
        public_key(60),
        "wss://relay.example/group".to_owned(),
        GroupInviteMode::Private,
        1_800_000_000_000,
    )
    .unwrap();
    let address = ticket.inbox_address();
    let signature = inbox.sign_mailbox_challenge(&[9; 32]).unwrap();
    address
        .verify(&mailbox_challenge_transcript(&[9; 32]), &signature)
        .unwrap();
    assert!(matches!(
        address.verify(&mailbox_challenge_transcript(&[8; 32]), &signature),
        Err(Error::InvalidSignature)
    ));
    assert!(matches!(
        address.verify(&[9; 32], &signature),
        Err(Error::InvalidSignature)
    ));
    assert!(inbox.sign_mailbox_challenge(&[9; 31]).is_err());
}

#[test]
fn mailbox_challenge_transcript_is_the_domain_then_the_nonce() {
    let nonce = [9_u8; 32];
    let mut expected = b"pigeon/mailbox-challenge/v1".to_vec();
    expected.extend_from_slice(&nonce);
    assert_eq!(mailbox_challenge_transcript(&nonce), expected);
}

#[test]
fn mailbox_challenge_signature_does_not_verify_as_a_raw_or_foreign_domain_nonce() {
    let key = SigningKeypair::from_seed(&[61; 32]);
    let nonce = [9_u8; 32];
    let signature = key.sign_mailbox_challenge(&nonce);
    key.public_key()
        .verify(&mailbox_challenge_transcript(&nonce), &signature)
        .unwrap();
    assert!(key.public_key().verify(&nonce, &signature).is_err());

    let raw = key.sign(&nonce);
    assert!(
        key.public_key()
            .verify(&mailbox_challenge_transcript(&nonce), &raw)
            .is_err()
    );
    let mut foreign = b"pigeon/mailbox-address/v1".to_vec();
    foreign.extend_from_slice(&nonce);
    assert!(
        key.public_key()
            .verify(&mailbox_challenge_transcript(&nonce), &key.sign(&foreign))
            .is_err()
    );
}

fn join_request_wire() -> wire_proto::GroupJoinRequest {
    let request = GroupJoinRequest::create_for_owner(
        &TestIdentity::new(3),
        TestIdentity::new(1).root_public(),
        GROUP,
        [2; 32],
        "https://relay.example",
    )
    .unwrap();
    wire_proto::GroupJoinRequest::decode(request.encode().as_slice()).unwrap()
}

#[test]
fn truncated_and_classical_sized_keys_are_refused_at_decode() {
    GroupJoinRequest::decode(&join_request_wire().encode_to_vec()).unwrap();

    for length in [
        32,
        SIGNING_PUBLIC_KEY_BYTES - 1,
        SIGNING_PUBLIC_KEY_BYTES + 1,
    ] {
        let mut wire = join_request_wire();
        wire.requester_identity.resize(length, 0);
        assert!(matches!(
            GroupJoinRequest::decode(&wire.encode_to_vec()),
            Err(Error::InvalidKey)
        ));
    }
}

#[test]
fn truncated_and_classical_sized_signatures_are_refused_at_decode() {
    for length in [64, SIGNATURE_BYTES - 1, SIGNATURE_BYTES + 1] {
        let mut wire = join_request_wire();
        wire.signature.resize(length, 0);
        assert!(matches!(
            GroupJoinRequest::decode(&wire.encode_to_vec()),
            Err(Error::InvalidSignature)
        ));
    }
}

#[test]
fn a_checkpoint_from_the_classical_protocol_is_refused_by_version() {
    let client = PigeonClient::new(MemoryStateStore::default(), TestIdentity::new(1)).unwrap();
    let sealed = pigeon_core::StateStore::load(client.store()).unwrap();
    let mut state = match sealed {
        Some(sealed) => wire_proto::ClientCheckpoint::decode(sealed.bytes.as_slice()).unwrap(),
        None => wire_proto::ClientCheckpoint {
            version: pigeon_core::PROTOCOL_VERSION,
            ..Default::default()
        },
    };
    state.version = 1;
    state.generation = 1;
    let bytes = state.encode_to_vec();
    let store = TestStore::from_checkpoint(SealedCheckpoint {
        generation: 1,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    });

    assert!(matches!(
        PigeonClient::new(store, TestIdentity::new(1)),
        Err(Error::UnsupportedVersion {
            kind: "client checkpoint",
            version: 1
        })
    ));
}
