mod common;

use common::fixtures::{GroupWithDave, create_anchored_group, create_group_with_dave};
use common::{
    TestClient, TestIdentity, apply_candidate, checkpoint, coordinator_candidate_signed,
    coordinator_submission, event, outbound, outbound_of, receipt_hash, sequence_submission,
    snapshot,
};
use pigeon_core::{
    ClientCommand, CoordinatorBinding, GroupId, GroupMutationCandidate, GroupRelayRegistration,
    PigeonGroupPolicy, RecoveryCertificate, RecoveryEndorsement, RecoveryProposal, wire_proto,
};

/// Promotes Dave on the owner and returns the sequenced candidate for Dave to merge.
fn promote_dave(group: &mut GroupWithDave, command_id: &str) -> Vec<u8> {
    let promotion = group
        .owner
        .execute(
            ClientCommand::promote_group_admin(
                command_id,
                group.group_id,
                TestIdentity::new(4).root_public(),
            )
            .unwrap(),
        )
        .unwrap();
    let promoted = sequence_submission(&promotion, 3, group.receipt_head, group.coordination_id);
    apply_candidate(
        &mut group.owner,
        &format!("owner-merges-{command_id}"),
        promoted.clone(),
    );
    promoted
}

fn begin_recovery(
    client: &mut TestClient,
    command_id: &str,
    group_id: GroupId,
    relay_url: &str,
    coordination_id: [u8; 32],
    coordinator: u8,
) -> pigeon_core::ClientOutput {
    client
        .execute(
            ClientCommand::begin_group_recovery(
                command_id,
                group_id,
                relay_url,
                coordination_id,
                TestIdentity::new(coordinator).root_public(),
            )
            .unwrap(),
        )
        .unwrap()
}

fn rename(group: &mut GroupWithDave, command_id: &str, sequence: u64, prior: [u8; 32]) {
    let rename = group
        .owner
        .execute(ClientCommand::rename_group(command_id, group.group_id, "Birds Two").unwrap())
        .unwrap();
    let renamed = sequence_submission(&rename, sequence, prior, group.coordination_id);
    apply_candidate(&mut group.owner, &format!("merge-{command_id}"), renamed);
}

#[test]
fn recovery_certificate_moves_coordination_without_the_owner_relay() {
    let anchored = create_anchored_group();
    let mut owner = anchored.owner;
    let state = checkpoint(&owner);
    let policy = PigeonGroupPolicy::decode(&state.groups[0].policy).unwrap();
    let replacement_coordination_id = [77; 32];
    let replacement_coordinator = TestIdentity::new(61);
    let proposal = RecoveryProposal::new(
        &policy,
        state.groups[0].epoch,
        anchored.receipt_head,
        "https://replacement-relay.example",
        CoordinatorBinding::new(
            replacement_coordination_id,
            replacement_coordinator.root_public(),
        ),
    )
    .unwrap();
    let certificate = RecoveryCertificate::new(
        proposal.clone(),
        vec![RecoveryEndorsement::sign(&proposal, &TestIdentity::new(1)).unwrap()],
    )
    .unwrap();
    let encoded_certificate = certificate.encode();

    let staged = owner
        .execute(ClientCommand::recover_group("recover", encoded_certificate.clone()).unwrap())
        .unwrap();
    assert!(staged.events.is_empty());
    assert_eq!(staged.outbound.len(), 2);
    let registration = outbound_of(&staged, wire_proto::OutboundKind::GroupRelayRegistration);
    assert_eq!(registration.destination, replacement_coordination_id);
    GroupRelayRegistration::decode(&registration.payload).unwrap();
    let submission = coordinator_submission(&staged);
    let mutation = GroupMutationCandidate::decode(&submission.candidate).unwrap();
    assert_eq!(
        mutation.recovery_certificate(),
        Some(encoded_certificate.as_slice())
    );
    let forged = coordinator_candidate_signed(
        &submission,
        1,
        [0; 32],
        replacement_coordination_id,
        &TestIdentity::new(common::COORDINATOR),
    );
    let before_forgery = owner.snapshot().unwrap().encode();
    assert!(
        owner
            .execute(
                ClientCommand::apply_group_coordinator_candidate("reject-forged-recovery", forged)
                    .unwrap(),
            )
            .is_err()
    );
    assert_eq!(owner.snapshot().unwrap().encode(), before_forgery);
    let canonical = coordinator_candidate_signed(
        &submission,
        1,
        [0; 32],
        replacement_coordination_id,
        &replacement_coordinator,
    );
    let merged = apply_candidate(&mut owner, "merge-recovery", canonical.clone());
    assert!(merged.events.is_empty());

    let replayed = apply_candidate(&mut owner, "replay-recovery", canonical);
    assert!(replayed.events.is_empty());
    assert!(replayed.outbound.is_empty());

    let snapshot = snapshot(&owner);
    let group = &snapshot.groups[0];
    assert_eq!(group.relay_url, "https://replacement-relay.example");
    assert_eq!(group.coordination_id, replacement_coordination_id);
    let capability_id: [u8; 32] = group.capability_id.as_slice().try_into().unwrap();
    let confirmed = owner
        .execute(
            ClientCommand::confirm_group_relay_authorization(
                "confirm-recovered-relay",
                anchored.group_id,
                capability_id,
            )
            .unwrap(),
        )
        .unwrap();
    let wire_proto::app_event::Body::GroupPolicyChanged(change) =
        event(&confirmed, 0).body.unwrap()
    else {
        panic!("expected relay-changed recovery event");
    };
    assert_eq!(
        change.kind,
        wire_proto::GroupPolicyChangeKind::RelayChanged as i32
    );
}

#[test]
fn promoted_admin_recovers_and_broadcasts_while_owner_is_offline() {
    let mut group = create_group_with_dave();
    let promoted = promote_dave(&mut group, "promote-dave");
    apply_candidate(&mut group.dave, "dave-merges-promotion", promoted);
    let replacement_coordination_id = [78; 32];
    let recovery = begin_recovery(
        &mut group.dave,
        "dave-recovers",
        group.group_id,
        "https://replacement-relay.example",
        replacement_coordination_id,
        62,
    );
    let recovered = coordinator_candidate_signed(
        &coordinator_submission(&recovery),
        1,
        [0; 32],
        replacement_coordination_id,
        &TestIdentity::new(62),
    );
    let merged = apply_candidate(&mut group.dave, "dave-merges-recovery", recovered.clone());
    let recovery_notices: Vec<_> = outbound(&merged)
        .into_iter()
        .filter(|item| item.kind == wire_proto::OutboundKind::GroupMessage as i32)
        .collect();

    assert_eq!(recovery_notices.len(), 1);
    assert_eq!(recovery_notices[0].destination, group.coordination_id);
    assert_ne!(recovery_notices[0].payload, recovered);
    group
        .owner
        .execute(
            ClientCommand::apply_group_message(
                "owner-receives-recovery-after-offline-window",
                recovery_notices[0].payload.clone(),
            )
            .unwrap(),
        )
        .unwrap();
    let dave_group = &snapshot(&group.dave).groups[0];
    assert_eq!(dave_group.relay_url, "https://replacement-relay.example");
    assert_eq!(dave_group.coordination_id, replacement_coordination_id);
    assert_eq!(
        snapshot(&group.owner).groups[0].coordination_id,
        replacement_coordination_id
    );
}

#[test]
fn canonical_policy_change_cancels_a_stale_pending_recovery() {
    let mut group = create_group_with_dave();
    let promoted = promote_dave(&mut group, "promote-before-recovery");
    let pending = begin_recovery(
        &mut group.owner,
        "begin-stale-recovery",
        group.group_id,
        "https://replacement-one.example",
        [81; 32],
        63,
    );
    assert!(
        outbound(&pending)
            .iter()
            .any(|item| item.kind == wire_proto::OutboundKind::GroupMessage as i32)
    );

    rename(
        &mut group,
        "rename-during-recovery",
        4,
        receipt_hash(&promoted),
    );

    let retry = group.owner.execute(
        ClientCommand::begin_group_recovery(
            "begin-fresh-recovery",
            group.group_id,
            "https://replacement-two.example",
            [82; 32],
            TestIdentity::new(64).root_public(),
        )
        .unwrap(),
    );
    assert!(retry.is_ok());
}

#[test]
fn recovery_quorum_round_trips_inside_mls_group_ciphertext() {
    let mut group = create_group_with_dave();
    let promoted = promote_dave(&mut group, "promote-quorum-admin");
    apply_candidate(&mut group.dave, "dave-merges-quorum-promotion", promoted);

    let proposal = begin_recovery(
        &mut group.owner,
        "owner-begins-quorum-recovery",
        group.group_id,
        "https://replacement-quorum.example",
        [83; 32],
        65,
    );
    let proposal = outbound_of(&proposal, wire_proto::OutboundKind::GroupMessage);
    let endorsement = group
        .dave
        .execute(
            ClientCommand::apply_group_message("dave-endorses-recovery", proposal.payload).unwrap(),
        )
        .unwrap();
    assert!(endorsement.events.is_empty());
    let endorsement = outbound_of(&endorsement, wire_proto::OutboundKind::GroupMessage);

    let finalized = group
        .owner
        .execute(
            ClientCommand::apply_group_message("owner-accepts-endorsement", endorsement.payload)
                .unwrap(),
        )
        .unwrap();
    let kinds: Vec<_> = outbound(&finalized).iter().map(|item| item.kind).collect();
    assert!(kinds.contains(&(wire_proto::OutboundKind::GroupRelayRegistration as i32)));
    assert!(kinds.contains(&(wire_proto::OutboundKind::GroupCoordinator as i32)));
}

#[test]
fn endorsement_arriving_after_recovery_was_cancelled_is_consumed() {
    let mut group = create_group_with_dave();
    let promoted = promote_dave(&mut group, "promote-late-admin");
    let promoted_head = receipt_hash(&promoted);
    apply_candidate(&mut group.dave, "dave-merges-late-promotion", promoted);

    let proposal = begin_recovery(
        &mut group.owner,
        "owner-begins-late-recovery",
        group.group_id,
        "https://replacement-late.example",
        [84; 32],
        66,
    );
    let proposal = outbound_of(&proposal, wire_proto::OutboundKind::GroupMessage);
    let endorsement = group
        .dave
        .execute(
            ClientCommand::apply_group_message("dave-endorses-late", proposal.payload).unwrap(),
        )
        .unwrap();
    let endorsement = outbound_of(&endorsement, wire_proto::OutboundKind::GroupMessage);

    rename(&mut group, "rename-before-endorsement", 4, promoted_head);

    let late = group
        .owner
        .execute(
            ClientCommand::apply_group_message("owner-gets-late-endorsement", endorsement.payload)
                .unwrap(),
        )
        .unwrap();
    assert!(
        outbound(&late)
            .iter()
            .all(|item| item.kind != wire_proto::OutboundKind::GroupRelayRegistration as i32)
    );

    begin_recovery(
        &mut group.owner,
        "owner-begins-after-late",
        group.group_id,
        "https://replacement-after.example",
        [85; 32],
        67,
    );
}
