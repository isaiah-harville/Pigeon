mod common;

use common::fixtures::{create_anchored_group, create_group_with_dave};
use common::{
    apply_candidate, coordinator_candidate, coordinator_submission, dissolve, event, outbound,
    receipt_hash, sequence_submission, snapshot,
};
use pigeon_core::{ClientCommand, GroupMutationCandidate, wire_proto};

#[test]
fn snapshot_exposes_durable_coordinator_cursor() {
    let anchored = create_anchored_group();
    let snapshot = snapshot(&anchored.owner);

    assert_eq!(snapshot.groups.len(), 1);
    assert_eq!(snapshot.groups[0].coordinator_sequence, 1);
}

#[test]
fn invalid_coordinator_entry_is_consumed_before_a_later_valid_commit() {
    let anchored = create_anchored_group();
    let mut owner = anchored.owner;
    let staged = owner
        .execute(
            ClientCommand::rename_group("stage-valid-rename", anchored.group_id, "Swifts").unwrap(),
        )
        .unwrap();
    let valid_submission = coordinator_submission(&staged);
    let mut invalid_submission = valid_submission.clone();
    invalid_submission.candidate = vec![0xff, 0x00, 0x01];
    let invalid = coordinator_candidate(
        &invalid_submission,
        2,
        anchored.receipt_head,
        anchored.coordination_id,
    );
    let invalid_receipt_head = receipt_hash(&invalid);

    let rejected = apply_candidate(&mut owner, "consume-invalid", invalid);
    assert_eq!(rejected.events.len(), 1);
    assert!(matches!(
        event(&rejected, 0).body,
        Some(wire_proto::app_event::Body::GroupSecurityWarning(_))
    ));
    let after_invalid = snapshot(&owner);
    assert_eq!(after_invalid.groups[0].coordinator_sequence, 2);
    assert_eq!(after_invalid.groups[0].name, "Friends");

    let valid = coordinator_candidate(
        &valid_submission,
        3,
        invalid_receipt_head,
        anchored.coordination_id,
    );
    apply_candidate(&mut owner, "merge-valid-after-invalid", valid);
    let merged = snapshot(&owner);
    assert_eq!(merged.groups[0].coordinator_sequence, 3);
    assert_eq!(merged.groups[0].name, "Swifts");
}

#[test]
fn coordinator_equivocation_is_durably_frozen_and_reported() {
    let anchored = create_anchored_group();
    let mut client = anchored.owner;
    let fork_submission = wire_proto::GroupCoordinatorSubmission {
        version: pigeon_core::PROTOCOL_VERSION,
        claimed_base_epoch: 0,
        candidate: GroupMutationCandidate::new(Vec::new(), b"conflicting commit".to_vec())
            .unwrap()
            .encode(),
    };
    let fork = coordinator_candidate(&fork_submission, 1, [0; 32], anchored.coordination_id);
    let generation = client.checkpoint_generation();

    let frozen = apply_candidate(&mut client, "observe-fork", fork);

    assert_eq!(frozen.checkpoint_generation, generation + 1);
    assert_eq!(frozen.events.len(), 1);
    assert!(frozen.outbound.is_empty());
    let wire_proto::app_event::Body::GroupSecurityWarning(warning) =
        event(&frozen, 0).body.unwrap()
    else {
        panic!("expected coordinator security warning");
    };
    assert_eq!(warning.code, 1);
    assert_eq!(warning.epoch, 1);

    assert!(
        client
            .execute(
                ClientCommand::apply_group_coordinator_candidate(
                    "candidate-after-fork",
                    anchored.initial_candidate,
                )
                .unwrap(),
            )
            .is_err()
    );
    assert_eq!(client.checkpoint_generation(), generation + 1);
}

#[test]
fn non_admin_policy_event_waits_for_replacement_relay_authentication() {
    let group = create_group_with_dave();
    let mut owner = group.owner;
    let mut dave = group.dave;

    let staged = owner
        .execute(ClientCommand::rename_group("rename", group.group_id, "Renamed").unwrap())
        .unwrap();
    let canonical = sequence_submission(&staged, 3, group.receipt_head, group.coordination_id);

    apply_candidate(&mut owner, "owner-merges-rename", canonical.clone());
    let observed = apply_candidate(&mut dave, "dave-observes-rename", canonical);
    assert!(observed.events.is_empty());
    assert!(observed.outbound.is_empty());

    let capability_id: [u8; 32] = snapshot(&dave).groups[0]
        .capability_id
        .as_slice()
        .try_into()
        .unwrap();
    assert!(
        dave.execute(
            ClientCommand::confirm_group_relay_authorization(
                "reject-wrong-relay-generation",
                group.group_id,
                [9; 32],
            )
            .unwrap(),
        )
        .is_err()
    );
    let confirmed = dave
        .execute(
            ClientCommand::confirm_group_relay_authorization(
                "confirm-renamed-relay-generation",
                group.group_id,
                capability_id,
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(confirmed.events.len(), 1);
    let wire_proto::app_event::Body::GroupPolicyChanged(change) =
        event(&confirmed, 0).body.unwrap()
    else {
        panic!("expected policy event after relay authentication");
    };
    assert_eq!(
        change.kind,
        wire_proto::GroupPolicyChangeKind::NameChanged as i32
    );
    assert_eq!(change.name, "Renamed");
}

#[test]
fn a_member_learns_of_a_dissolution_without_a_relay_capability_to_confirm() {
    let group = create_group_with_dave();
    let mut owner = group.owner;
    let mut dave = group.dave;

    let staged = owner
        .execute(dissolve("dissolve".into(), group.group_id))
        .unwrap();
    let canonical = sequence_submission(&staged, 3, group.receipt_head, group.coordination_id);
    apply_candidate(&mut owner, "owner-merges-dissolution", canonical.clone());
    let observed = apply_candidate(&mut dave, "dave-observes-dissolution", canonical);

    assert!(snapshot(&dave).groups[0].dissolved);
    assert_eq!(observed.events.len(), 1);
    let wire_proto::app_event::Body::GroupPolicyChanged(change) = event(&observed, 0).body.unwrap()
    else {
        panic!("expected the dissolution event");
    };
    assert_eq!(
        change.kind,
        wire_proto::GroupPolicyChangeKind::Dissolved as i32
    );
}

#[test]
fn relay_challenge_signature_is_bound_to_the_authenticated_group_capability() {
    let anchored = create_anchored_group();
    let nonce = [42_u8; 32];

    let signature = anchored
        .owner
        .sign_group_relay_challenge(anchored.group_id, nonce)
        .unwrap();

    let snapshot = snapshot(&anchored.owner);
    let group = &snapshot.groups[0];
    let capability_key =
        pigeon_core::SigningPublicKey::from_bytes(&group.capability_public_key).unwrap();
    let capability_id: [u8; 32] = group.capability_id.as_slice().try_into().unwrap();
    let mut transcript = b"pigeon.relay.group.challenge.v2".to_vec();
    transcript.extend_from_slice(&anchored.coordination_id);
    transcript.extend_from_slice(&capability_id);
    transcript.extend_from_slice(&nonce);

    capability_key.verify(&transcript, &signature).unwrap();
}

#[test]
fn a_recoverys_new_relay_is_answered_with_the_capability_it_registered() {
    let mut anchored = create_anchored_group();
    let (group_id, moved_to, nonce) = (anchored.group_id, [77; 32], [42; 32]);
    let begin = pigeon_core::ClientCommand::begin_group_recovery(
        "recover",
        group_id,
        "https://replacement-relay.example",
        moved_to,
        common::TestIdentity::new(61).root_public(),
    )
    .unwrap();
    let staged = anchored.owner.execute(begin).unwrap();
    let registration =
        common::outbound_of(&staged, wire_proto::OutboundKind::GroupRelayRegistration);
    let registration =
        <wire_proto::GroupRelayRegistration as prost::Message>::decode(&registration.payload[..])
            .unwrap();
    let owner_key = snapshot(&anchored.owner).groups[0]
        .capability_public_key
        .clone();
    let registered = registration
        .capabilities
        .iter()
        .find(|capability| capability.public_key == owner_key)
        .unwrap();

    let signature = anchored
        .owner
        .sign_group_relay_challenge_at(group_id, moved_to, nonce)
        .unwrap();
    let transcript = [
        b"pigeon.relay.group.challenge.v2".as_slice(),
        &moved_to,
        &registered.capability_id,
        &nonce,
    ]
    .concat();
    pigeon_core::SigningPublicKey::from_bytes(&owner_key)
        .unwrap()
        .verify(&transcript, &signature)
        .unwrap();

    // Anywhere else, the group's own relay is the one being answered.
    for elsewhere in [anchored.coordination_id, [78; 32]] {
        assert_eq!(
            anchored
                .owner
                .sign_group_relay_challenge_at(group_id, elsewhere, nonce)
                .unwrap()
                .as_bytes(),
            anchored
                .owner
                .sign_group_relay_challenge(group_id, nonce)
                .unwrap()
                .as_bytes()
        );
    }
}

#[test]
fn only_the_committing_admin_moves_the_relay_to_a_commits_capabilities() {
    let group = create_group_with_dave();
    let mut owner = group.owner;
    let mut dave = group.dave;
    let dave_identity = common::TestIdentity::new(4).root_public();
    let control = wire_proto::OutboundKind::GroupRelayControl as i32;

    let staged = owner
        .execute(
            ClientCommand::promote_group_admin("promote-dave", group.group_id, dave_identity)
                .unwrap(),
        )
        .unwrap();
    let promoted = sequence_submission(&staged, 3, group.receipt_head, group.coordination_id);
    let merged = apply_candidate(&mut owner, "owner-merges-promotion", promoted.clone());
    assert!(outbound(&merged).iter().any(|item| item.kind == control));
    apply_candidate(&mut dave, "dave-observes-promotion", promoted.clone());

    let staged = owner
        .execute(ClientCommand::rename_group("rename", group.group_id, "Renamed").unwrap())
        .unwrap();
    let renamed = sequence_submission(&staged, 4, receipt_hash(&promoted), group.coordination_id);
    let observed = apply_candidate(&mut dave, "admin-dave-observes-rename", renamed);

    assert!(
        outbound(&observed).iter().all(|item| item.kind != control),
        "an admin that did not commit sent its own copy of the capability change"
    );
    let state = &snapshot(&dave).groups[0];
    assert_eq!(state.name, "Renamed");
    assert!(state.admin_identities.contains(&dave_identity.to_vec()));
}
