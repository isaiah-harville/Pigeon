//! Where a member who joins starts to read a group's changes: at the one that
//! added them, as the admin's Welcome says, whatever the relay still has.

mod common;

use common::fixtures::*;
use common::order::*;
use common::*;
use pigeon_core::{ClientCommand, ClientOutput, Error, wire_proto};
use prost::Message;

const MISSING_CHANGES: u32 = 3;

/// Erin joined at the third change, and a rename follows it.
struct LateJoiner {
    group: GroupWithDave,
    ordered: Ordered,
    erin: TestClient,
    order: Vec<Vec<u8>>,
}

fn erin_joins_late(by: Admin) -> LateJoiner {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    let mut order = group.order.clone();
    let mut erin = common::chat::client(5);
    register_pairwise_peers(&mut group.owner, &mut erin, "erin");
    let id = group.group_id;
    let owner = &mut group.owner;
    let (welcome, notice, joined) = add(owner, &mut erin, 5, id, &mut ordered, "erin");
    join(&mut erin, "erin", notice, welcome).unwrap();
    joined_from(by, &mut erin, 5);
    order.push(joined);
    order.push(rename(&mut group, &mut ordered, "Finches"));
    LateJoiner {
        group,
        ordered,
        erin,
        order,
    }
}

fn warnings(output: &ClientOutput) -> Vec<u32> {
    (0..output.events.len())
        .filter_map(|index| match event(output, index).body {
            Some(wire_proto::app_event::Body::GroupSecurityWarning(warning)) => Some(warning.code),
            _ => None,
        })
        .collect()
}

fn read(client: &mut TestClient, id: &str, entry: &[u8]) -> Result<ClientOutput, Error> {
    client.execute(ClientCommand::apply_group_coordinator_candidate(id, entry.to_vec()).unwrap())
}

fn group_of(client: &TestClient) -> wire_proto::GroupState {
    snapshot(client).groups.remove(0)
}

#[test]
fn a_member_starts_at_the_change_that_added_them() {
    let mut late = erin_joins_late(Admin::NamesThePlace);
    assert_eq!(group_of(&late.erin).coordinator_sequence, 2);

    read_order_from(&mut late.erin, 3, &late.order[2..]).unwrap();

    let erin = group_of(&late.erin);
    assert_eq!(erin.name, "Finches");
    assert_eq!(erin.epoch, group_of(&late.group.owner).epoch);
    let id = late.group.group_id;
    assert_group_works(&mut late.group.owner, &mut late.erin, id, "hello");
    assert_group_works(&mut late.erin, &mut late.group.owner, id, "hello-back");
}

#[test]
fn a_member_added_by_an_older_admin_reads_from_the_first_change() {
    let mut late = erin_joins_late(Admin::Older);
    assert_eq!(group_of(&late.erin).coordinator_sequence, 0);

    read_order(&mut late.erin, &late.order).unwrap();

    let erin = group_of(&late.erin);
    assert_eq!(
        (erin.name.as_str(), erin.changes_missing),
        ("Finches", false)
    );
}

#[test]
fn a_member_whose_next_change_is_gone_is_told_once_and_takes_no_later_one() {
    for (by, first_left) in [
        (Admin::Older, 2),
        (Admin::Older, 4),
        (Admin::NamesThePlace, 4),
        (Admin::NamesThePlace, 5),
    ] {
        let mut late = erin_joins_late(by);
        late.order
            .push(rename(&mut late.group, &mut late.ordered, "Wrens"));
        let joined = group_of(&late.erin);

        let first = late.order[first_left - 1].clone();
        let told = read(&mut late.erin, "first", &first).unwrap();
        assert_eq!(warnings(&told), [MISSING_CHANGES]);
        for (place, entry) in (first_left..).zip(&late.order[first_left - 1..]) {
            let refused = read(&mut late.erin, &format!("order-{place}"), entry);
            assert!(matches!(refused, Err(Error::InvalidSignature)));
        }
        let relaunched = common::chat::launched(checkpoint(&late.erin), 5);
        let state = group_of(&relaunched);
        assert!(state.changes_missing);
        assert_eq!(
            (state.epoch, state.name, state.coordinator_sequence),
            (joined.epoch, joined.name, joined.coordinator_sequence)
        );

        let next = joined.coordinator_sequence as usize;
        read_order_from(&mut late.erin, next + 1, &late.order[next..]).unwrap();
        let state = group_of(&late.erin);
        assert_eq!(
            (state.name.as_str(), state.changes_missing),
            ("Wrens", false)
        );
    }
}

/// Anyone may submit an entry that claims an old epoch, and the relay signs it.
#[test]
fn an_entry_that_claims_an_old_epoch_does_not_hide_the_change_before_it() {
    for by in [Admin::Older, Admin::NamesThePlace] {
        let mut late = erin_joins_late(by);
        let junk = wire_proto::GroupCoordinatorSubmission {
            version: pigeon_core::PROTOCOL_VERSION,
            claimed_base_epoch: 0,
            candidate: pigeon_core::GroupMutationCandidate::new(Vec::new(), b"junk".to_vec())
                .unwrap()
                .encode(),
        };
        let fifth =
            coordinator_candidate(&junk, 5, late.ordered.head, late.ordered.coordination_id);
        let before = group_of(&late.erin);

        let told = read(&mut late.erin, "order-5", &fifth).unwrap();

        assert_eq!(warnings(&told), [MISSING_CHANGES]);
        let after = group_of(&late.erin);
        assert_eq!(after.coordinator_sequence, before.coordinator_sequence);
        assert!(after.changes_missing);
    }
}

#[test]
fn a_change_from_before_a_members_place_is_refused() {
    let mut late = erin_joins_late(Admin::NamesThePlace);
    read_order_from(&mut late.erin, 3, &late.order[2..]).unwrap();
    let before = group_of(&late.erin);

    for place in 1..=2 {
        let refused = read(
            &mut late.erin,
            &format!("order-{place}"),
            &late.order[place - 1],
        );
        assert!(matches!(refused, Err(Error::InvalidSignature)));
    }
    assert_eq!(group_of(&late.erin), before);
}

#[test]
fn an_entry_the_groups_coordinator_did_not_sign_raises_no_warning() {
    let mut late = erin_joins_late(Admin::NamesThePlace);
    let mut candidate = wire_proto::CoordinatorCandidate::decode(late.order[3].as_slice()).unwrap();
    candidate.receipt.as_mut().unwrap().sequence = 9;

    assert!(matches!(
        read(&mut late.erin, "forged", &candidate.encode_to_vec()),
        Err(Error::InvalidSignature)
    ));
    assert!(!group_of(&late.erin).changes_missing);
}

#[test]
fn a_member_who_is_added_again_starts_at_the_change_that_brought_them_back() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    let mut order = dave_is_added_again(Admin::NamesThePlace, &mut group, &mut ordered);
    order.push(rename(&mut group, &mut ordered, "Finches"));
    assert_eq!(group_of(&group.dave).coordinator_sequence, 3);

    read_order_from(&mut group.dave, 4, &order[3..]).unwrap();

    assert_eq!(group_of(&group.dave).name, "Finches");
    let id = group.group_id;
    assert_group_works(&mut group.owner, &mut group.dave, id, "back");
    assert_group_works(&mut group.dave, &mut group.owner, id, "back-too");
}

/// Hosts name an entry by its place, so Dave has handled this name before.
#[test]
fn a_member_who_is_added_again_is_told_of_a_gap_at_a_place_they_once_read() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    let order = dave_is_added_again(Admin::Older, &mut group, &mut ordered);

    let told = read(&mut group.dave, "order-3", &order[2]).unwrap();

    assert_eq!(warnings(&told), [MISSING_CHANGES]);
    assert!(group_of(&group.dave).changes_missing);
}

#[test]
fn a_member_whose_addition_lost_a_race_starts_at_the_change_that_landed() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    let mut erin = common::chat::client(5);
    register_pairwise_peers(&mut group.owner, &mut erin, "erin");
    promote_dave(&mut group, &mut ordered);
    let id = group.group_id;
    let erin_identity = TestIdentity::new(5).root_public();
    let invited = group
        .owner
        .execute(ClientCommand::add_group_member("invite", id, erin_identity).unwrap())
        .unwrap();
    let material = receive_pairwise_control(&mut erin, "ask", &invited.outbound[0]);
    let renamed = group
        .owner
        .execute(ClientCommand::rename_group("wrens", id, "Wrens").unwrap())
        .unwrap();
    receive_pairwise_control(&mut group.owner, "material", &material.outbound[0]);
    let renamed = ordered.next(&renamed);
    apply_candidate(&mut group.owner, "owner-renamed", renamed.clone());
    apply_candidate(&mut group.dave, "dave-renamed", renamed);
    acknowledge_relay_controls(&mut group.owner, "owner-renamed-control");
    let lost = submission_of(&group.owner);

    let carol = TestIdentity::new(3).root_public();
    let removal = group
        .dave
        .execute(ClientCommand::remove_group_member("race", id, carol).unwrap())
        .unwrap();
    let winner = ordered.next(&removal);
    apply_candidate(&mut group.owner, "owner-winner", winner.clone());
    apply_candidate(&mut group.dave, "dave-winner", winner);
    assert!(snapshot(&erin).groups.is_empty());

    let landed = submission_of(&group.owner);
    assert_ne!(landed, lost, "the owner adds Erin on the new epoch");
    let landed = coordinator_candidate(
        &landed,
        ordered.sequence + 1,
        ordered.head,
        ordered.coordination_id,
    );
    ordered.sequence += 1;
    ordered.head = receipt_hash(&landed);
    apply_candidate(&mut group.owner, "owner-landed", landed.clone());
    let (welcome, notice) = send_welcome(&mut group.owner, "erin");
    join(&mut erin, "erin", notice, welcome).unwrap();
    assert_eq!(group_of(&erin).coordinator_sequence, ordered.sequence - 1);
    read(&mut erin, "added", &landed).unwrap();

    let next = rename(&mut group, &mut ordered, "Finches");
    read(&mut erin, "next", &next).unwrap();
    assert_eq!(group_of(&erin).name, "Finches");
}

fn submission_of(admin: &TestClient) -> wire_proto::GroupCoordinatorSubmission {
    let item = snapshot(admin)
        .pending_outbound
        .into_iter()
        .rfind(|item| item.kind == wire_proto::OutboundKind::GroupCoordinator as i32)
        .expect("a change for the coordinator");
    wire_proto::GroupCoordinatorSubmission::decode(item.payload.as_slice()).unwrap()
}

#[test]
fn a_next_change_with_another_history_is_reported_as_a_fork_once() {
    let mut late = erin_joins_late(Admin::NamesThePlace);
    let (receipt, _) = pigeon_core::CoordinatorReceipt::decode_candidate(&late.order[2]).unwrap();
    let submission = wire_proto::GroupCoordinatorSubmission {
        version: pigeon_core::PROTOCOL_VERSION,
        claimed_base_epoch: receipt.claimed_base_epoch,
        candidate: wire_proto::CoordinatorCandidate::decode(late.order[2].as_slice())
            .unwrap()
            .candidate,
    };
    let other = coordinator_candidate(&submission, 3, [9; 32], late.ordered.coordination_id);

    assert_eq!(
        warnings(&read(&mut late.erin, "first", &other).unwrap()),
        [1]
    );
    assert!(read(&mut late.erin, "second", &other).is_err());
    assert_eq!(group_of(&late.erin).coordinator_sequence, 2);

    read_order_from(&mut late.erin, 3, &late.order[2..]).unwrap();
    assert_eq!(group_of(&late.erin).name, "Finches");
}

#[test]
fn an_owner_whose_first_change_was_ordered_second_is_not_warned() {
    let common::fixtures::CreatedGroup {
        mut owner, created, ..
    } = create_group_with_members(
        pigeon_core::MemoryStateStore::default(),
        [21, 22, 23],
        "create",
        "Birds",
        TestIdentity::new(COORDINATOR).root_public(),
    );
    let coordination_id = snapshot(&owner).groups[0]
        .coordination_id
        .as_slice()
        .try_into()
        .unwrap();
    let second = sequence_submission(&created, 2, [9; 32], coordination_id);

    assert!(read(&mut owner, "receipt", &second).is_err());
    assert!(!group_of(&owner).changes_missing);
}

#[test]
fn a_member_who_joins_by_link_starts_at_the_change_that_added_them() {
    let mut link = common::invite::invite_join(1, 9);
    let notice = link.notice.clone();
    common::invite::invite_reply(&mut link.joiner, "notice", &notice, common::invite::NOW);
    let welcome = ClientCommand::apply_group_welcome_drop("fetched", link.welcome).unwrap();
    link.joiner.execute(welcome).unwrap();

    assert_eq!(group_of(&link.joiner).coordinator_sequence, 1);
    apply_candidate(&mut link.joiner, "added", link.landed);
    assert_eq!(group_of(&link.joiner).coordinator_sequence, 2);
}
