//! A change nobody answered, or that no coordinator ordered, does not hold up
//! the rest of the group.

mod common;

use common::fixtures::*;
use common::*;
use pigeon_core::{ClientCommand, ClientOutput, Error, GroupId, wire_proto};

const NEW_RELAY: &str = "https://new-relay.example";
const NEW_COORDINATION: [u8; 32] = [78; 32];
const NEW_COORDINATOR: u8 = 62;

fn invite(owner: &mut TestClient, id: &str, group_id: GroupId, seed: u8) -> ClientOutput {
    owner
        .execute(
            ClientCommand::add_group_member(id, group_id, TestIdentity::new(seed).root_public())
                .unwrap(),
        )
        .unwrap()
}

struct Invites {
    group: AnchoredGroup,
    dave: TestClient,
    erin: TestClient,
}

/// An owner who invited Dave, who never answered, and who also knows Erin.
fn dave_never_answers() -> (Invites, ClientOutput) {
    let mut group = create_anchored_group();
    let mut dave = common::chat::client(4);
    let mut erin = common::chat::client(5);
    register_pairwise_peers(&mut group.owner, &mut dave, "dave");
    register_pairwise_peers(&mut group.owner, &mut erin, "erin");
    let invited = invite(&mut group.owner, "invite-dave", group.group_id, 4);
    acknowledge_all(&mut group.owner, "delivered");
    (Invites { group, dave, erin }, invited)
}

fn order(owner: &mut TestClient, id: &str, staged: &ClientOutput, group: &mut CoordinatorLog) {
    group.sequence += 1;
    let candidate = sequence_submission(staged, group.sequence, group.head, group.coordination_id);
    group.head = receipt_hash(&candidate);
    apply_candidate(owner, id, candidate);
}

struct CoordinatorLog {
    sequence: u64,
    head: [u8; 32],
    coordination_id: [u8; 32],
}

fn members(client: &TestClient) -> Vec<Vec<u8>> {
    snapshot(client).groups[0].member_identities.clone()
}

#[test]
fn an_unanswered_invitation_does_not_block_another() {
    let (
        Invites {
            mut group,
            mut dave,
            mut erin,
        },
        to_dave,
    ) = dave_never_answers();
    let mut log = CoordinatorLog {
        sequence: 1,
        head: group.receipt_head,
        coordination_id: group.coordination_id,
    };
    let to_erin = invite(&mut group.owner, "invite-erin", group.group_id, 5);

    // Dave answers after all, while Erin's addition waits to be ordered.
    let erin_answer = receive_pairwise_control(&mut erin, "erin", &to_erin.outbound[0]);
    let staged = receive_pairwise_control(&mut group.owner, "erin-in", &erin_answer.outbound[0]);
    let dave_answer = receive_pairwise_control(&mut dave, "dave", &to_dave.outbound[0]);
    receive_pairwise_control(&mut group.owner, "dave-in", &dave_answer.outbound[0]);
    let mut owner = group.owner;
    order(&mut owner, "erin-added", &staged, &mut log);
    assert!(members(&owner).contains(&TestIdentity::new(5).root_public().to_vec()));

    let mut added = None;
    for round in 0..4 {
        let pending = snapshot(&owner)
            .pending_outbound
            .into_iter()
            .map(|item| item.item_id)
            .collect();
        let output = owner
            .execute(
                ClientCommand::acknowledge_effects(format!("ack-{round}"), pending, Vec::new())
                    .unwrap(),
            )
            .unwrap();
        if outbound(&output)
            .iter()
            .any(|item| item.kind == wire_proto::OutboundKind::GroupCoordinator as i32)
        {
            added = Some(output);
            break;
        }
    }
    order(
        &mut owner,
        "dave-added",
        &added.expect("Dave's commit"),
        &mut log,
    );
    assert!(members(&owner).contains(&TestIdentity::new(4).root_public().to_vec()));
}

#[test]
fn an_unanswered_invitation_can_be_repeated_or_cancelled() {
    let dave_identity = TestIdentity::new(4).root_public();
    for by_removing_the_contact in [true, false] {
        let (
            Invites {
                mut group,
                mut dave,
                ..
            },
            to_dave,
        ) = dave_never_answers();
        let again = invite(&mut group.owner, "invite-dave-again", group.group_id, 4);
        assert_eq!(again.outbound.len(), 1);
        assert_eq!(checkpoint(&group.owner).pending_group_additions.len(), 1);
        let answer = receive_pairwise_control(&mut dave, "dave", &to_dave.outbound[0]);

        let cancel = if by_removing_the_contact {
            ClientCommand::remove_pairwise_contact("cancel", common::chat::member(4))
        } else {
            ClientCommand::remove_group_member("cancel", group.group_id, dave_identity)
        };
        group.owner.execute(cancel.unwrap()).unwrap();

        assert!(checkpoint(&group.owner).pending_group_additions.is_empty());
        let late = decode_outbound(&answer.outbound[0]).payload;
        let refused = group
            .owner
            .execute(ClientCommand::apply_pairwise_control("late", late).unwrap());
        assert!(matches!(refused, Err(Error::InvalidKey)), "{refused:?}");
        assert!(checkpoint(&group.owner).pending_group_mutations.is_empty());
    }
}

/// The group with Dave as a second admin, and the coordinator's receipt head.
fn two_admins() -> (GroupWithDave, [u8; 32]) {
    let mut group = create_group_with_dave();
    let promoted = group
        .owner
        .execute(
            ClientCommand::promote_group_admin(
                "promote",
                group.group_id,
                TestIdentity::new(4).root_public(),
            )
            .unwrap(),
        )
        .unwrap();
    let candidate = sequence_submission(&promoted, 3, group.receipt_head, group.coordination_id);
    apply_candidate(&mut group.owner, "owner-promotes", candidate.clone());
    apply_candidate(&mut group.dave, "dave-promoted", candidate.clone());
    acknowledge_all(&mut group.owner, "owner-settled");
    (group, receipt_hash(&candidate))
}

fn rename(client: &mut TestClient, group_id: GroupId) -> ClientOutput {
    client
        .execute(ClientCommand::rename_group("rename", group_id, "Other").unwrap())
        .unwrap()
}

/// A change Dave may make: he is an admin, not the owner.
fn remove_carol(dave: &mut TestClient, group_id: GroupId) {
    let carol = TestIdentity::new(3).root_public();
    dave.execute(ClientCommand::remove_group_member("remove-carol", group_id, carol).unwrap())
        .unwrap();
}

fn recover(client: &mut TestClient, group_id: GroupId) -> ClientOutput {
    client
        .execute(
            ClientCommand::begin_group_recovery(
                "recover",
                group_id,
                NEW_RELAY,
                NEW_COORDINATION,
                TestIdentity::new(NEW_COORDINATOR).root_public(),
            )
            .unwrap(),
        )
        .unwrap()
}

/// The replacement coordinator orders the recovery `staged` proposed.
fn recovered(staged: &ClientOutput) -> Vec<u8> {
    coordinator_candidate_signed(
        &coordinator_submission(staged),
        1,
        [0; 32],
        NEW_COORDINATION,
        &TestIdentity::new(NEW_COORDINATOR),
    )
}

fn waiting_for(client: &TestClient, kind: wire_proto::OutboundKind) -> usize {
    snapshot(client)
        .pending_outbound
        .iter()
        .filter(|item| item.kind == kind as i32)
        .count()
}

#[test]
fn an_admin_with_an_unordered_change_follows_a_recovery() {
    let (mut group, _) = two_admins();
    rename(&mut group.owner, group.group_id);
    let staged = recover(&mut group.dave, group.group_id);
    let candidate = recovered(&staged);
    let merged = apply_candidate(&mut group.dave, "dave-recovers", candidate);
    let announced = outbound_of(&merged, wire_proto::OutboundKind::GroupMessage).payload;

    group
        .owner
        .execute(ClientCommand::apply_group_message("announced", announced).unwrap())
        .unwrap();

    let owner = snapshot(&group.owner).groups.remove(0);
    assert_eq!(owner.coordination_id, NEW_COORDINATION);
    assert_eq!(owner.epoch, snapshot(&group.dave).groups[0].epoch);
    assert_eq!(
        waiting_for(&group.owner, wire_proto::OutboundKind::GroupCoordinator),
        0
    );
    let text = group_text(&mut group.dave, "after", group.group_id);
    let received = group
        .owner
        .execute(ClientCommand::apply_group_message("after", text).unwrap())
        .unwrap();
    assert_eq!(received.events.len(), 1);
}

#[test]
fn an_admin_with_an_unordered_recovery_follows_the_old_coordinator() {
    let (mut group, head) = two_admins();
    recover(&mut group.dave, group.group_id);
    let renamed = rename(&mut group.owner, group.group_id);
    let candidate = sequence_submission(&renamed, 4, head, group.coordination_id);
    apply_candidate(&mut group.owner, "owner-renames", candidate.clone());

    apply_candidate(&mut group.dave, "dave-follows", candidate);

    let dave = snapshot(&group.dave).groups.remove(0);
    assert_eq!(dave.name, "Other");
    assert_eq!(dave.epoch, snapshot(&group.owner).groups[0].epoch);
    assert_eq!(dave.coordination_id, group.coordination_id);
    for kind in [
        wire_proto::OutboundKind::GroupRelayRegistration,
        wire_proto::OutboundKind::GroupCoordinator,
    ] {
        assert_eq!(waiting_for(&group.dave, kind), 0, "{kind:?}");
    }
    remove_carol(&mut group.dave, group.group_id);
}

#[test]
fn a_leaving_admin_who_recovers_the_group_is_still_let_out_by_the_old_coordinator() {
    let (mut group, head) = two_admins();
    let left = group
        .dave
        .execute(ClientCommand::leave_group("leave", group.group_id).unwrap())
        .unwrap();
    let entry = outbound_of(&left, wire_proto::OutboundKind::GroupMessage).payload;
    remove_carol(&mut group.dave, group.group_id);
    recover(&mut group.dave, group.group_id);

    let committed = group
        .owner
        .execute(ClientCommand::apply_group_message("leave-in", entry).unwrap())
        .unwrap();
    let candidate = sequence_submission(&committed, 4, head, group.coordination_id);
    apply_candidate(&mut group.owner, "owner-lets-out", candidate.clone());
    apply_candidate(&mut group.dave, "dave-is-out", candidate);
    let dave = TestIdentity::new(4).root_public().to_vec();
    for client in [&group.owner, &group.dave] {
        assert!(!members(client).contains(&dave));
    }
}

#[test]
fn a_recovery_replaces_the_admins_own_unordered_change() {
    let (mut group, _) = two_admins();
    remove_carol(&mut group.dave, group.group_id);

    let staged = recover(&mut group.dave, group.group_id);
    assert!(matches!(
        group.dave.execute(
            ClientCommand::begin_group_recovery(
                "again",
                group.group_id,
                NEW_RELAY,
                [79; 32],
                TestIdentity::new(NEW_COORDINATOR).root_public(),
            )
            .unwrap()
        ),
        Err(Error::GroupBusy(_))
    ));
    apply_candidate(&mut group.dave, "recovered", recovered(&staged));

    let dave = snapshot(&group.dave).groups.remove(0);
    assert_eq!(dave.coordination_id, NEW_COORDINATION);
    let carol = TestIdentity::new(3).root_public().to_vec();
    assert!(dave.member_identities.contains(&carol));
}

#[test]
fn a_live_signal_ahead_of_the_backlog_costs_no_message() {
    let mut group = three_member_group();
    let id = group.group_id;
    let messages: Vec<_> = (0..60)
        .map(|index| group_text(&mut group.owner, &format!("m{index}"), id))
        .collect();
    let typing = group
        .owner
        .execute(ClientCommand::send_group_typing("typing", id, true).unwrap())
        .unwrap();
    let typing = outbound_of(&typing, wire_proto::OutboundKind::GroupMessage).payload;
    group
        .bob
        .execute(ClientCommand::apply_group_message("live", typing).unwrap())
        .unwrap();

    for (index, message) in messages.into_iter().enumerate() {
        let read = group
            .bob
            .execute(ClientCommand::apply_group_message(format!("in-{index}"), message).unwrap())
            .unwrap();
        assert_eq!(read.events.len(), 1, "message {index}");
    }
}

#[test]
fn leaving_one_group_does_not_hold_up_receipts_in_it_or_another() {
    let mut group = three_member_group();
    let id = group.group_id;
    let text = group_text(&mut group.owner, "hello", id);
    group
        .bob
        .execute(ClientCommand::apply_group_message("in", text).unwrap())
        .unwrap();
    let created = group
        .bob
        .execute(
            ClientCommand::create_group(
                "solo",
                "Solo",
                Vec::new(),
                "https://relay.example",
                TestIdentity::new(COORDINATOR).root_public(),
            )
            .unwrap(),
        )
        .unwrap();
    let other = created_group_id(&created);
    group
        .bob
        .execute(ClientCommand::leave_group("leave", id).unwrap())
        .unwrap();
    let mut state = checkpoint(&group.bob);
    state
        .pending_group_acknowledgements
        .push(wire_proto::PendingGroupAcknowledgement {
            group_id: other.as_bytes().to_vec(),
            original_sender_identity: TestIdentity::new(21).root_public().to_vec(),
            message_id: vec![7; 16],
        });
    let mut bob = common::chat::launched(state, 22);

    let flushed = bob
        .execute(ClientCommand::flush_group_acknowledgements("flush", None).unwrap())
        .unwrap();

    assert_eq!(flushed.outbound.len(), 1);
    assert!(checkpoint(&bob).pending_group_acknowledgements.is_empty());
}
