use std::sync::{Arc, Mutex};

use ed25519_dalek::Signer;
use pigeon_core::{
    wire_proto, ClientCommand, GroupInviteTicket, Signature, SigningKeypair, SigningPublicKey,
};
use pigeon_ffi::{
    Checkpoint, CheckpointStore, FfiClient, IdentityPurposeKind, IdentityPurposeRequest,
    PlatformError, PlatformIdentity,
};
use prost::Message;

struct TestIdentity {
    root: SigningKeypair,
    mls: ed25519_dalek::SigningKey,
    capability: SigningKeypair,
    recovery: SigningKeypair,
}

impl std::fmt::Debug for TestIdentity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("TestIdentity")
    }
}

impl TestIdentity {
    fn new() -> Self {
        Self {
            root: SigningKeypair::from_seed(&[1; 32]),
            mls: ed25519_dalek::SigningKey::from_bytes(&[2; 32]),
            capability: SigningKeypair::from_seed(&[3; 32]),
            recovery: SigningKeypair::from_seed(&[4; 32]),
        }
    }

    fn key(&self, purpose: &IdentityPurposeRequest) -> &SigningKeypair {
        match purpose.kind {
            IdentityPurposeKind::Root | IdentityPurposeKind::Relay => &self.root,
            IdentityPurposeKind::GroupCapability => &self.capability,
            IdentityPurposeKind::GroupRecovery => &self.recovery,
            IdentityPurposeKind::Mls => unreachable!("the MLS key is Ed25519"),
        }
    }
}

impl PlatformIdentity for TestIdentity {
    fn ensure_public_key(&self, purpose: IdentityPurposeRequest) -> Result<Vec<u8>, PlatformError> {
        if purpose.kind == IdentityPurposeKind::Mls {
            return Ok(self.mls.verifying_key().to_bytes().to_vec());
        }
        Ok(self.key(&purpose).public_key().to_vec())
    }

    fn sign(
        &self,
        purpose: IdentityPurposeRequest,
        message: Vec<u8>,
    ) -> Result<Vec<u8>, PlatformError> {
        if purpose.kind == IdentityPurposeKind::Mls {
            return Ok(self.mls.sign(&message).to_bytes().to_vec());
        }
        Ok(self.key(&purpose).sign(&message).to_vec())
    }
}

fn public_key(byte: u8) -> SigningPublicKey {
    SigningKeypair::from_seed(&[byte; 32]).public_key()
}

#[derive(Debug, Default)]
struct TestStore {
    checkpoint: Mutex<Option<Checkpoint>>,
    fail_replace: bool,
}

impl CheckpointStore for TestStore {
    fn load(&self) -> Result<Option<Checkpoint>, PlatformError> {
        Ok(self.checkpoint.lock().unwrap().clone())
    }

    fn replace(&self, expected_generation: u64, next: Checkpoint) -> Result<(), PlatformError> {
        if self.fail_replace {
            return Err(PlatformError::Unavailable);
        }
        let mut current = self.checkpoint.lock().unwrap();
        if current
            .as_ref()
            .map_or(0, |checkpoint| checkpoint.generation)
            != expected_generation
        {
            return Err(PlatformError::Conflict);
        }
        *current = Some(next);
        Ok(())
    }
}

fn create_group() -> ClientCommand {
    ClientCommand::create_group(
        "ffi-create",
        "Birds",
        vec![public_key(8), public_key(9)],
        "https://relay.example",
        public_key(10),
        false,
    )
    .unwrap()
}

#[test]
fn client_returns_output_only_after_the_host_checkpoint_is_durable() {
    let store = Arc::new(TestStore::default());
    let client = FfiClient::new(Arc::new(TestIdentity::new()), store.clone()).unwrap();

    let output = client.execute(create_group().encode()).unwrap();

    assert!(!output.is_empty());
    assert_eq!(client.checkpoint_generation().unwrap(), 1);
    assert_eq!(store.load().unwrap().unwrap().generation, 1);
}

#[test]
fn client_releases_no_output_when_the_host_checkpoint_fails() {
    let store = Arc::new(TestStore {
        checkpoint: Mutex::new(None),
        fail_replace: true,
    });
    let client = FfiClient::new(Arc::new(TestIdentity::new()), store).unwrap();

    assert!(client.execute(create_group().encode()).is_err());
    assert_eq!(client.checkpoint_generation().unwrap(), 0);
}

#[test]
fn client_exposes_read_only_snapshot_bytes() {
    let client = FfiClient::new(
        Arc::new(TestIdentity::new()),
        Arc::new(TestStore::default()),
    )
    .unwrap();

    let snapshot =
        wire_proto::ClientSnapshot::decode(client.snapshot().unwrap().as_slice()).unwrap();

    assert_eq!(snapshot.checkpoint_generation, 0);
    assert!(snapshot.groups.is_empty());
    assert_eq!(client.checkpoint_generation().unwrap(), 0);
}

#[test]
fn relay_challenge_signing_rejects_malformed_identifiers_at_the_ffi_boundary() {
    let client = FfiClient::new(
        Arc::new(TestIdentity::new()),
        Arc::new(TestStore::default()),
    )
    .unwrap();

    assert!(client
        .sign_group_relay_challenge(vec![1; 31], vec![2; 32])
        .is_err());
    assert!(client
        .sign_group_relay_challenge(vec![1; 32], vec![2; 31])
        .is_err());
}

#[test]
fn invite_mailbox_challenge_uses_the_checkpointed_ephemeral_key() {
    let store = Arc::new(TestStore::default());
    let client = FfiClient::new(Arc::new(TestIdentity::new()), store.clone()).unwrap();
    let create = ClientCommand::create_group(
        "owner-only",
        "Birds",
        vec![],
        "wss://relay.example",
        public_key(10),
        false,
    )
    .unwrap();
    client.execute(create.encode()).unwrap();
    let group_id = wire_proto::ClientSnapshot::decode(client.snapshot().unwrap().as_slice())
        .unwrap()
        .groups[0]
        .group_id
        .clone();
    let command = wire_proto::ClientCommand {
        version: pigeon_core::PROTOCOL_VERSION,
        command_id: "invite".into(),
        body: Some(wire_proto::client_command::Body::CreateGroupInvite(
            wire_proto::CreateGroupInvite {
                group_id,
                mode: wire_proto::GroupInviteMode::Private as i32,
                expires_at_ms: 1_800_000_000_000 + 7 * 24 * 60 * 60 * 1000,
                now_ms: 1_800_000_000_000,
            },
        )),
    };
    client.execute(command.encode_to_vec()).unwrap();
    let snapshot =
        wire_proto::ClientSnapshot::decode(client.snapshot().unwrap().as_slice()).unwrap();
    let ticket = GroupInviteTicket::decode(&snapshot.group_invites[0].ticket).unwrap();
    let address = ticket.inbox_address();
    let nonce = [42; 32];
    let signature = client
        .sign_group_invite_mailbox_challenge(address.to_vec(), nonce.to_vec())
        .unwrap();
    address
        .verify(&nonce, &Signature::from_bytes(&signature).unwrap())
        .unwrap();

    let restored = FfiClient::new(Arc::new(TestIdentity::new()), store).unwrap();
    assert_eq!(
        restored
            .sign_group_invite_mailbox_challenge(address.to_vec(), nonce.to_vec())
            .unwrap(),
        signature
    );
    assert!(restored
        .sign_group_invite_mailbox_challenge(vec![1; 31], nonce.to_vec())
        .is_err());
    assert!(restored
        .sign_group_invite_mailbox_challenge(address.to_vec(), vec![1; 31])
        .is_err());
}
