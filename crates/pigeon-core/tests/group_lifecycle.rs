mod common;

use common::{EngineMember, TestIdentity, creation, engine_group, join_material};
use pigeon_core::{
    GroupAction, GroupEngine, GroupId, GroupMutationCandidate, PolicyEventKind,
    TransactionalOpenMlsStorage,
};

fn add_member(
    admin: &mut EngineMember,
    others: &mut [&mut EngineMember],
    seed: u8,
    group_id: GroupId,
    coordination_id: [u8; 32],
) -> EngineMember {
    let identity = TestIdentity::new(seed);
    let mut storage = TransactionalOpenMlsStorage::new();
    let material = join_material(
        &identity,
        &admin.identity,
        group_id,
        coordination_id,
        &mut storage,
    );
    let add = admin
        .group
        .stage_add_members(&admin.identity, &mut admin.storage, vec![material], None)
        .unwrap();
    let welcome = add.welcome().expect("an add commit must carry a Welcome");
    assert_eq!(admin.merge(add.commit()).kind, PolicyEventKind::MemberAdded);
    for member in others {
        member.merge(add.commit());
    }
    let group = GroupEngine::join_welcome(&identity, &mut storage, welcome).unwrap();
    EngineMember {
        identity,
        storage,
        group,
    }
}

#[test]
fn three_members_join_and_merge_an_owner_rename() {
    let (mut alice, [mut bob, carol]) = engine_group(
        1,
        [2, 3],
        GroupId::from_bytes([8; 32]),
        [9; 32],
        "Bird Watchers",
    );

    assert_eq!(alice.group.group_id(), bob.group.group_id());
    assert_eq!(alice.group.group_id(), carol.group.group_id());
    assert_eq!(alice.group.epoch(), 1);
    assert_eq!(bob.group.epoch(), 1);
    assert_eq!(alice.group.policy().name(), "Bird Watchers");
    assert_eq!(alice.group.policy(), bob.group.policy());
    assert_eq!(alice.group.policy(), carol.group.policy());

    let unauthorized = bob.group.stage_candidate(
        &bob.identity,
        &mut bob.storage,
        GroupAction::Rename {
            actor: bob.identity.root_public(),
            name: "Mallards".into(),
        },
    );
    assert!(unauthorized.is_err());

    let pending = alice.stage(GroupAction::Rename {
        actor: alice.identity.root_public(),
        name: "Mallards".into(),
    });
    assert_eq!(alice.group.policy().name(), "Bird Watchers");

    let local_event = alice.merge(pending.commit());
    let remote_event = bob.merge(pending.commit());

    assert_eq!(local_event.kind, PolicyEventKind::NameChanged);
    assert_eq!(local_event, remote_event);
    assert_eq!(alice.group.policy().name(), "Mallards");
    assert_eq!(alice.group.policy(), bob.group.policy());
    assert_eq!(alice.group.epoch(), 2);
    assert_eq!(bob.group.epoch(), 2);
}

#[test]
fn membership_and_admin_changes_share_one_authenticated_commit() {
    let group_id = GroupId::from_bytes([18; 32]);
    let coordination_id = [19; 32];
    let (mut alice, [mut bob, mut carol]) =
        engine_group(11, [12, 13], group_id, coordination_id, "Four Birds");
    let mut dave = add_member(
        &mut alice,
        &mut [&mut bob, &mut carol],
        14,
        group_id,
        coordination_id,
    );
    assert_eq!(alice.group.policy(), dave.group.policy());

    let promote = alice.stage(GroupAction::Promote {
        actor: alice.identity.root_public(),
        subject: bob.identity.root_public(),
    });
    alice.merge(promote.commit());
    assert_eq!(
        bob.merge(promote.commit()).kind,
        PolicyEventKind::AdminPromoted
    );
    carol.merge(promote.commit());
    dave.merge(promote.commit());

    let remove = bob.stage(GroupAction::Remove {
        actor: bob.identity.root_public(),
        subject: dave.identity.root_public(),
    });
    bob.merge(remove.commit());
    assert_eq!(
        alice.merge(remove.commit()).kind,
        PolicyEventKind::MemberRemoved
    );
    carol.merge(remove.commit());
    dave.merge(remove.commit());
    assert_eq!(alice.group.policy().members().len(), 3);
    assert_eq!(alice.group.policy(), bob.group.policy());

    let demote = alice.stage(GroupAction::Demote {
        actor: alice.identity.root_public(),
        subject: bob.identity.root_public(),
    });
    alice.merge(demote.commit());
    assert_eq!(
        bob.merge(demote.commit()).kind,
        PolicyEventKind::AdminDemoted
    );
    carol.merge(demote.commit());
    assert_eq!(alice.group.epoch(), 5);
    assert_eq!(alice.group.policy(), carol.group.policy());
}

#[test]
fn ordinary_member_leave_requires_their_signed_proposal_and_another_committer() {
    let group_id = GroupId::from_bytes([28; 32]);
    let coordination_id = [29; 32];
    let (mut alice, [mut bob, mut carol]) =
        engine_group(21, [22, 23], group_id, coordination_id, "Leaving Birds");
    assert!(
        carol
            .group
            .propose_leave(&carol.identity, &mut carol.storage)
            .is_ok()
    );
    let mut dave = add_member(
        &mut alice,
        &mut [&mut bob, &mut carol],
        24,
        group_id,
        coordination_id,
    );

    assert!(
        alice
            .group
            .propose_leave(&alice.identity, &mut alice.storage)
            .is_err(),
        "the permanent owner cannot leave"
    );
    let proposal = dave
        .group
        .propose_leave(&dave.identity, &mut dave.storage)
        .unwrap();
    let mut tampered = proposal.clone();
    *tampered.last_mut().unwrap() ^= 1;
    let dave_root = dave.identity.root_public();
    assert!(
        carol
            .group
            .stage_leave_candidate(&carol.identity, &mut carol.storage, &tampered)
            .is_err()
    );
    let leave = alice
        .group
        .stage_leave_candidate(&alice.identity, &mut alice.storage, &proposal)
        .unwrap();
    let canonical =
        GroupMutationCandidate::new(vec![proposal.clone()], leave.commit().to_vec()).unwrap();
    let event = alice
        .group
        .merge_canonical_candidate(&mut alice.storage, &canonical, &[])
        .unwrap();
    assert_eq!(event.kind, PolicyEventKind::MemberLeft);
    assert_eq!(event.actor, dave_root);
    assert_eq!(event.subjects, vec![dave_root]);
    assert_eq!(
        carol
            .group
            .merge_canonical_candidate(&mut carol.storage, &canonical, &[])
            .unwrap(),
        event
    );
    bob.group
        .merge_canonical_candidate(&mut bob.storage, &canonical, &[])
        .unwrap();
    dave.group
        .merge_canonical_candidate(&mut dave.storage, &canonical, &[proposal])
        .unwrap();
    assert_eq!(alice.group.policy().members().len(), 3);
}

#[test]
fn owner_settings_and_dissolution_are_canonical_mls_epochs() {
    let (mut alice, [mut bob, _]) = engine_group(
        31,
        [32, 33],
        GroupId::from_bytes([38; 32]),
        [39; 32],
        "Settings Birds",
    );
    let actor = alice.identity.root_public();
    let actions = [
        GroupAction::SetMesh {
            actor,
            enabled: true,
        },
        GroupAction::SetRelay {
            actor,
            relay_url: "wss://new-relay.example".into(),
        },
        GroupAction::Dissolve { actor },
    ];
    let expected = [
        PolicyEventKind::MeshChanged,
        PolicyEventKind::RelayChanged,
        PolicyEventKind::Dissolved,
    ];
    for (action, kind) in actions.into_iter().zip(expected) {
        let pending = alice.stage(action);
        let local = alice.merge(pending.commit());
        let remote = bob.merge(pending.commit());
        assert_eq!(local.kind, kind);
        assert_eq!(local, remote);
    }
    assert_eq!(alice.group.epoch(), 4);
    assert_eq!(alice.group.policy(), bob.group.policy());
    assert!(
        alice.group.policy().mesh_enabled(),
        "the setting an older version made survives later commits"
    );
    assert!(
        alice
            .group
            .stage_candidate(
                &alice.identity,
                &mut alice.storage,
                GroupAction::Rename {
                    actor,
                    name: "Too Late".into(),
                },
            )
            .is_err()
    );
}

#[test]
fn canonical_remote_commit_replaces_a_losing_local_candidate() {
    let (mut alice, [mut bob, carol]) = engine_group(
        41,
        [42, 43],
        GroupId::from_bytes([41; 32]),
        [42; 32],
        "Original",
    );
    let promote = alice.stage(GroupAction::Promote {
        actor: alice.identity.root_public(),
        subject: bob.identity.root_public(),
    });
    alice.merge(promote.commit());
    bob.merge(promote.commit());

    let winner = alice.stage(GroupAction::Promote {
        actor: alice.identity.root_public(),
        subject: carol.identity.root_public(),
    });
    bob.stage(GroupAction::Promote {
        actor: bob.identity.root_public(),
        subject: carol.identity.root_public(),
    });
    let canonical = GroupMutationCandidate::new(Vec::new(), winner.commit().to_vec()).unwrap();

    let event = bob
        .group
        .merge_canonical_candidate(&mut bob.storage, &canonical, &[])
        .unwrap();

    assert_eq!(event.kind, PolicyEventKind::AdminPromoted);
    assert_eq!(event.actor, alice.identity.root_public());
    assert!(bob.group.policy().is_admin(carol.identity.root_public()));
}

#[test]
fn group_creation_accepts_the_three_and_128_member_boundaries() {
    for member_count in [3_usize, 32, 128] {
        let owner = TestIdentity::new(200);
        let mut owner_storage = TransactionalOpenMlsStorage::new();
        let group_id = GroupId::from_bytes([48; 32]);
        let coordination_id = [49; 32];
        let mut materials = Vec::with_capacity(member_count - 1);
        for byte in 1..member_count as u8 {
            let member = TestIdentity::new(byte);
            let mut member_storage = TransactionalOpenMlsStorage::new();
            materials.push(join_material(
                &member,
                &owner,
                group_id,
                coordination_id,
                &mut member_storage,
            ));
        }
        let (group, welcome) = GroupEngine::create(
            &owner,
            &mut owner_storage,
            creation(group_id, coordination_id, format!("{member_count} Birds")),
            materials,
        )
        .unwrap();
        assert_eq!(group.policy().members().len(), member_count);
        assert_eq!(group.epoch(), 1);
        assert!(!welcome.is_empty());
    }
}

#[test]
fn owner_can_create_group_before_any_invitees_join() {
    let owner = TestIdentity::new(200);
    let joiner = TestIdentity::new(201);
    let mut storage = TransactionalOpenMlsStorage::new();
    let mut joiner_storage = TransactionalOpenMlsStorage::new();
    let group_id = GroupId::from_bytes([51; 32]);
    let (mut group, welcome) = GroupEngine::create(
        &owner,
        &mut storage,
        creation(group_id, [52; 32], "Open Event"),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(group.policy().members(), &[owner.root_public()]);
    assert_eq!(group.epoch(), 0);
    assert!(welcome.is_empty());
    let material = join_material(&joiner, &owner, group_id, [52; 32], &mut joiner_storage);
    let addition = group
        .stage_add_members(&owner, &mut storage, vec![material], None)
        .unwrap();
    assert_eq!(addition.next_policy().members().len(), 2);
    assert!(!addition.welcome().unwrap().is_empty());
}

#[test]
fn one_commit_adds_several_members_who_join_from_one_welcome() {
    let group_id = GroupId::from_bytes([61; 32]);
    let coordination_id = [62; 32];
    let (mut alice, [mut bob]) = engine_group(1, [2], group_id, coordination_id, "Flock");
    let joiners = [
        TestIdentity::new(3),
        TestIdentity::new(4),
        TestIdentity::new(5),
    ];
    let mut storages: Vec<_> = joiners
        .iter()
        .map(|_| TransactionalOpenMlsStorage::new())
        .collect();
    let materials = joiners
        .iter()
        .zip(&mut storages)
        .map(|(joiner, storage)| {
            join_material(joiner, &alice.identity, group_id, coordination_id, storage)
        })
        .collect();

    let add = alice
        .group
        .stage_add_members(&alice.identity, &mut alice.storage, materials, None)
        .unwrap();
    let event = bob.merge(add.commit());
    alice.merge(add.commit());

    let mut added: Vec<_> = joiners.iter().map(TestIdentity::root_public).collect();
    added.sort_unstable();
    assert_eq!(event.kind, PolicyEventKind::MemberAdded);
    assert_eq!(event.subjects, added);
    assert_eq!(bob.group.policy(), alice.group.policy());
    for (joiner, storage) in joiners.iter().zip(&mut storages) {
        let joined = GroupEngine::join_welcome(joiner, storage, add.welcome().unwrap()).unwrap();
        assert_eq!(joined.policy(), alice.group.policy());
        assert_eq!(joined.epoch(), alice.group.epoch());
    }
}

#[test]
fn an_add_action_without_join_material_is_refused() {
    let group_id = GroupId::from_bytes([63; 32]);
    let (mut alice, [_bob]) = engine_group(1, [2], group_id, [64; 32], "Flock");
    let keys = join_material(
        &TestIdentity::new(3),
        &alice.identity,
        group_id,
        [64; 32],
        &mut TransactionalOpenMlsStorage::new(),
    )
    .member_keys();

    assert!(
        alice
            .group
            .stage_candidate(
                &alice.identity,
                &mut alice.storage,
                GroupAction::Add {
                    actor: alice.identity.root_public(),
                    member_keys: vec![keys],
                },
            )
            .is_err()
    );
}
