mod common;

use common::fixtures::{
    create_anchored_group, create_group, create_group_with_dave, group_clients,
    receive_pairwise_control, register_pairwise_peers,
};
use common::welcome::{deposit_welcome, join_from_notice};
use common::{
    COORDINATOR, TestClient, TestIdentity, apply_candidate, checkpoint, coordinator_submission,
    decode_outbound, event, outbound, outbound_of, receipt_hash, sequence_submission, snapshot,
};
use pigeon_core::{
    ClientCommand, ClientOutput, Error, GroupId, GroupJoinMaterial, GroupMutationCandidate,
    GroupRelayControl, GroupRelayControlKind, GroupRelayRegistration, MemoryStateStore,
    TransactionalOpenMlsStorage, wire_proto,
};

fn acknowledge_relay_control(
    client: &mut TestClient,
    command_id: &str,
    output: &ClientOutput,
) -> (GroupRelayControl, wire_proto::GroupPolicyChanged) {
    let item = outbound_of(output, wire_proto::OutboundKind::GroupRelayControl);
    let control = GroupRelayControl::decode(&item.payload).unwrap();
    let acknowledged = client
        .execute(
            ClientCommand::acknowledge_effects(command_id, vec![item.item_id], Vec::new()).unwrap(),
        )
        .unwrap();
    assert_eq!(acknowledged.events.len(), 1);
    let wire_proto::app_event::Body::GroupPolicyChanged(change) =
        event(&acknowledged, 0).body.unwrap()
    else {
        panic!("expected policy event");
    };
    (control, change)
}

fn grants_dave(control: &GroupRelayControl) -> bool {
    control
        .capabilities()
        .iter()
        .any(|capability| capability.public_key() == TestIdentity::new(4).capability_public())
}

fn clear_pending_effects(client: &mut TestClient, command_id: &str) {
    let pending = snapshot(client)
        .pending_outbound
        .into_iter()
        .map(|item| item.item_id)
        .collect();
    client
        .execute(ClientCommand::acknowledge_effects(command_id, pending, Vec::new()).unwrap())
        .unwrap();
}

#[test]
fn final_join_material_atomically_creates_the_real_mls_group() {
    let [mut client, mut bob, mut carol] = group_clients(MemoryStateStore::default(), [1, 2, 3]);

    let pending = client.execute(create_group()).unwrap();
    assert!(pending.events.is_empty());
    assert_eq!(pending.outbound.len(), 2);
    let bob_material = receive_pairwise_control(&mut bob, "bob-material", &pending.outbound[0]);
    let carol_material =
        receive_pairwise_control(&mut carol, "carol-material", &pending.outbound[1]);

    let one = receive_pairwise_control(&mut client, "command-2", &bob_material.outbound[0]);
    assert!(one.events.is_empty());
    assert!(one.outbound.is_empty());

    let created = receive_pairwise_control(&mut client, "command-3", &carol_material.outbound[0]);
    assert_eq!(
        created.checkpoint_generation,
        pending.checkpoint_generation + 2
    );
    assert_eq!(created.events.len(), 1);
    assert_eq!(created.outbound.len(), 3);
    let wire_proto::app_event::Body::GroupCreated(group) = event(&created, 0).body.unwrap() else {
        panic!("final join material must emit GroupCreated");
    };
    assert_eq!(group.owner_identity, TestIdentity::new(1).root_public());
    assert_eq!(group.name, "Friends");
    assert_eq!(group.epoch, 1);
    assert_eq!(group.policy_revision, 0);
    let outbound = outbound(&created);
    let registration_item = outbound
        .iter()
        .find(|item| item.item_id.ends_with(":register"))
        .unwrap();
    assert_eq!(
        registration_item.kind,
        wire_proto::OutboundKind::GroupRelayRegistration as i32
    );
    let registration = GroupRelayRegistration::decode(&registration_item.payload).unwrap();
    registration.verify().unwrap();
    assert_eq!(registration.capabilities().len(), 3);
    assert_eq!(
        registration
            .capabilities()
            .iter()
            .filter(|capability| capability.can_control())
            .count(),
        1
    );
    let coordinator = outbound
        .iter()
        .find(|item| item.item_id.ends_with(":coordinate"))
        .unwrap();
    assert_eq!(
        coordinator.kind,
        wire_proto::OutboundKind::GroupCoordinator as i32
    );
    assert_ne!(coordinator.payload, registration_item.payload);
    assert_eq!(
        client.checkpoint_generation(),
        created.checkpoint_generation
    );
}

#[test]
fn one_join_material_cannot_fill_two_group_drafts() {
    let [mut client, mut bob, _] = group_clients(MemoryStateStore::default(), [1, 2, 3]);
    let mut bob_storage = TransactionalOpenMlsStorage::new();
    client.execute(create_group()).unwrap();
    let state = checkpoint(&client);
    let draft = &state.pending_group_creations[0];
    let bob_material = GroupJoinMaterial::issue(
        &TestIdentity::new(2),
        TestIdentity::new(1).root_public(),
        GroupId::from_bytes(draft.group_id.as_slice().try_into().unwrap()),
        draft.coordination_id.as_slice().try_into().unwrap(),
        &mut bob_storage,
    )
    .unwrap();
    client
        .execute(
            ClientCommand::create_group(
                "other-group",
                "Other Friends",
                vec![
                    TestIdentity::new(2).root_public(),
                    TestIdentity::new(3).root_public(),
                ],
                "https://relay.example",
                TestIdentity::new(COORDINATOR).root_public(),
                false,
            )
            .unwrap(),
        )
        .unwrap();
    let mut wrap_material = |command_id: &str| {
        bob.execute(
            ClientCommand::send_pairwise_control(
                command_id,
                TestIdentity::new(1).root_public(),
                wire_proto::OutboundKind::GroupJoinMaterial,
                bob_material.encode(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    let first_wrapped = wrap_material("first-wrapper");
    receive_pairwise_control(&mut client, "first-response", &first_wrapped.outbound[0]);
    let generation = client.checkpoint_generation();

    let replay_wrapped = wrap_material("second-wrapper");
    let replay = client.execute(
        ClientCommand::apply_pairwise_control(
            "replayed-response",
            decode_outbound(&replay_wrapped.outbound[0]).payload,
        )
        .unwrap(),
    );

    assert!(matches!(replay, Err(Error::InvalidSignature)));
    assert_eq!(client.checkpoint_generation(), generation);
}

#[test]
fn membership_changes_release_relay_controls_and_welcome_only_after_canonical_merge() {
    let anchored = create_anchored_group();
    let mut owner = anchored.owner;
    let group_id = anchored.group_id;
    let coordination_id = anchored.coordination_id;
    let dave_identity = TestIdentity::new(4).root_public();
    let mut dave = TestClient::new(MemoryStateStore::default(), TestIdentity::new(4)).unwrap();
    register_pairwise_peers(&mut owner, &mut dave, "membership-dave");
    let invited = owner
        .execute(ClientCommand::add_group_member("invite-dave", group_id, dave_identity).unwrap())
        .unwrap();
    assert!(invited.events.is_empty());
    assert_eq!(invited.outbound.len(), 1);
    let request = decode_outbound(&invited.outbound[0]);
    assert_eq!(request.kind, wire_proto::OutboundKind::Pairwise as i32);
    assert_eq!(
        request.destination,
        pigeon_core::mailbox_address(&dave_identity)
    );

    let response = receive_pairwise_control(&mut dave, "dave-material", &invited.outbound[0]);
    let staged = receive_pairwise_control(&mut owner, "apply-dave-material", &response.outbound[0]);
    assert!(staged.events.is_empty());
    assert_eq!(staged.outbound.len(), 1);
    let canonical = sequence_submission(&staged, 2, anchored.receipt_head, coordination_id);
    let second_receipt_head = receipt_hash(&canonical);
    let prior_capability_id = snapshot(&owner).groups[0].capability_id.clone();

    let merged = apply_candidate(&mut owner, "merge-dave", canonical);
    assert!(merged.events.is_empty());
    assert_eq!(merged.outbound.len(), 2);
    let control = GroupRelayControl::decode(
        &outbound_of(&merged, wire_proto::OutboundKind::GroupRelayControl).payload,
    )
    .unwrap();
    assert_eq!(control.kind(), GroupRelayControlKind::ReplaceAll);
    assert!(grants_dave(&control));
    assert_eq!(
        snapshot(&owner).groups[0].capability_id,
        prior_capability_id
    );

    let (_, change) = acknowledge_relay_control(&mut owner, "ack-add-relay-control", &merged);
    assert_eq!(
        change.kind,
        wire_proto::GroupPolicyChangeKind::MemberAdded as i32
    );
    assert_eq!(change.subject_identity, dave_identity);
    assert_ne!(
        snapshot(&owner).groups[0].capability_id,
        prior_capability_id
    );

    let (welcome, released) = deposit_welcome(&mut owner, "deposit-dave");
    let joined = join_from_notice(&mut dave, &dave_identity, "join-dave", &released, &welcome);
    assert_eq!(joined.events.len(), 1);

    let staged_remove = owner
        .execute(
            ClientCommand::remove_group_member("remove-dave", group_id, dave_identity).unwrap(),
        )
        .unwrap();
    assert!(staged_remove.events.is_empty());
    let canonical_remove =
        sequence_submission(&staged_remove, 3, second_receipt_head, coordination_id);
    let removed = apply_candidate(&mut owner, "merge-remove", canonical_remove);
    assert!(removed.events.is_empty());
    let (revoke, change) =
        acknowledge_relay_control(&mut owner, "ack-remove-relay-control", &removed);
    assert_eq!(revoke.kind(), GroupRelayControlKind::ReplaceAll);
    assert!(!grants_dave(&revoke));
    assert_eq!(
        change.kind,
        wire_proto::GroupPolicyChangeKind::MemberRemoved as i32
    );
}

#[test]
fn ordinary_member_leave_is_committed_by_an_online_admin() {
    let group = create_group_with_dave();
    let mut owner = group.owner;
    let mut dave = group.dave;
    clear_pending_effects(&mut owner, "clear-owner-fixture-effects");
    clear_pending_effects(&mut dave, "clear-dave-fixture-effects");
    let owner_card = owner.contact_card("Owner", Vec::new()).unwrap();
    let dave_card = dave.contact_card("Dave", Vec::new()).unwrap();
    owner
        .execute(
            ClientCommand::register_pairwise_contact(
                "owner-registers-dave",
                dave_card,
                "https://dave-relay.example",
            )
            .unwrap(),
        )
        .unwrap();
    dave.execute(
        ClientCommand::register_pairwise_contact(
            "dave-registers-owner",
            owner_card,
            "https://owner-relay.example",
        )
        .unwrap(),
    )
    .unwrap();

    let proposed = dave
        .execute(ClientCommand::leave_group("dave-leaves", group.group_id).unwrap())
        .unwrap();
    assert!(proposed.events.is_empty());
    assert_eq!(proposed.outbound.len(), 1);
    let proposal = decode_outbound(&proposed.outbound[0]);
    assert_eq!(proposal.kind, wire_proto::OutboundKind::Pairwise as i32);
    assert_eq!(
        proposal.destination,
        pigeon_core::mailbox_address(&TestIdentity::new(1).root_public())
    );
    assert!(snapshot(&dave).groups[0].local_leave_pending);

    let staged = owner
        .execute(
            ClientCommand::apply_pairwise_control("owner-commits-leave", proposal.payload).unwrap(),
        )
        .unwrap();
    assert!(staged.events.is_empty());
    assert_eq!(staged.outbound.len(), 1);
    let submission = coordinator_submission(&staged);
    let mutation = GroupMutationCandidate::decode(&submission.candidate).unwrap();
    assert_eq!(mutation.proposals().len(), 1);

    let canonical =
        common::coordinator_candidate(&submission, 3, group.receipt_head, group.coordination_id);
    let merged = apply_candidate(&mut owner, "merge-dave-leave", canonical.clone());
    assert!(merged.events.is_empty());
    let (revoke, change) =
        acknowledge_relay_control(&mut owner, "ack-leave-relay-control", &merged);
    assert_eq!(revoke.kind(), GroupRelayControlKind::ReplaceAll);
    assert!(!grants_dave(&revoke));
    assert_eq!(
        change.kind,
        wire_proto::GroupPolicyChangeKind::MemberLeft as i32
    );
    assert_eq!(change.subject_identity, TestIdentity::new(4).root_public());
    let departed = apply_candidate(&mut dave, "observe-own-leave", canonical);
    assert_eq!(departed.events.len(), 1);
    assert!(departed.outbound.is_empty());
    assert!(!snapshot(&dave).groups[0].local_leave_pending);
}

#[test]
fn an_admin_confirms_the_relay_capability_it_still_holds_while_its_control_is_in_flight() {
    let anchored = create_anchored_group();
    let mut owner = anchored.owner;
    let dave_identity = TestIdentity::new(4).root_public();
    let mut dave = TestClient::new(MemoryStateStore::default(), TestIdentity::new(4)).unwrap();
    register_pairwise_peers(&mut owner, &mut dave, "confirm-dave");
    let invited = owner
        .execute(
            ClientCommand::add_group_member("confirm-invite", anchored.group_id, dave_identity)
                .unwrap(),
        )
        .unwrap();
    let material = receive_pairwise_control(&mut dave, "confirm-material", &invited.outbound[0]);
    let staged = receive_pairwise_control(&mut owner, "confirm-apply", &material.outbound[0]);
    let canonical =
        sequence_submission(&staged, 2, anchored.receipt_head, anchored.coordination_id);
    apply_candidate(&mut owner, "confirm-merge", canonical);
    let held = snapshot(&owner).groups[0].capability_id.clone();

    let confirmed = owner.execute(
        ClientCommand::confirm_group_relay_authorization(
            "confirm-held",
            anchored.group_id,
            held.try_into().unwrap(),
        )
        .unwrap(),
    );

    assert!(confirmed.is_ok(), "{confirmed:?}");
    assert!(
        checkpoint(&owner)
            .deferred_events
            .iter()
            .all(|deferred| !deferred.active_capability_id.is_empty()),
        "the admin's events still wait for its relay control"
    );
}

#[test]
fn effects_of_the_longest_command_id_can_be_acknowledged() {
    let anchored = create_anchored_group();
    let mut owner = anchored.owner;
    let longest = format!("rename:{}", "a".repeat(121));

    let renamed = owner
        .execute(ClientCommand::rename_group(longest, anchored.group_id, "Renamed").unwrap())
        .unwrap();

    let ids: Vec<_> = outbound(&renamed)
        .into_iter()
        .map(|item| item.item_id)
        .collect();
    assert!(!ids.is_empty());
    assert!(ids.iter().all(|id| id.len() <= 128), "{ids:?}");
    owner
        .execute(
            ClientCommand::acknowledge_effects("ack-longest", ids.clone(), Vec::new()).unwrap(),
        )
        .unwrap();
    assert!(
        snapshot(&owner)
            .pending_outbound
            .iter()
            .all(|item| !ids.contains(&item.item_id))
    );
}
