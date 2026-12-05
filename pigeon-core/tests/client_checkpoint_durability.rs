mod common;

use common::fixtures::{
    create_anchored_group, create_group, group_clients, receive_pairwise_control,
};
use common::{
    COORDINATOR, TestClient, TestIdentity, TestStore, apply_candidate, checkpoint,
    coordinator_submission, decode_outbound, event, sequence_submission, snapshot,
};
use pigeon_core::{ClientCommand, Error, MemoryStateStore, StateStore, wire_proto};
use prost::Message;
use sha2::{Digest, Sha256};

fn owner_only_group() -> ClientCommand {
    ClientCommand::create_group(
        "owner-only",
        "Open Event",
        vec![],
        "https://relay.example",
        TestIdentity::new(COORDINATOR).root_public(),
        false,
    )
    .unwrap()
}

#[test]
fn owner_only_group_is_created_and_durable_in_one_transaction() {
    let mut client = TestClient::new(MemoryStateStore::default(), TestIdentity::new(1)).unwrap();
    let command = owner_only_group();
    let output = client.execute(command).unwrap();
    assert_eq!(output.checkpoint_generation, 1);
    assert_eq!(output.outbound.len(), 1);
    assert_eq!(
        decode_outbound(&output.outbound[0]).kind,
        wire_proto::OutboundKind::GroupRelayRegistration as i32
    );
    assert_eq!(output.events.len(), 1);
    let state = checkpoint(&client);
    assert_eq!(state.groups.len(), 1);
    assert!(state.pending_group_creations.is_empty());
}

#[test]
fn snapshot_rebuilds_group_projection_without_advancing_checkpoint() {
    let anchored = create_anchored_group();
    let generation = anchored.owner.checkpoint_generation();

    let snapshot = snapshot(&anchored.owner);

    assert_eq!(snapshot.checkpoint_generation, generation);
    assert_eq!(anchored.owner.checkpoint_generation(), generation);
    assert_eq!(snapshot.groups.len(), 1);
    let group = &snapshot.groups[0];
    assert_eq!(group.group_id, anchored.group_id.as_bytes());
    assert_eq!(group.owner_identity, TestIdentity::new(1).root_public());
    assert_eq!(
        group.admin_identities,
        vec![TestIdentity::new(1).root_public()]
    );
    assert_eq!(group.member_identities.len(), 3);
    assert_eq!(group.name, "Friends");
    assert_eq!(group.relay_url, "https://relay.example");
    assert_eq!(group.coordination_id, anchored.coordination_id);
    assert_eq!(
        group.capability_public_key.len(),
        pigeon_core::SIGNING_PUBLIC_KEY_BYTES
    );
    assert_eq!(group.capability_id.len(), 32);
    assert_eq!(
        group.coordinator_public_key,
        TestIdentity::new(COORDINATOR).root_public()
    );
    assert_eq!(group.epoch, 1);
    assert_eq!(group.policy_revision, 0);
    assert!(!group.mesh_enabled);
    assert!(!group.dissolved);
}

#[test]
fn outbound_effects_remain_in_the_snapshot_until_explicitly_acknowledged() {
    let [mut client, _, _] = group_clients(MemoryStateStore::default(), [1, 2, 3]);
    let output = client.execute(create_group()).unwrap();
    let first = decode_outbound(&output.outbound[0]);

    assert_eq!(snapshot(&client).pending_outbound.len(), 2);

    client
        .execute(
            ClientCommand::acknowledge_effects("ack-first", vec![first.item_id], Vec::new())
                .unwrap(),
        )
        .unwrap();
    assert_eq!(snapshot(&client).pending_outbound.len(), 1);
}

#[test]
fn member_issues_join_material_only_after_its_checkpoint_advances() {
    let [mut creator_client, mut member_client, _] =
        group_clients(MemoryStateStore::default(), [1, 2, 3]);
    let pending = creator_client.execute(create_group()).unwrap();
    let prior_generation = member_client.checkpoint_generation();

    let response =
        receive_pairwise_control(&mut member_client, "member-response", &pending.outbound[0]);

    assert_eq!(response.checkpoint_generation, prior_generation + 1);
    assert_eq!(member_client.checkpoint_generation(), prior_generation + 1);
    assert!(response.events.is_empty());
    assert_eq!(response.outbound.len(), 1);
    let material = decode_outbound(&response.outbound[0]);
    assert_eq!(material.kind, wire_proto::OutboundKind::Pairwise as i32);
    assert_eq!(
        material.destination,
        pigeon_core::mailbox_address(&TestIdentity::new(1).root_public())
    );
    let accepted = receive_pairwise_control(
        &mut creator_client,
        "owner-receives-material",
        &response.outbound[0],
    );
    assert!(accepted.events.is_empty());
}

#[test]
fn policy_change_persists_before_releasing_a_coordinator_submission() {
    let anchored = create_anchored_group();
    let mut client = anchored.owner;
    let group_id = anchored.group_id;
    let prior_generation = client.checkpoint_generation();

    let staged = client
        .execute(ClientCommand::rename_group("rename-1", group_id, "Best Friends").unwrap())
        .unwrap();

    assert_eq!(staged.checkpoint_generation, prior_generation + 1);
    assert!(staged.events.is_empty());
    assert_eq!(staged.outbound.len(), 1);
    assert_eq!(
        decode_outbound(&staged.outbound[0]).kind,
        wire_proto::OutboundKind::GroupCoordinator as i32
    );
    let submission = coordinator_submission(&staged);
    assert_eq!(submission.claimed_base_epoch, 1);
    assert!(!submission.candidate.is_empty());
    assert!(
        client
            .execute(
                ClientCommand::rename_group("rename-while-pending", group_id, "Other").unwrap()
            )
            .is_err()
    );
    assert_eq!(client.checkpoint_generation(), prior_generation + 1);

    let canonical =
        sequence_submission(&staged, 2, anchored.receipt_head, anchored.coordination_id);
    let merged = apply_candidate(&mut client, "rename-receipt", canonical);
    assert_eq!(merged.checkpoint_generation, prior_generation + 2);
    assert!(merged.events.is_empty());
    assert_eq!(merged.outbound.len(), 1);
    let control = decode_outbound(&merged.outbound[0]);
    assert_eq!(
        control.kind,
        wire_proto::OutboundKind::GroupRelayControl as i32
    );
    let acknowledged = client
        .execute(
            ClientCommand::acknowledge_effects(
                "ack-rename-relay-control",
                vec![control.item_id],
                Vec::new(),
            )
            .unwrap(),
        )
        .unwrap();
    let wire_proto::app_event::Body::GroupPolicyChanged(change) =
        event(&acknowledged, 0).body.unwrap()
    else {
        panic!("expected canonical policy event");
    };
    assert_eq!(
        change.kind,
        wire_proto::GroupPolicyChangeKind::NameChanged as i32
    );
    assert_eq!(change.name, "Best Friends");
    assert_eq!(change.epoch, 2);
    assert_eq!(change.policy_revision, 1);
}

#[test]
fn invalid_sequenced_group_message_is_durably_classified() {
    let anchored = create_anchored_group();
    let mut owner = anchored.owner;
    let generation = owner.checkpoint_generation();
    let command =
        || ClientCommand::apply_group_message("relay-group-sequence-2", vec![0xff, 0x00, 0x01]);

    let rejected = owner.execute(command().unwrap()).unwrap();

    assert!(rejected.events.is_empty());
    assert!(rejected.outbound.is_empty());
    assert_eq!(owner.checkpoint_generation(), generation + 1);
    let replay = owner.execute(command().unwrap()).unwrap();
    assert!(replay.events.is_empty());
    assert!(replay.outbound.is_empty());
    assert_eq!(owner.checkpoint_generation(), generation + 1);
}

#[test]
fn failed_checkpoint_releases_no_event_or_outbound() {
    let store = MemoryStateStore::failing_on_replace();
    let mut client = TestClient::new(store, TestIdentity::new(1)).unwrap();

    let error = client.execute(owner_only_group()).unwrap_err();

    assert!(matches!(error, Error::Persistence(_)));
    assert_eq!(client.checkpoint_generation(), 0);
    assert!(client.store().load().unwrap().is_none());
}

#[test]
fn checkpoint_rejects_unbounded_idempotency_history() {
    let mut client = TestClient::new(MemoryStateStore::default(), TestIdentity::new(1)).unwrap();
    client
        .execute(
            ClientCommand::acknowledge_effects("seed-checkpoint", Vec::new(), Vec::new()).unwrap(),
        )
        .unwrap();
    let mut state = checkpoint(&client);
    state.applied_command_ids = (0..=pigeon_core::MAX_PENDING_OUTBOUND_ENTRIES)
        .map(|index| format!("command-{index}"))
        .collect();
    let bytes = state.encode_to_vec();
    let oversized = pigeon_core::SealedCheckpoint {
        generation: state.generation,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    };

    let result = TestClient::new(TestStore::from_checkpoint(oversized), TestIdentity::new(1));

    assert!(matches!(
        result,
        Err(Error::Persistence(pigeon_core::StorageError::Corrupt))
    ));
}

#[test]
fn output_is_released_only_after_the_checkpoint_advances() {
    let [mut client, _, _] = group_clients(MemoryStateStore::default(), [1, 2, 3]);
    let previous_generation = client.checkpoint_generation();

    let output = client.execute(create_group()).unwrap();

    assert_eq!(output.checkpoint_generation, previous_generation + 1);
    assert!(output.events.is_empty());
    assert_eq!(output.outbound.len(), 2);
    assert_eq!(client.checkpoint_generation(), previous_generation + 1);
    assert_eq!(
        client.store().load().unwrap().unwrap().generation,
        previous_generation + 1
    );
}

fn reload_with_policy_byte_flipped(
    owner: &TestClient,
    flip: Option<usize>,
) -> TestClient<TestStore> {
    let mut state = checkpoint(owner);
    if let Some(index) = flip {
        state.groups[0].policy[index] ^= 1;
    }
    let bytes = state.encode_to_vec();
    let sealed = pigeon_core::SealedCheckpoint {
        generation: state.generation,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    };
    TestClient::new(TestStore::from_checkpoint(sealed), TestIdentity::new(1)).unwrap()
}

#[test]
fn a_tampered_stored_policy_is_refused_on_every_snapshot() {
    let anchored = create_anchored_group();
    let policy_len = checkpoint(&anchored.owner).groups[0].policy.len();
    let intact = reload_with_policy_byte_flipped(&anchored.owner, None);
    assert_eq!(snapshot(&intact), snapshot(&anchored.owner));

    let tampered = reload_with_policy_byte_flipped(&anchored.owner, Some(policy_len - 1));

    assert!(tampered.snapshot().is_err());
    assert!(tampered.snapshot().is_err());
}

#[test]
fn repeated_snapshots_of_one_generation_are_identical() {
    let anchored = create_anchored_group();

    let first = snapshot(&anchored.owner);
    let second = snapshot(&anchored.owner);

    assert_eq!(first, second);
    assert_eq!(
        first.checkpoint_generation,
        anchored.owner.checkpoint_generation()
    );
}
