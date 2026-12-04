mod common;

use std::collections::BTreeMap;

use common::fixtures::receive_pairwise_control;
use common::{TestClient, TestIdentity, creation, engine_group, join_material};
use pigeon_core::{
    ClientCommand, GroupAction, GroupApplication, GroupEngine, GroupId, MemoryStateStore,
    ReservedKeyPackage, StateStore, TransactionalOpenMlsStorage, wire_proto,
};
use prost::Message;

const GROUP_ID: GroupId = GroupId::from_bytes([90; 32]);
const COORDINATION_ID: [u8; 32] = [91; 32];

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
    let material = join_material(
        &joiner,
        &owner,
        GROUP_ID,
        COORDINATION_ID,
        &mut joiner_storage,
    );
    let key_package = ReservedKeyPackage::issue(
        &joiner,
        owner.root_public(),
        &mut TransactionalOpenMlsStorage::new(),
    )
    .unwrap()
    .tls_bytes()
    .len();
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
    sizes.insert("2-member KeyPackage (TLS)", key_package);
    sizes.insert("2-member join material", join_material);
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
    let mut breakdown = BTreeMap::new();
    let read_u32 = |bytes: &[u8], at: usize| {
        u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
    };
    let count = read_u32(checkpoint, 1);
    let mut at = 5;
    for _ in 0..count {
        let key_length = read_u32(checkpoint, at);
        let key = &checkpoint[at + 4..at + 4 + key_length];
        at += 4 + key_length;
        let value_length = read_u32(checkpoint, at);
        at += 4 + value_length;
        let label: String = key
            .iter()
            .take_while(|byte| byte.is_ascii_alphabetic())
            .map(|byte| *byte as char)
            .collect();
        *breakdown.entry(format!("  openmls {label}")).or_default() +=
            8 + key_length + value_length;
    }
    breakdown
}

fn engine_128_sizes() -> BTreeMap<String, usize> {
    let owner = TestIdentity::new(200);
    let mut owner_storage = TransactionalOpenMlsStorage::new();
    let materials = (1..128_u8)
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
    let openmls = owner_storage.export_checkpoint().unwrap();
    let mut sizes = BTreeMap::new();
    sizes.insert("128-member policy".into(), group.policy().encode().len());
    sizes.insert("128-member Welcome".into(), welcome.len());
    sizes.insert(
        "128-member owner OpenMLS checkpoint, epoch 1".into(),
        openmls.len(),
    );
    let mut rename_commit = 0;
    for round in 0..9 {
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
        rename_commit = pending.commit().len();
        group
            .merge_canonical(&mut owner_storage, pending.commit())
            .unwrap();
    }
    let openmls = owner_storage.export_checkpoint().unwrap();
    sizes.insert("128-member rename commit".into(), rename_commit);
    sizes.insert(
        format!(
            "128-member owner OpenMLS checkpoint, epoch {}",
            group.epoch()
        ),
        openmls.len(),
    );
    sizes.extend(openmls_breakdown(&openmls));
    sizes
}

#[test]
#[ignore = "measurement; run with --release -- --ignored --nocapture"]
fn print_group_object_sizes() {
    for (name, bytes) in two_member_sizes() {
        println!("{name:<44} {bytes:>12}");
    }
    let started = std::time::Instant::now();
    for (name, bytes) in engine_128_sizes() {
        println!("{name:<44} {bytes:>12}");
    }
    println!("128-member engine run: {:?}", started.elapsed());
}

fn owner_checkpoint_bytes<S: StateStore>(client: &TestClient<S>) -> usize {
    client.store().load().unwrap().unwrap().bytes.len()
}

#[test]
#[ignore = "measurement; run with --release -- --ignored --nocapture"]
fn print_client_checkpoint_for_128_members() {
    let started = std::time::Instant::now();
    let mut owner = TestClient::new(MemoryStateStore::default(), TestIdentity::new(200)).unwrap();
    let mut members: Vec<_> = (1..128_u8)
        .map(|seed| TestClient::new(MemoryStateStore::default(), TestIdentity::new(seed)).unwrap())
        .collect();
    for (index, member) in members.iter_mut().enumerate() {
        common::fixtures::register_pairwise_peers(&mut owner, member, &format!("peer-{index}"));
    }
    let pending = owner
        .execute(
            ClientCommand::create_group(
                "create",
                "Flock",
                (1..128_u8)
                    .map(|seed| TestIdentity::new(seed).root_public())
                    .collect(),
                "https://relay.example",
                TestIdentity::new(common::COORDINATOR).root_public(),
                false,
            )
            .unwrap(),
        )
        .unwrap();
    let mut last = None;
    for (index, member) in members.iter_mut().enumerate() {
        let material = receive_pairwise_control(
            member,
            &format!("material-{index}"),
            &pending.outbound[index],
        );
        last = Some(
            owner
                .execute(
                    ClientCommand::apply_pairwise_control(
                        format!("apply-{index}"),
                        common::decode_outbound(&material.outbound[0]).payload,
                    )
                    .unwrap(),
                )
                .map(|output| output.outbound.len()),
        );
    }
    println!("final apply: {last:?}");
    let checkpoint = common::checkpoint(&owner);
    let pending_outbound: usize = checkpoint
        .pending_outbound
        .iter()
        .map(Message::encoded_len)
        .sum();
    let groups: usize = checkpoint.groups.iter().map(Message::encoded_len).sum();
    println!(
        "owner client checkpoint {:>12}",
        owner_checkpoint_bytes(&owner)
    );
    println!(
        "  openmls_checkpoint    {:>12}",
        checkpoint.openmls_checkpoint.len()
    );
    println!("  groups                {groups:>12}");
    println!("  pending_outbound      {pending_outbound:>12}");
    println!(
        "  pending_outbound kinds {:?}",
        checkpoint
            .pending_outbound
            .iter()
            .map(|item| wire_proto::OutboundKind::try_from(item.kind).unwrap())
            .collect::<Vec<_>>()
            .len()
    );
    println!("client run: {:?}", started.elapsed());
}
