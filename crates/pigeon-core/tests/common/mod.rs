#![allow(dead_code)]

pub mod attachment;
pub mod chat;
pub mod devices;
pub mod directory;
pub mod fixtures;
pub mod flock;
pub mod groups;
pub mod invite;
pub mod linked;
pub mod lost_admins;
pub mod order;
pub mod upgrades;
pub mod welcome;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pigeon_core::{
    ClientCommand, ClientOutput, CoordinatorBinding, CoordinatorReceipt, GroupCreationConfig,
    GroupEngine, GroupId, GroupJoinMaterial, IdentityError, IdentityPurpose, NextCheckpoint,
    PendingMutation, PigeonClient, PolicyEvent, SealedCheckpoint, SecureIdentity, Signature,
    SigningKeypair, SigningPublicKey, StateStore, StorageError, StoredCheckpoint, StoredPart,
    TransactionalOpenMlsStorage, coordinator_receipt_transcript, wire_proto,
};
use prost::Message;
use sha2::{Digest, Sha256};

pub struct TestIdentity {
    pub root: SigningKeypair,
    pub mls: SigningKeypair,
    pub capability: SigningKeypair,
    pub recovery: SigningKeypair,
    /// Only the root key can be used.
    pub is_locked: bool,
}

impl TestIdentity {
    pub fn new(byte: u8) -> Self {
        Self {
            root: SigningKeypair::from_seed(&[byte; 32]),
            mls: SigningKeypair::from_seed(&[byte.wrapping_add(64); 32]),
            capability: SigningKeypair::from_seed(&[byte.wrapping_add(96); 32]),
            recovery: SigningKeypair::from_seed(&[byte.wrapping_add(128); 32]),
            is_locked: false,
        }
    }

    pub fn root_public(&self) -> SigningPublicKey {
        self.root.public_key()
    }

    pub fn capability_public(&self) -> SigningPublicKey {
        self.capability.public_key()
    }

    fn key(&self, purpose: IdentityPurpose) -> Result<&SigningKeypair, IdentityError> {
        match purpose {
            IdentityPurpose::Root => Ok(&self.root),
            IdentityPurpose::Mls => Ok(&self.mls),
            IdentityPurpose::GroupCapability(_) => Ok(&self.capability),
            IdentityPurpose::GroupRecovery(_) => Ok(&self.recovery),
            IdentityPurpose::Relay => Err(IdentityError::Unavailable),
        }
    }
}

impl SecureIdentity for TestIdentity {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        Ok(self.key(purpose)?.public_key())
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        if self.is_locked && purpose != IdentityPurpose::Root {
            return Err(IdentityError::Unavailable);
        }
        Ok(self.key(purpose)?.sign(message))
    }
}

/// `member`'s keys for a group `creator` is forming.
pub fn member_keys(
    member: &TestIdentity,
    creator: SigningPublicKey,
    group_id: GroupId,
) -> pigeon_core::GroupMemberKeys {
    pigeon_core::GroupMemberKeys::issue(member, creator, group_id).unwrap()
}

/// A deterministic ML-DSA-65 public key standing in for an unrelated party.
pub fn public_key(byte: u8) -> SigningPublicKey {
    SigningKeypair::from_seed(&[byte; 32]).public_key()
}

pub const COORDINATOR: u8 = 60;

pub fn creation(
    group_id: GroupId,
    coordination_id: [u8; 32],
    name: impl Into<String>,
) -> GroupCreationConfig {
    GroupCreationConfig {
        group_id,
        name: name.into(),
        relay_url: "https://relay.example".into(),
        coordinator: CoordinatorBinding::new(
            coordination_id,
            TestIdentity::new(COORDINATOR).root_public(),
        ),
    }
}

pub fn join_material(
    member: &TestIdentity,
    owner: &TestIdentity,
    group_id: GroupId,
    coordination_id: [u8; 32],
    storage: &mut TransactionalOpenMlsStorage,
) -> GroupJoinMaterial {
    GroupJoinMaterial::issue(
        member,
        owner.root_public(),
        group_id,
        coordination_id,
        storage,
    )
    .unwrap()
}

pub struct EngineMember {
    pub identity: TestIdentity,
    pub storage: TransactionalOpenMlsStorage,
    pub group: GroupEngine,
}

impl EngineMember {
    pub fn stage(&mut self, action: pigeon_core::GroupAction) -> PendingMutation {
        self.group
            .stage_candidate(&self.identity, &mut self.storage, action)
            .unwrap()
    }

    pub fn merge(&mut self, commit: &[u8]) -> PolicyEvent {
        self.group
            .merge_canonical(&mut self.storage, commit)
            .unwrap()
    }
}

/// Creates an MLS group owned by `owner` in which every member has joined from the Welcome.
pub fn engine_group<const N: usize>(
    owner: u8,
    members: [u8; N],
    group_id: GroupId,
    coordination_id: [u8; 32],
    name: &str,
) -> (EngineMember, [EngineMember; N]) {
    let owner = TestIdentity::new(owner);
    let mut owner_storage = TransactionalOpenMlsStorage::new();
    let mut joining =
        members.map(|seed| (TestIdentity::new(seed), TransactionalOpenMlsStorage::new()));
    let materials = joining
        .iter_mut()
        .map(|(member, storage)| join_material(member, &owner, group_id, coordination_id, storage))
        .collect();
    let (group, welcome) = GroupEngine::create(
        &owner,
        &mut owner_storage,
        creation(group_id, coordination_id, name),
        materials,
    )
    .unwrap();
    let members = joining.map(|(identity, mut storage)| {
        let group = GroupEngine::join_welcome(&identity, &mut storage, &welcome).unwrap();
        EngineMember {
            identity,
            storage,
            group,
        }
    });
    (
        EngineMember {
            identity: owner,
            storage: owner_storage,
            group,
        },
        members,
    )
}

/// A state store that keeps a checkpoint in parts, writes only the parts said
/// to have changed, and can be told to fail every write. It starts from a
/// checkpoint stored whole if it is given one.
#[derive(Clone, Default)]
pub struct TestStore {
    state: Arc<Mutex<StoreState>>,
}

#[derive(Default)]
struct StoreState {
    checkpoint: Option<StoredCheckpoint>,
    fail_replace: bool,
}

impl TestStore {
    pub fn from_checkpoint(checkpoint: SealedCheckpoint) -> Self {
        let store = Self::default();
        store.state.lock().unwrap().checkpoint = Some(StoredCheckpoint::Whole(checkpoint));
        store
    }

    pub fn set_fail_replace(&self, fail: bool) {
        self.state.lock().unwrap().fail_replace = fail;
    }

    pub fn generation(&self) -> u64 {
        generation(self.state.lock().unwrap().checkpoint.as_ref())
    }
}

fn generation(checkpoint: Option<&StoredCheckpoint>) -> u64 {
    match checkpoint {
        None => 0,
        Some(StoredCheckpoint::Whole(whole)) => whole.generation,
        Some(StoredCheckpoint::Parts { generation, .. }) => *generation,
    }
}

impl StateStore for TestStore {
    fn load(&self) -> Result<Option<StoredCheckpoint>, StorageError> {
        Ok(self.state.lock().unwrap().checkpoint.clone())
    }

    fn replace(
        &mut self,
        expected_generation: u64,
        next: &NextCheckpoint,
    ) -> Result<(), StorageError> {
        let mut state = self.state.lock().unwrap();
        if state.fail_replace {
            return Err(StorageError::Unavailable);
        }
        let current = generation(state.checkpoint.as_ref());
        if current != expected_generation || next.generation() != expected_generation + 1 {
            return Err(StorageError::Conflict);
        }
        let kept: HashMap<_, _> = match state.checkpoint.take() {
            Some(StoredCheckpoint::Parts { parts, .. }) => parts
                .into_iter()
                .map(|part| (part.id, part.bytes))
                .collect(),
            _ => HashMap::new(),
        };
        let parts = next
            .parts()
            .iter()
            .map(|part| {
                let id = part.id();
                let bytes = match kept.get(&id) {
                    Some(kept) if !part.is_changed() => {
                        assert!(*kept == part.encode(), "a changed part was not reported");
                        kept.clone()
                    }
                    _ => part.encode(),
                };
                StoredPart { id, bytes }
            })
            .collect();
        state.checkpoint = Some(StoredCheckpoint::Parts {
            generation: next.generation(),
            main: next.main(),
            parts,
        });
        Ok(())
    }
}

/// The state `stored` holds, with its MLS state in one piece as a checkpoint
/// stored whole has it.
fn whole(stored: StoredCheckpoint) -> wire_proto::ClientCheckpoint {
    let sealed = match stored {
        StoredCheckpoint::Whole(sealed) => sealed,
        StoredCheckpoint::Parts { main, parts, .. } => {
            let main = wire_proto::CheckpointMain::decode(main.as_slice()).unwrap();
            let mut state = main.state.unwrap();
            for part in &parts {
                let part = wire_proto::CheckpointPart::decode(part.bytes.as_slice()).unwrap();
                state.pairwise_contacts.extend(part.contact);
                state.persons.extend(part.person);
                state.mls_states.extend(part.mls);
            }
            NextCheckpoint::new(&Default::default(), &state)
                .whole()
                .unwrap()
        }
    };
    wire_proto::ClientCheckpoint::decode(sealed.bytes.as_slice()).unwrap()
}

pub type TestClient<S = pigeon_core::MemoryStateStore> = PigeonClient<S, TestIdentity>;

pub fn snapshot<S: StateStore>(client: &TestClient<S>) -> wire_proto::ClientSnapshot {
    wire_proto::ClientSnapshot::decode(client.snapshot().unwrap().encode().as_slice()).unwrap()
}

pub fn checkpoint<S: StateStore>(client: &TestClient<S>) -> wire_proto::ClientCheckpoint {
    whole(client.store().load().unwrap().unwrap())
}

/// `state` as a store would hand it to a launching client.
pub fn sealed(state: &wire_proto::ClientCheckpoint) -> SealedCheckpoint {
    let bytes = state.encode_to_vec();
    SealedCheckpoint {
        generation: state.generation,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    }
}

pub fn decode_outbound(item: &pigeon_core::OutboundItem) -> wire_proto::OutboundItem {
    wire_proto::OutboundItem::decode(item.encode().as_slice()).unwrap()
}

pub fn outbound(output: &ClientOutput) -> Vec<wire_proto::OutboundItem> {
    output.outbound.iter().map(decode_outbound).collect()
}

pub fn outbound_of(
    output: &ClientOutput,
    kind: wire_proto::OutboundKind,
) -> wire_proto::OutboundItem {
    outbound(output)
        .into_iter()
        .find(|item| item.kind == kind as i32)
        .unwrap()
}

pub fn event(output: &ClientOutput, index: usize) -> wire_proto::AppEvent {
    wire_proto::AppEvent::decode(output.events[index].encode().as_slice()).unwrap()
}

pub fn group_message_events(output: &ClientOutput) -> Vec<wire_proto::GroupMessageReceived> {
    (0..output.events.len())
        .filter_map(|index| match event(output, index).body? {
            wire_proto::app_event::Body::GroupMessageReceived(received) => Some(received),
            _ => None,
        })
        .collect()
}

pub fn apply_group_entry<S: StateStore>(
    client: &mut TestClient<S>,
    id: &str,
    entry: Vec<u8>,
) -> ClientOutput {
    client
        .execute(ClientCommand::apply_group_message(id, entry).unwrap())
        .unwrap()
}

pub fn created_group_id(output: &ClientOutput) -> GroupId {
    let wire_proto::app_event::Body::GroupCreated(group) = event(output, 0).body.unwrap() else {
        panic!("expected GroupCreated");
    };
    GroupId::from_bytes(group.group_id.try_into().unwrap())
}

pub fn coordinator_submission(output: &ClientOutput) -> wire_proto::GroupCoordinatorSubmission {
    let item = outbound_of(output, wire_proto::OutboundKind::GroupCoordinator);
    wire_proto::GroupCoordinatorSubmission::decode(item.payload.as_slice()).unwrap()
}

pub fn coordinator_candidate(
    submission: &wire_proto::GroupCoordinatorSubmission,
    sequence: u64,
    prior_receipt_hash: [u8; 32],
    coordination_id: [u8; 32],
) -> Vec<u8> {
    coordinator_candidate_signed(
        submission,
        sequence,
        prior_receipt_hash,
        coordination_id,
        &TestIdentity::new(COORDINATOR),
    )
}

pub fn coordinator_candidate_signed(
    submission: &wire_proto::GroupCoordinatorSubmission,
    sequence: u64,
    prior_receipt_hash: [u8; 32],
    coordination_id: [u8; 32],
    coordinator: &TestIdentity,
) -> Vec<u8> {
    let entry_hash: [u8; 32] = Sha256::digest(&submission.candidate).into();
    let transcript = coordinator_receipt_transcript(
        coordination_id,
        sequence,
        prior_receipt_hash,
        submission.claimed_base_epoch,
        entry_hash,
    );
    wire_proto::CoordinatorCandidate {
        receipt: Some(wire_proto::CoordinatorReceipt {
            version: pigeon_core::PROTOCOL_VERSION,
            coordination_id: coordination_id.to_vec(),
            sequence,
            prior_receipt_hash: prior_receipt_hash.to_vec(),
            claimed_base_epoch: submission.claimed_base_epoch,
            entry_hash: entry_hash.to_vec(),
            signature: coordinator.root.sign(&transcript).to_vec(),
        }),
        candidate: submission.candidate.clone(),
    }
    .encode_to_vec()
}

pub fn sequence_submission(
    output: &ClientOutput,
    sequence: u64,
    prior_receipt_hash: [u8; 32],
    coordination_id: [u8; 32],
) -> Vec<u8> {
    coordinator_candidate(
        &coordinator_submission(output),
        sequence,
        prior_receipt_hash,
        coordination_id,
    )
}

pub fn receipt_hash(candidate: &[u8]) -> [u8; 32] {
    CoordinatorReceipt::decode_candidate(candidate)
        .unwrap()
        .0
        .receipt_hash()
}

pub fn apply_candidate<S: StateStore>(
    client: &mut TestClient<S>,
    command_id: &str,
    candidate: Vec<u8>,
) -> ClientOutput {
    client
        .execute(ClientCommand::apply_group_coordinator_candidate(command_id, candidate).unwrap())
        .unwrap()
}

/// An admin's command dissolving `group_id`.
pub fn dissolve(command_id: String, group_id: GroupId) -> ClientCommand {
    let rename = ClientCommand::rename_group(command_id, group_id, "unused").unwrap();
    let mut command = wire_proto::ClientCommand::decode(rename.encode().as_slice()).unwrap();
    let Some(wire_proto::client_command::Body::ChangeGroupPolicy(change)) = &mut command.body
    else {
        panic!("expected a policy change");
    };
    change.kind = wire_proto::GroupPolicyChangeKind::Dissolved as i32;
    change.string_value.clear();
    ClientCommand::decode(&command.encode_to_vec()).unwrap()
}
