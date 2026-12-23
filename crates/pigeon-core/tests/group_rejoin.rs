//! Who can add members, and who can come back: a promoted admin's Welcome
//! opens, a removed member rejoins, and an old Welcome reopens nothing.

mod common;

use common::fixtures::*;
use common::invite::{NOW, invite_join, invite_reply};
use common::order::*;
use common::*;
use pigeon_core::{ClientCommand, Error, GroupId};

#[test]
fn an_admin_who_joined_by_welcome_adds_a_member_who_can_join() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    promote_dave(&mut group, &mut ordered);
    let mut erin = common::chat::client(5);
    register_pairwise_peers(&mut group.dave, &mut erin, "erin");

    let (welcome, notice, _) = add(
        &mut group.dave,
        &mut erin,
        5,
        group.group_id,
        &mut ordered,
        "erin",
    );
    join(&mut erin, "erin", notice, welcome).unwrap();

    assert_group_works(&mut group.dave, &mut erin, group.group_id, "hello-erin");
}

#[test]
fn a_removed_member_rejoins_when_an_admin_adds_them_again() {
    for knows_of_removal in [true, false] {
        let mut group = create_group_with_dave();
        let mut ordered = Ordered::after(&group);
        let removal = remove_dave(&mut group, &mut ordered);
        if knows_of_removal {
            let before = checkpoint(&group.dave).openmls_checkpoint.len();
            apply_candidate(&mut group.dave, "dave-removed", removal);
            let after = checkpoint(&group.dave).openmls_checkpoint.len();
            assert!(
                after < before / 2,
                "the group's state is deleted: {after} of {before}"
            );
        }

        let (welcome, notice, _) = add(
            &mut group.owner,
            &mut group.dave,
            4,
            group.group_id,
            &mut ordered,
            "again",
        );
        join(&mut group.dave, "again", notice, welcome).unwrap();

        let groups = snapshot(&group.dave).groups;
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].epoch, snapshot(&group.owner).groups[0].epoch);
        let id = group.group_id;
        assert_group_works(&mut group.owner, &mut group.dave, id, "welcome-back");
        assert_group_works(&mut group.dave, &mut group.owner, id, "thanks");
    }
}

#[test]
fn a_welcome_from_before_the_removal_does_not_reopen_the_group() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    let removal = remove_dave(&mut group, &mut ordered);
    apply_candidate(&mut group.dave, "dave-removed", removal);
    let id = group.group_id;
    let (welcome, notice, _) = add(
        &mut group.owner,
        &mut group.dave,
        4,
        id,
        &mut ordered,
        "held",
    );
    // The last epoch Dave saw is already past the one this Welcome opens.
    let mut state = checkpoint(&group.dave);
    state.groups[0].epoch = snapshot(&group.owner).groups[0].epoch;
    let mut dave = common::chat::launched(state, 4);

    let replayed = join(&mut dave, "held", notice, welcome);

    assert!(
        matches!(replayed, Err(Error::InvalidSignature)),
        "{replayed:?}"
    );
    let dave_identity = TestIdentity::new(4).root_public().to_vec();
    assert!(
        !snapshot(&dave).groups[0]
            .member_identities
            .contains(&dave_identity)
    );
}

#[test]
fn someone_who_was_not_an_admin_cannot_bring_a_removed_member_back() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    let id = group.group_id;
    let mut erin = common::chat::client(5);
    register_pairwise_peers(&mut group.owner, &mut erin, "owner-erin");
    register_pairwise_peers(&mut group.dave, &mut erin, "dave-erin");
    let (welcome, notice, added) = add(&mut group.owner, &mut erin, 5, id, &mut ordered, "erin");
    join(&mut erin, "erin", notice, welcome).unwrap();
    acknowledge_all(&mut group.owner, "owner-added");
    apply_candidate(&mut group.dave, "dave-sees-erin", added);
    // Erin reads the coordinator's log from the start, as Dave did.
    let chain_before_removal = checkpoint(&group.dave).groups[0].coordinator_chain.clone();
    let removal = remove_dave(&mut group, &mut ordered);
    apply_candidate(&mut group.dave, "dave-removed", removal.clone());
    let promoted = group
        .owner
        .execute(
            ClientCommand::promote_group_admin("promote", id, TestIdentity::new(5).root_public())
                .unwrap(),
        )
        .unwrap();
    let promotion = ordered.next(&promoted);
    let mut state = checkpoint(&erin);
    state.groups[0].coordinator_chain = chain_before_removal;
    let mut erin = common::chat::launched(state, 5);
    apply_candidate(&mut erin, "erin-sees-removal", removal);
    apply_candidate(&mut erin, "erin-promoted", promotion);

    let (welcome, notice, _) = add(&mut erin, &mut group.dave, 4, id, &mut ordered, "again");
    let refused = join(&mut group.dave, "again", notice, welcome);

    assert!(
        matches!(refused, Err(Error::InvalidSignature)),
        "{refused:?}"
    );
}

#[test]
fn a_group_joined_under_an_older_configuration_can_add_members() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    promote_dave(&mut group, &mut ordered);
    let mut state = checkpoint(&group.dave);
    let flag = b"use_ratchet_tree_extension";
    let on = 2;
    let off = 1;
    let mut changed = 0;
    for index in flag.len()..state.openmls_checkpoint.len() {
        if state.openmls_checkpoint[..index].ends_with(flag) {
            assert_eq!(state.openmls_checkpoint[index], on);
            state.openmls_checkpoint[index] = off;
            changed += 1;
        }
    }
    assert!(changed > 0);
    let mut dave = common::chat::launched(state, 4);
    let mut erin = common::chat::client(5);
    register_pairwise_peers(&mut dave, &mut erin, "erin");

    let (welcome, notice, _) = add(
        &mut dave,
        &mut erin,
        5,
        group.group_id,
        &mut ordered,
        "erin",
    );

    join(&mut erin, "erin", notice, welcome).unwrap();
}

#[test]
fn a_member_who_is_added_again_follows_later_changes() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    let mut order = dave_is_added_again(Admin::Older, &mut group, &mut ordered);
    order.push(rename(&mut group, &mut ordered, "Finches"));

    read_order(&mut group.dave, &order).unwrap();

    let (dave, owner) = (snapshot(&group.dave), snapshot(&group.owner));
    assert_eq!(dave.groups[0].epoch, owner.groups[0].epoch);
    assert_eq!(dave.groups[0].coordinator_sequence, 5);
    let id = group.group_id;
    assert_group_works(&mut group.owner, &mut group.dave, id, "after-rename");
    assert_group_works(&mut group.dave, &mut group.owner, id, "after-rename-back");
}

#[test]
fn a_member_who_is_added_again_takes_nothing_from_before_the_removal() {
    let mut group = create_group_with_dave();
    let mut ordered = Ordered::after(&group);
    let order = dave_is_added_again(Admin::Older, &mut group, &mut ordered);
    let removal = order[2].clone();
    let joined = snapshot(&group.dave).groups;

    for (place, entry) in (1..).zip(&order) {
        let read = apply_candidate(&mut group.dave, &format!("order-{place}"), entry.clone());
        assert!(
            read.events.is_empty() && read.outbound.is_empty(),
            "entry {place} is history"
        );
    }
    let caught_up = snapshot(&group.dave);
    assert_eq!(caught_up.groups[0].epoch, joined[0].epoch);
    assert_eq!(caught_up.groups[0].coordinator_sequence, 4);

    read_order(&mut group.dave, &order).unwrap();
    apply_candidate(&mut group.dave, "removal-again", removal);
    assert_eq!(snapshot(&group.dave).groups, caught_up.groups);
    let id = group.group_id;
    assert_group_works(&mut group.owner, &mut group.dave, id, "still-in");
    assert_group_works(&mut group.dave, &mut group.owner, id, "still-in-back");
}

#[test]
fn a_member_who_joined_by_link_can_be_added_again_from_the_admins_contacts() {
    let mut link = invite_join(1, 9);
    let notice = link.notice.clone();
    invite_reply(&mut link.joiner, "notice", &notice, NOW);
    link.joiner
        .execute(ClientCommand::apply_group_welcome_drop("joined", link.welcome).unwrap())
        .unwrap();
    register_pairwise_peers(&mut link.admin, &mut link.joiner, "link");
    acknowledge_all(&mut link.admin, "settled");
    let group_id = GroupId::from_bytes(link.group.group_id.clone().try_into().unwrap());
    let member = TestIdentity::new(9).root_public();
    let mut ordered = Ordered {
        sequence: 2,
        head: receipt_hash(&link.landed),
        coordination_id: link.group.coordination_id.clone().try_into().unwrap(),
    };
    let removed = link
        .admin
        .execute(ClientCommand::remove_group_member("remove", group_id, member).unwrap())
        .unwrap();
    let removal = ordered.next(&removed);
    apply_candidate(&mut link.admin, "admin-remove", removal.clone());
    acknowledge_all(&mut link.admin, "removed");
    apply_candidate(&mut link.joiner, "joiner-removed", removal);

    let (admin, joiner) = (&mut link.admin, &mut link.joiner);
    let (welcome, notice, _) = add(admin, joiner, 9, group_id, &mut ordered, "again");
    join(joiner, "again", notice, welcome).unwrap();

    let id = group_id;
    assert_group_works(&mut link.admin, &mut link.joiner, id, "back");
    assert_group_works(&mut link.joiner, &mut link.admin, id, "back-too");
}
