//! Byte sizes of group objects on suite 0x0051, and the 128-member budget.
//!
//! `cargo test --release -p pigeon-core --test group_sizes -- --ignored
//! --nocapture` prints every size. `scripts/check.sh` runs the budget test.

mod common;

use std::collections::BTreeMap;

use common::{TestIdentity, creation, engine_group, join_material, member_keys};
use pigeon_core::{
    GroupAction, GroupApplication, GroupEngine, GroupId, MAX_GROUP_MEMBERS, MAX_MLS_OBJECT_BYTES,
    PROTOCOL_VERSION, ReservedKeyPackage, TransactionalOpenMlsStorage, wire_proto,
};
use prost::Message;

const GROUP_ID: GroupId = GroupId::from_bytes([90; 32]);
const COORDINATION_ID: [u8; 32] = [91; 32];
/// Commits after creation: enough for OpenMLS to hold its full eight past
/// epochs, the steady state every later save writes.
const STEADY_STATE_COMMITS: usize = 9;
/// The owner's client checkpoint for a full group in steady state. Measured
/// 7,256,161 bytes; the budget leaves about 10% headroom.
const STEADY_STATE_CHECKPOINT_BUDGET: usize = 8_000_000;
/// The owner's client checkpoint right after creating a full group. Measured
/// 3,732,189 bytes.
const FRESH_CHECKPOINT_BUDGET: usize = 5_000_000;

fn two_member_sizes() -> BTreeMap<&'static str, usize> {
    let owner = TestIdentity::new(1);
    let joiner = TestIdentity::new(2);
    let mut owner_storage = TransactionalOpenMlsStorage::new();
    let mut joiner_storage = TransactionalOpenMlsStorage::new();
    let (mut group, _) = GroupEngine::create(
        &owner,
        &mut owner_storage,
        creation(GROUP_ID, COORDINATION_ID, "Pair"),
        Vec::new(),
    )
    .unwrap();
    let key_package = ReservedKeyPackage::issue(
        &joiner,
        owner.root_public(),
        &member_keys(&joiner, owner.root_public(), GROUP_ID),
        &mut TransactionalOpenMlsStorage::new(),
    )
    .unwrap()
    .tls_bytes()
    .len();
    let material = join_material(
        &joiner,
        &owner,
        GROUP_ID,
        COORDINATION_ID,
        &mut joiner_storage,
    );
    let join_material = material.encode().len();
    let addition = group
        .stage_candidate(
            &owner,
            &mut owner_storage,
            GroupAction::Add {
                actor: owner.root_public(),
                member_keys: Box::new(material.member_keys()),
            },
            Some(material),
        )
        .unwrap();
    let mut sizes = BTreeMap::new();
    sizes.insert("KeyPackage (TLS)", key_package);
    sizes.insert("join material (KeyPackage + member keys)", join_material);
    sizes.insert("2-member add commit", addition.commit().len());
    sizes.insert("2-member Welcome", addition.welcome().unwrap().len());

    let (mut alice, [_bob]) = engine_group(3, [4], GROUP_ID, COORDINATION_ID, "Pair");
    let ciphertext = alice
        .group
        .encrypt_application(
            &alice.identity,
            &mut alice.storage,
            GroupApplication::text(vec![b'x'; 21], None, 1),
        )
        .unwrap();
    sizes.insert("application message (21 B text)", ciphertext.encode().len());
    sizes
}

/// Splits an OpenMLS checkpoint into bytes per storage label.
fn openmls_breakdown(checkpoint: &[u8]) -> BTreeMap<String, usize> {
    let read_u32 =
        |at: usize| u32::from_be_bytes(checkpoint[at..at + 4].try_into().unwrap()) as usize;
    let mut breakdown = BTreeMap::new();
    let mut at = 5;
    for _ in 0..read_u32(1) {
        let key_length = read_u32(at);
        let label: String = checkpoint[at + 4..at + 4 + key_length]
            .iter()
            .take_while(|byte| byte.is_ascii_alphabetic())
            .map(|byte| *byte as char)
            .collect();
        at += 4 + key_length;
        let value_length = read_u32(at);
        at += 4 + value_length;
        *breakdown.entry(format!("  OpenMLS {label}")).or_default() +=
            8 + key_length + value_length;
    }
    breakdown
}

/// The owner's checkpoint as the client stores it for one group: the OpenMLS
/// checkpoint and the stored group record. Pairwise state and pending effects
/// are left out.
fn client_checkpoint_bytes(group: &GroupEngine, openmls_checkpoint: Vec<u8>) -> usize {
    let policy = group.policy();
    wire_proto::ClientCheckpoint {
        version: PROTOCOL_VERSION,
        generation: 1,
        openmls_checkpoint,
        groups: vec![wire_proto::StoredGroup {
            group_id: GROUP_ID.as_bytes().to_vec(),
            owner_identity: policy.owner().to_vec(),
            name: policy.name().to_owned(),
            relay_url: policy.relay_url().to_owned(),
            mesh_enabled: policy.mesh_enabled(),
            epoch: group.epoch(),
            policy_revision: policy.revision(),
            policy: policy.encode(),
            coordinator_chain: [
                policy.coordination_id().as_slice(),
                policy.coordinator_public_key().as_slice(),
            ]
            .concat(),
        }],
        ..Default::default()
    }
    .encoded_len()
}

struct FullGroup {
    welcome: usize,
    policy: usize,
    rename_commit: usize,
    fresh_openmls: usize,
    fresh_client: usize,
    steady_openmls: Vec<u8>,
    steady_client: usize,
}

fn full_group() -> FullGroup {
    let owner = TestIdentity::new(200);
    let mut owner_storage = TransactionalOpenMlsStorage::new();
    let materials = (1..MAX_GROUP_MEMBERS as u8)
        .map(|byte| {
            join_material(
                &TestIdentity::new(byte),
                &owner,
                GROUP_ID,
                COORDINATION_ID,
                &mut TransactionalOpenMlsStorage::new(),
            )
        })
        .collect();
    let (mut group, welcome) = GroupEngine::create(
        &owner,
        &mut owner_storage,
        creation(GROUP_ID, COORDINATION_ID, "Flock"),
        materials,
    )
    .unwrap();
    assert_eq!(group.policy().members().len(), MAX_GROUP_MEMBERS);
    let fresh_openmls = owner_storage.export_checkpoint().unwrap();
    let fresh_client = client_checkpoint_bytes(&group, fresh_openmls.clone());
    let mut rename_commit = 0;
    for round in 0..STEADY_STATE_COMMITS {
        let pending = group
            .stage_candidate(
                &owner,
                &mut owner_storage,
                GroupAction::Rename {
                    actor: owner.root_public(),
                    name: format!("Flock {round}"),
                },
                None,
            )
            .unwrap();
        rename_commit = rename_commit.max(pending.commit().len());
        group
            .merge_canonical(&mut owner_storage, pending.commit())
            .unwrap();
    }
    let steady_openmls = owner_storage.export_checkpoint().unwrap();
    FullGroup {
        welcome: welcome.len(),
        policy: group.policy().encode().len(),
        rename_commit,
        fresh_openmls: fresh_openmls.len(),
        fresh_client,
        steady_client: client_checkpoint_bytes(&group, steady_openmls.clone()),
        steady_openmls,
    }
}

#[test]
#[ignore = "measurement; run with --release -- --ignored --nocapture"]
fn print_group_object_sizes() {
    for (name, bytes) in two_member_sizes() {
        println!("{name:<48} {bytes:>12}");
    }
    let started = std::time::Instant::now();
    let full = full_group();
    let elapsed = started.elapsed();
    for (name, bytes) in [
        ("128-member Welcome", full.welcome),
        ("128-member stored policy", full.policy),
        (
            "128-member rename commit (largest of 9)",
            full.rename_commit,
        ),
        (
            "128-member owner OpenMLS checkpoint, fresh",
            full.fresh_openmls,
        ),
        (
            "128-member owner client checkpoint, fresh",
            full.fresh_client,
        ),
        (
            "128-member owner OpenMLS checkpoint, steady",
            full.steady_openmls.len(),
        ),
        (
            "128-member owner client checkpoint, steady",
            full.steady_client,
        ),
    ] {
        println!("{name:<48} {bytes:>12}");
    }
    for (name, bytes) in openmls_breakdown(&full.steady_openmls) {
        println!("{name:<48} {bytes:>12}");
    }
    println!("128-member build and {STEADY_STATE_COMMITS} commits: {elapsed:?}");
}

#[test]
#[ignore = "builds a 128-member group; scripts/check.sh runs it in release"]
fn a_full_group_stays_within_its_size_budget() {
    let full = full_group();

    assert!(full.welcome < MAX_MLS_OBJECT_BYTES, "{}", full.welcome);
    assert!(full.rename_commit < MAX_MLS_OBJECT_BYTES / 16);
    assert!(
        full.fresh_client <= FRESH_CHECKPOINT_BUDGET,
        "{}",
        full.fresh_client
    );
    assert!(
        full.steady_client <= STEADY_STATE_CHECKPOINT_BUDGET,
        "{}",
        full.steady_client
    );
}
