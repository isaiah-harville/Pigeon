// SPDX-License-Identifier: MPL-2.0

use super::persons_tests::*;
use super::*;
use crate::directory::DeviceEvidence;
use crate::group::GroupAction;

const ELSEWHERE: [u8; 32] = [9; 32];

fn drop_admins(actor: u8, evidence: Vec<DeviceEvidence>) -> GroupAction {
    GroupAction::DropLostAdmins {
        actor: root(actor),
        evidence,
        coordination_id: ELSEWHERE,
    }
}

/// Ada's group once her next device is listed and hers are out.
fn left_by_ada() -> PigeonGroupPolicy {
    let lists = vec![list("ada", 2, &[(5, 2)])];
    let (next, event) = whole_group().apply(&drop_admins(3, lists.clone())).unwrap();
    whole_group().validate_event(&next, &event, &lists).unwrap();
    assert_eq!(event.removed, {
        let mut gone = vec![root(1), root(2)];
        gone.sort_unstable();
        gone
    });
    next
}

fn promoted_ben() -> PigeonGroupPolicy {
    let promote = GroupAction::Promote {
        actor: root(1),
        subject: root(3),
    };
    let six = GroupAction::AddPersons {
        actor: root(1),
        member_keys: keys(&[6]),
        evidence: Vec::new(),
    };
    after(&after(&whole_group(), &promote), &six)
}

#[test]
fn a_member_takes_out_lost_admin_devices_and_nobody_becomes_an_admin() {
    let next = left_by_ada();
    assert_eq!(leaves(&next), ids(&[3, 4]));
    assert!(next.lacks_admins());
    assert_eq!(next.coordination_id(), ELSEWHERE);
    let persons = next.persons().unwrap();
    assert!(persons.is_admin(&person("ada")) && !persons.is_admin(&person("ben")));
}

#[test]
fn a_member_cannot_while_a_newer_list_names_an_admin_device() {
    let lists = vec![list("ada", 2, &[(2, 1), (5, 2)])];
    let refused = whole_group().apply(&drop_admins(3, lists));
    assert_eq!(refused, Err(PolicyError::Unauthorized));
}

#[test]
fn a_member_cannot_by_a_list_that_is_not_newer() {
    let policy = after(
        &whole_group(),
        &sync(1, list("ada", 5, &[(1, 1), (2, 1)]), &[]),
    );
    for version in [4, 5] {
        let lists = vec![list("ada", version, &[(5, 2)])];
        let refused = policy.apply(&drop_admins(3, lists));
        assert_eq!(refused, Err(PolicyError::Unauthorized), "{version}");
    }
    let other_key = list_from(NEXT_KEY, &[KEY, NEXT_KEY], "ada", 5, &[(5, 2)]);
    let refused = policy.apply(&drop_admins(3, vec![other_key]));
    assert_eq!(refused, Err(PolicyError::Unauthorized));
}

#[test]
fn neither_a_lost_device_nor_a_stranger_can() {
    for actor in [1, 2, 7] {
        let lists = vec![list("ada", 2, &[(5, 2)])];
        let refused = whole_group().apply(&drop_admins(actor, lists));
        assert_eq!(refused, Err(PolicyError::Unauthorized), "{actor}");
    }
}

#[test]
fn a_member_cannot_stay_in_the_mailbox_or_take_the_group_to_another_relay() {
    let lists = vec![list("ada", 2, &[(5, 2)])];
    let stays = GroupAction::DropLostAdmins {
        actor: root(3),
        evidence: lists.clone(),
        coordination_id: whole_group().coordination_id(),
    };
    assert_eq!(whole_group().apply(&stays), Err(PolicyError::Unauthorized));
    let plain = sync(3, lists[0].clone(), &[]);
    assert_eq!(whole_group().apply(&plain), Err(PolicyError::Unauthorized));

    let (next, _) = whole_group().apply(&drop_admins(3, lists.clone())).unwrap();
    let changes: [fn(&mut PigeonGroupPolicy); 4] = [
        |policy| policy.relay_url = "wss://other.example/ws".into(),
        |policy| policy.coordinator_public_key = root(98),
        |policy| policy.name = "Mine".into(),
        |policy| policy.member_keys.extend(keys(&[5])),
    ];
    for change in changes {
        let mut changed = next.clone();
        change(&mut changed);
        let checked = whole_group().authenticate_candidate(&changed, root(3), &lists);
        assert!(checked.is_err());
    }
}

#[test]
fn one_admin_with_a_working_device_is_enough_to_refuse() {
    let policy = promoted_ben();
    let ada = list("ada", 2, &[(5, 2)]);
    let ben_kept = list("ben", 2, &[(4, 1)]);
    for lists in [vec![ada.clone()], vec![ada, ben_kept]] {
        let refused = policy.apply(&drop_admins(6, lists));
        assert_eq!(refused, Err(PolicyError::Unauthorized));
    }
}

#[test]
fn lists_of_every_admin_together_take_out_all_their_devices() {
    let ada = list("ada", 2, &[(5, 2)]);
    let ben = list("ben", 2, &[]);
    let lists = vec![ada.clone(), ben.clone()];
    let (next, event) = promoted_ben()
        .apply(&drop_admins(6, lists.clone()))
        .unwrap();
    promoted_ben()
        .validate_event(&next, &event, &lists)
        .unwrap();
    assert_eq!(leaves(&next), ids(&[6]));

    let twice = vec![ada.clone(), ben, ada];
    let refused = promoted_ben().apply(&drop_admins(6, twice));
    assert_eq!(refused, Err(PolicyError::Unauthorized));
}

#[test]
fn a_list_of_someone_who_is_no_admin_has_no_place_in_it() {
    let lists = vec![list("ada", 2, &[(5, 2)]), list("ben", 2, &[(3, 1)])];
    let refused = whole_group().apply(&drop_admins(3, lists));
    assert_eq!(refused, Err(PolicyError::Unauthorized));
}

#[test]
fn without_an_admin_device_members_commit_requests_and_nothing_else() {
    let policy = left_by_ada();
    let back = after(&policy, &sync(3, list("ada", 2, &[(5, 2)]), &[5]));
    assert_eq!(back.admins(), [root(5)]);
    let again = sync(3, list("ben", 2, &[(3, 1)]), &[]);
    assert_eq!(back.apply(&again), Err(PolicyError::Unauthorized));

    let actor = root(3);
    let refused = [
        GroupAction::Promote {
            actor,
            subject: actor,
        },
        GroupAction::RemovePerson {
            actor,
            person: person("ada"),
        },
        GroupAction::Rename {
            actor,
            name: "Mine".into(),
        },
        GroupAction::Dissolve { actor },
        GroupAction::SetRelay {
            actor,
            relay_url: "wss://other.example/ws".into(),
        },
        GroupAction::AddPersons {
            actor,
            member_keys: keys(&[6]),
            evidence: Vec::new(),
        },
        drop_admins(3, vec![list("ada", 3, &[])]),
    ];
    for action in refused {
        assert_eq!(
            policy.apply(&action),
            Err(PolicyError::Unauthorized),
            "{action:?}"
        );
    }
}

#[test]
fn only_a_group_without_admin_devices_takes_a_member_as_the_adder() {
    let id = |seed| crate::identity::MemberId::of(&root(seed));
    let without = left_by_ada();
    assert!(without.may_have_added(id(3), root(4)));
    let back = after(&without, &sync(3, list("ada", 2, &[(5, 2)]), &[5]));
    assert!(back.may_have_added(id(3), root(5)));
    assert!(!back.may_have_added(id(3), root(4)));
    assert!(!back.may_have_added(id(7), root(5)));
    assert!(back.may_have_added(id(5), root(4)));
}
