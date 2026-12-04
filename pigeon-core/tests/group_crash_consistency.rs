mod common;

use common::fixtures::{
    CreatedGroup, ThreeMemberGroup, create_group_with_members, group_text, three_member_group,
};
use common::{
    COORDINATOR, TestClient, TestIdentity, TestStore, apply_candidate, checkpoint,
    coordinator_candidate_signed, coordinator_submission, created_group_id, decode_outbound, event,
    outbound, outbound_of, receipt_hash, snapshot,
};
use pigeon_core::{
    ClientCommand, Error, GroupCiphertext, GroupMessageOutcome, StateStore, wire_proto,
};
use prost::Message;

#[test]
fn failed_send_checkpoint_releases_no_ciphertext_and_retry_is_durable() {
    let store = TestStore::default();
    let CreatedGroup {
        owner: mut client,
        created,
        ..
    } = create_group_with_members(
        store.clone(),
        [1, 2, 3],
        "create",
        "Birds",
        TestIdentity::new(COORDINATOR).root_public(),
        false,
    );
    let group_id = created_group_id(&created);
    let send = ClientCommand::send_group_text("send-1", group_id, b"hello".to_vec(), "").unwrap();
    let generation = client.checkpoint_generation();

    store.set_fail_replace(true);
    assert!(matches!(
        client.execute(send.clone()),
        Err(Error::Persistence(_))
    ));
    assert_eq!(client.checkpoint_generation(), generation);
    assert_eq!(store.load().unwrap().unwrap().generation, generation);

    store.set_fail_replace(false);
    let output = client.execute(send).unwrap();
    assert_eq!(output.checkpoint_generation, generation + 1);
    assert_eq!(output.events.len(), 2);
    let wire_proto::app_event::Body::GroupMessageReceived(message) =
        event(&output, 0).body.unwrap()
    else {
        panic!("expected sender-local GroupMessageReceived before delivery state");
    };
    assert_eq!(message.body, b"hello");
    assert_eq!(message.sender_identity, TestIdentity::new(1).root_public());
    assert!(matches!(
        event(&output, 1).body,
        Some(wire_proto::app_event::Body::GroupDeliveryChanged(_))
    ));
    assert_eq!(output.outbound.len(), 1);
    let outbound = decode_outbound(&output.outbound[0]);
    assert_eq!(outbound.kind, wire_proto::OutboundKind::GroupMessage as i32);
    assert!(GroupCiphertext::decode(&outbound.payload).is_ok());
    assert_eq!(store.load().unwrap().unwrap().generation, generation + 1);
}

#[test]
fn failed_recovery_checkpoint_releases_no_coordinator_work_and_retry_is_durable() {
    let coordinator = TestIdentity::new(COORDINATOR);
    let replacement_coordinator = TestIdentity::new(61);
    let replacement_coordination_id = [92; 32];
    let store = TestStore::default();
    let CreatedGroup {
        owner: mut client,
        created,
        ..
    } = create_group_with_members(
        store.clone(),
        [21, 22, 23],
        "create-recovery",
        "Recovery Birds",
        coordinator.root_public(),
        false,
    );
    let group_id = created_group_id(&created);
    let coordination_id = outbound_of(&created, wire_proto::OutboundKind::GroupCoordinator)
        .destination
        .as_slice()
        .try_into()
        .unwrap();
    let canonical = coordinator_candidate_signed(
        &coordinator_submission(&created),
        1,
        [0; 32],
        coordination_id,
        &coordinator,
    );
    apply_candidate(&mut client, "anchor-recovery", canonical);
    let generation_before_recovery = client.checkpoint_generation();
    let command = ClientCommand::begin_group_recovery(
        "recover-after-outage",
        group_id,
        "https://replacement-relay.example",
        replacement_coordination_id,
        replacement_coordinator.root_public(),
    )
    .unwrap();

    store.set_fail_replace(true);
    assert!(matches!(
        client.execute(command.clone()),
        Err(Error::Persistence(_))
    ));
    assert_eq!(client.checkpoint_generation(), generation_before_recovery);
    assert_eq!(
        store.load().unwrap().unwrap().generation,
        generation_before_recovery
    );

    store.set_fail_replace(false);
    let recovered = client.execute(command).unwrap();
    assert_eq!(
        recovered.checkpoint_generation,
        generation_before_recovery + 1
    );
    assert!(recovered.events.is_empty());
    assert_eq!(recovered.outbound.len(), 2);
    let kinds: Vec<_> = outbound(&recovered).iter().map(|item| item.kind).collect();
    assert!(kinds.contains(&(wire_proto::OutboundKind::GroupRelayRegistration as i32)));
    assert!(kinds.contains(&(wire_proto::OutboundKind::GroupCoordinator as i32)));
}

#[test]
fn malformed_group_entry_is_durably_rejected_before_next_valid_message() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        bob_store: store,
        group_id,
        ..
    } = three_member_group();
    let valid = group_text(&mut owner, "after-poison", group_id);
    let malformed = ClientCommand::apply_group_message("relay-poison", vec![0xff]).unwrap();

    store.set_fail_replace(true);
    assert!(matches!(
        bob.execute(malformed.clone()),
        Err(Error::Persistence(_))
    ));
    store.set_fail_replace(false);
    let rejected = bob.execute(malformed).unwrap();
    assert_eq!(
        rejected.group_message_outcome,
        GroupMessageOutcome::Rejected
    );
    assert!(rejected.events.is_empty());

    let mut relaunched = TestClient::new(store, TestIdentity::new(22)).unwrap();
    let accepted = relaunched
        .execute(ClientCommand::apply_group_message("relay-valid", valid).unwrap())
        .unwrap();
    assert_eq!(
        accepted.group_message_outcome,
        GroupMessageOutcome::Accepted
    );
    assert_eq!(accepted.events.len(), 1);
}

#[test]
fn distant_future_epoch_is_durably_rejected_before_later_entries() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let valid = group_text(&mut owner, "future-after-epoch", group_id);
    let mut hinted = wire_proto::GroupApplicationCiphertext::decode(valid.as_slice()).unwrap();
    hinted.epoch += pigeon_core::MAX_FUTURE_EPOCHS as u64 + 1;
    let command =
        ClientCommand::apply_group_message("future-dependent", hinted.encode_to_vec()).unwrap();
    let generation = bob.checkpoint_generation();
    let rejected = bob.execute(command).unwrap();
    assert_eq!(
        rejected.group_message_outcome,
        GroupMessageOutcome::Rejected
    );
    assert_eq!(bob.checkpoint_generation(), generation + 1);
}

#[test]
fn buffered_future_message_is_delivered_when_its_epoch_is_merged() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let coordinator = TestIdentity::new(61);
    let owner_snapshot = snapshot(&owner);
    let initial = owner_snapshot
        .pending_outbound
        .iter()
        .find(|item| item.kind == wire_proto::OutboundKind::GroupCoordinator as i32)
        .unwrap();
    let coordination_id: [u8; 32] = initial.destination.as_slice().try_into().unwrap();
    let initial_submission =
        wire_proto::GroupCoordinatorSubmission::decode(initial.payload.as_slice()).unwrap();
    let initial_candidate = coordinator_candidate_signed(
        &initial_submission,
        1,
        [0; 32],
        coordination_id,
        &coordinator,
    );
    let initial_head = receipt_hash(&initial_candidate);
    apply_candidate(&mut owner, "anchor-owner", initial_candidate.clone());
    apply_candidate(&mut bob, "anchor-bob", initial_candidate);

    let changed = owner
        .execute(ClientCommand::rename_group("rename", group_id, "Swifts").unwrap())
        .unwrap();
    let candidate = coordinator_candidate_signed(
        &coordinator_submission(&changed),
        2,
        initial_head,
        coordination_id,
        &coordinator,
    );
    apply_candidate(&mut owner, "merge-owner", candidate.clone());
    let ciphertext = group_text(&mut owner, "after-rename", group_id);
    let early = bob
        .execute(ClientCommand::apply_group_message("early", ciphertext).unwrap())
        .unwrap();
    assert!(early.events.is_empty());
    let merged = apply_candidate(&mut bob, "merge-bob", candidate);
    assert!((0..merged.events.len()).any(|index| {
        matches!(
            event(&merged, index).body,
            Some(wire_proto::app_event::Body::GroupMessageReceived(_))
        )
    }));
    assert!(checkpoint(&bob).buffered_group_messages.is_empty());
}

#[test]
fn unauthenticated_future_message_id_cannot_suppress_another_ciphertext() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let first = group_text(&mut owner, "first-future", group_id);
    let second = group_text(&mut owner, "second-future", group_id);
    let mut first = wire_proto::GroupApplicationCiphertext::decode(first.as_slice()).unwrap();
    let mut second = wire_proto::GroupApplicationCiphertext::decode(second.as_slice()).unwrap();
    first.epoch += 1;
    second.epoch += 1;
    second.message_id = first.message_id.clone();
    bob.execute(ClientCommand::apply_group_message("future-one", first.encode_to_vec()).unwrap())
        .unwrap();
    bob.execute(ClientCommand::apply_group_message("future-two", second.encode_to_vec()).unwrap())
        .unwrap();
    assert_eq!(checkpoint(&bob).buffered_group_messages.len(), 2);
}
