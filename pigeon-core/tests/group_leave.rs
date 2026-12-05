// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A member leaves through the group itself: the signed MLS self-remove
//! proposal goes to the group relay as a group entry, and any online admin
//! commits it. No 1:1 chat with an admin is needed.

mod common;

use common::fixtures::{
    GroupWithDave, ThreeMemberGroup, create_group_with_dave, three_member_group,
};
use common::{
    TestClient, TestIdentity, TestStore, apply_candidate, checkpoint, coordinator_candidate_signed,
    coordinator_submission, event, outbound, outbound_of, receipt_hash, sequence_submission,
    snapshot,
};
use pigeon_core::{
    ClientCommand, ClientOutput, Error, GroupId, GroupMessageOutcome, GroupMutationCandidate,
    GroupRelayControl, GroupRelayControlKind, MemberId, SealedCheckpoint, StateStore, wire_proto,
};
use prost::Message;
use sha2::{Digest, Sha256};

fn without_a_chat_to_the_owner(mut group: GroupWithDave) -> GroupWithDave {
    group
        .dave
        .execute(
            ClientCommand::remove_pairwise_contact(
                "dave-removes-owner",
                MemberId::of(&TestIdentity::new(1).root_public()),
            )
            .unwrap(),
        )
        .unwrap();
    group
}

/// `client` leaves; its only effect is the group relay entry for `to`.
fn leave<S: StateStore>(
    client: &mut TestClient<S>,
    command_id: &str,
    group_id: GroupId,
    to: [u8; 32],
) -> Vec<u8> {
    let left = client
        .execute(ClientCommand::leave_group(command_id, group_id).unwrap())
        .unwrap();
    assert!(left.events.is_empty());
    let item = outbound_of(&left, wire_proto::OutboundKind::GroupMessage);
    assert_eq!(outbound(&left).len(), 1, "only the group entry goes out");
    assert_eq!(item.destination, to);
    item.payload
}

fn member_left(output: &ClientOutput) -> bool {
    (0..output.events.len()).any(|index| {
        matches!(
            &event(output, index).body,
            Some(wire_proto::app_event::Body::GroupPolicyChanged(change))
                if change.kind == wire_proto::GroupPolicyChangeKind::MemberLeft as i32
                    && change.subject_identity == TestIdentity::new(4).root_public().to_vec()
        )
    })
}

/// Checks that the committing admin's relay control revokes the departed
/// member's capability, and that acknowledging it releases the leave event.
fn released_events(client: &mut TestClient, command_id: &str, output: &ClientOutput) -> bool {
    let control = outbound_of(output, wire_proto::OutboundKind::GroupRelayControl);
    let replacement = GroupRelayControl::decode(&control.payload).unwrap();
    assert_eq!(replacement.kind(), GroupRelayControlKind::ReplaceAll);
    assert!(
        !replacement
            .capabilities()
            .iter()
            .any(|capability| capability.public_key() == TestIdentity::new(4).capability_public())
    );
    let acknowledged = client
        .execute(
            ClientCommand::acknowledge_effects(command_id, vec![control.item_id], Vec::new())
                .unwrap(),
        )
        .unwrap();
    member_left(&acknowledged)
}

#[test]
fn a_member_with_no_chat_to_any_admin_leaves_through_the_group_relay() {
    let group = without_a_chat_to_the_owner(create_group_with_dave());
    let (mut owner, mut dave) = (group.owner, group.dave);

    let entry = leave(
        &mut dave,
        "dave-leaves",
        group.group_id,
        group.coordination_id,
    );
    assert!(snapshot(&dave).groups[0].local_leave_pending);

    let staged = reads(&mut owner, "owner-reads-leave", entry);
    assert_eq!(staged.group_message_outcome, GroupMessageOutcome::Accepted);
    let mutation = GroupMutationCandidate::decode(&coordinator_submission(&staged).candidate)
        .expect("the owner submits a commit with the proposal");
    assert_eq!(mutation.proposals().len(), 1);

    let canonical = sequence_submission(&staged, 3, group.receipt_head, group.coordination_id);
    let merged = apply_candidate(&mut owner, "owner-merges-leave", canonical.clone());
    assert!(released_events(&mut owner, "owner-ack-control", &merged));
    assert!(
        !snapshot(&owner).groups[0]
            .member_identities
            .contains(&TestIdentity::new(4).root_public().to_vec())
    );

    let departed = apply_candidate(&mut dave, "dave-sees-own-leave", canonical);
    assert!(member_left(&departed));
    assert!(!snapshot(&dave).groups[0].local_leave_pending);
}

#[test]
fn a_leave_whose_epoch_moved_on_is_proposed_again_at_the_new_epoch() {
    let group = without_a_chat_to_the_owner(create_group_with_dave());
    let (mut owner, mut dave) = (group.owner, group.dave);
    let (group_id, coordination_id) = (group.group_id, group.coordination_id);
    let stale = leave(&mut dave, "dave-leaves", group_id, coordination_id);

    let renamed = owner
        .execute(ClientCommand::rename_group("owner-renames", group_id, "Swifts").unwrap())
        .unwrap();
    let rename = sequence_submission(&renamed, 3, group.receipt_head, coordination_id);
    apply_candidate(&mut owner, "owner-merges-rename", rename.clone());
    let rejected = reads(&mut owner, "owner-reads-stale-leave", stale);
    assert_eq!(
        rejected.group_message_outcome,
        GroupMessageOutcome::Rejected
    );

    let moved = apply_candidate(&mut dave, "dave-merges-rename", rename.clone());
    assert!(snapshot(&dave).groups[0].local_leave_pending);
    let again = outbound_of(&moved, wire_proto::OutboundKind::GroupMessage);
    assert_eq!(again.destination, coordination_id);

    let staged = reads(&mut owner, "owner-reads-new-leave", again.payload);
    let canonical = sequence_submission(&staged, 4, receipt_hash(&rename), coordination_id);
    apply_candidate(&mut owner, "owner-merges-leave", canonical.clone());
    let departed = apply_candidate(&mut dave, "dave-sees-own-leave", canonical);
    assert!(member_left(&departed));
    assert!(!snapshot(&dave).groups[0].local_leave_pending);
}

#[test]
fn a_pending_leave_survives_a_relaunch_and_is_committed_once() {
    let group = without_a_chat_to_the_owner(create_group_with_dave());
    let (mut owner, mut dave) = (group.owner, group.dave);
    let entry = leave(
        &mut dave,
        "dave-leaves",
        group.group_id,
        group.coordination_id,
    );
    let state = checkpoint(&dave);
    let bytes = state.encode_to_vec();
    let mut dave = TestClient::new(
        TestStore::from_checkpoint(SealedCheckpoint {
            generation: state.generation,
            sha256: Sha256::digest(&bytes).into(),
            bytes,
        }),
        TestIdentity::new(4),
    )
    .unwrap();
    let relaunched = snapshot(&dave);
    assert!(relaunched.groups[0].local_leave_pending);
    assert!(
        relaunched
            .pending_outbound
            .iter()
            .any(|item| item.payload == entry),
        "the leave entry is still waiting to be sent"
    );
    let again =
        dave.execute(ClientCommand::leave_group("dave-leaves-again", group.group_id).unwrap());
    assert!(
        matches!(again, Err(Error::Mls("group leave already pending"))),
        "{again:?}"
    );

    let staged = reads(&mut owner, "owner-reads-leave", entry.clone());
    assert_eq!(outbound(&staged).len(), 1);
    let resent = reads(&mut owner, "owner-reads-resent-leave", entry);
    assert!(
        outbound(&resent).is_empty(),
        "a resent entry commits nothing"
    );
    assert!(resent.events.is_empty());
}

struct Anchored {
    owner: TestClient<TestStore>,
    bob: TestClient<TestStore>,
    carol: TestClient<TestStore>,
    group_id: GroupId,
    coordination_id: [u8; 32],
    head: [u8; 32],
}

/// Peers 21 (owner), 22 (Bob), and 23 (Carol), with the group's creation
/// ordered by coordinator 61 and merged by all three.
fn anchored_three() -> Anchored {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        mut carol,
        group_id,
        ..
    } = three_member_group();
    let initial = outbound_of_snapshot(&owner);
    let coordination_id: [u8; 32] = initial.destination.as_slice().try_into().unwrap();
    let submission =
        wire_proto::GroupCoordinatorSubmission::decode(initial.payload.as_slice()).unwrap();
    let anchor = ordered(&submission, 1, [0; 32], coordination_id);
    for (client, label) in [
        (&mut owner, "owner"),
        (&mut bob, "bob"),
        (&mut carol, "carol"),
    ] {
        apply_candidate(client, &format!("anchor-{label}"), anchor.clone());
    }
    Anchored {
        owner,
        bob,
        carol,
        group_id,
        coordination_id,
        head: receipt_hash(&anchor),
    }
}

fn outbound_of_snapshot(client: &TestClient<TestStore>) -> wire_proto::OutboundItem {
    snapshot(client)
        .pending_outbound
        .into_iter()
        .find(|item| item.kind == wire_proto::OutboundKind::GroupCoordinator as i32)
        .unwrap()
}

fn ordered(
    submission: &wire_proto::GroupCoordinatorSubmission,
    sequence: u64,
    prior: [u8; 32],
    coordination_id: [u8; 32],
) -> Vec<u8> {
    coordinator_candidate_signed(
        submission,
        sequence,
        prior,
        coordination_id,
        &TestIdentity::new(61),
    )
}

fn reads<S: StateStore>(client: &mut TestClient<S>, label: &str, entry: Vec<u8>) -> ClientOutput {
    client
        .execute(ClientCommand::apply_group_message(label, entry).unwrap())
        .unwrap()
}

/// Applies a canonical commit and checks that it merged: a refused one is
/// consumed without moving the epoch.
fn merges<S: StateStore>(
    client: &mut TestClient<S>,
    label: &str,
    candidate: Vec<u8>,
) -> ClientOutput {
    let before = snapshot(client).groups[0].epoch;
    let merged = client
        .execute(ClientCommand::apply_group_coordinator_candidate(label, candidate).unwrap())
        .unwrap();
    assert_eq!(
        snapshot(client).groups[0].epoch,
        before + 1,
        "{label} merged"
    );
    merged
}

#[test]
fn two_members_leaving_at_once_both_leave() {
    let Anchored {
        mut owner,
        mut bob,
        mut carol,
        group_id,
        coordination_id,
        head,
    } = anchored_three();
    let bobs_first = leave(&mut bob, "bob-leaves", group_id, coordination_id);
    let carols = leave(&mut carol, "carol-leaves", group_id, coordination_id);

    let staged = reads(&mut owner, "owner-reads-carol", carols);
    let carol_left = ordered(&coordinator_submission(&staged), 2, head, coordination_id);
    merges(&mut owner, "owner-merges-carol", carol_left.clone());
    let moved = merges(&mut bob, "bob-merges-carol", carol_left.clone());
    assert!(snapshot(&bob).groups[0].local_leave_pending);
    let bobs_again = outbound_of(&moved, wire_proto::OutboundKind::GroupMessage).payload;

    let stale = reads(&mut owner, "owner-reads-stale-bob", bobs_first);
    assert_eq!(stale.group_message_outcome, GroupMessageOutcome::Rejected);
    let staged = reads(&mut owner, "owner-reads-bob", bobs_again);
    let bob_left = ordered(
        &coordinator_submission(&staged),
        3,
        receipt_hash(&carol_left),
        coordination_id,
    );
    merges(&mut owner, "owner-merges-bob", bob_left.clone());
    merges(&mut bob, "bob-merges-own-leave", bob_left);
    assert!(!snapshot(&bob).groups[0].local_leave_pending);
    assert_eq!(snapshot(&owner).groups[0].member_identities.len(), 1);
}

#[test]
fn an_admin_whose_leave_commit_lost_merges_the_one_the_coordinator_ordered() {
    let Anchored {
        mut owner,
        mut bob,
        mut carol,
        group_id,
        coordination_id,
        head,
    } = anchored_three();
    let promoted = owner
        .execute(
            ClientCommand::promote_group_admin(
                "promote-bob",
                group_id,
                TestIdentity::new(22).root_public(),
            )
            .unwrap(),
        )
        .unwrap();
    let promotion = ordered(&coordinator_submission(&promoted), 2, head, coordination_id);
    for (client, label) in [
        (&mut owner, "owner"),
        (&mut bob, "bob"),
        (&mut carol, "carol"),
    ] {
        merges(
            client,
            &format!("{label}-merges-promotion"),
            promotion.clone(),
        );
    }
    let entry = leave(&mut carol, "carol-leaves", group_id, coordination_id);

    let owners = reads(&mut owner, "owner-reads-carol", entry.clone());
    let bobs = reads(&mut bob, "bob-reads-carol", entry);
    assert!(!outbound(&bobs).is_empty(), "Bob stages a commit too");
    let canonical = ordered(
        &coordinator_submission(&owners),
        3,
        receipt_hash(&promotion),
        coordination_id,
    );
    merges(&mut owner, "owner-merges-leave", canonical.clone());
    merges(&mut bob, "bob-merges-owners-commit", canonical.clone());
    merges(&mut carol, "carol-merges-own-leave", canonical);
    assert_eq!(snapshot(&bob).groups[0].member_identities.len(), 2);
    assert!(!snapshot(&carol).groups[0].local_leave_pending);
}
