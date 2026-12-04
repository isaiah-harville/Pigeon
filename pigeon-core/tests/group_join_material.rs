mod common;

use common::{COORDINATOR, TestIdentity};
use pigeon_core::{
    CoordinatorBinding, GroupId, GroupJoinMaterial, GroupJoinRequest, GroupMemberKeys,
    PigeonGroupPolicy, PolicyError, TransactionalOpenMlsStorage,
};

#[test]
fn creator_signs_the_exact_group_join_request() {
    let creator = TestIdentity::new(1);
    let request = GroupJoinRequest::create(
        &creator,
        GroupId::from_bytes([7; 32]),
        [9; 32],
        "https://relay.example",
    )
    .unwrap();
    let decoded = GroupJoinRequest::decode(&request.encode()).unwrap();

    assert_eq!(decoded.requester_identity(), creator.root_public());
    assert_eq!(decoded.group_id(), GroupId::from_bytes([7; 32]));
    assert_eq!(decoded.coordination_id(), [9; 32]);
    assert_eq!(decoded.relay_url(), "https://relay.example");
}

#[test]
fn join_material_binds_device_owned_keys_to_group_and_creator() {
    let creator = TestIdentity::new(1);
    let member = TestIdentity::new(20);
    let group_id = GroupId::from_bytes([7; 32]);
    let coordination_id = [9; 32];
    let mut storage = TransactionalOpenMlsStorage::new();

    let material = GroupJoinMaterial::issue(
        &member,
        creator.root_public(),
        group_id,
        coordination_id,
        &mut storage,
    )
    .unwrap();
    let decoded = GroupJoinMaterial::decode(&material.encode()).unwrap();

    decoded
        .verify_for(creator.root_public(), group_id, coordination_id)
        .unwrap();
    assert_eq!(decoded.member_identity(), member.root_public());
    assert_eq!(
        decoded.capability_public_key(),
        member.capability.verifying_key().to_bytes()
    );
    assert_eq!(
        decoded.recovery_public_key(),
        member.recovery.verifying_key().to_bytes()
    );
}

#[test]
fn join_material_is_not_reusable_across_groups_or_creators() {
    let creator = TestIdentity::new(1);
    let other_creator = TestIdentity::new(2);
    let member = TestIdentity::new(20);
    let group_id = GroupId::from_bytes([7; 32]);
    let coordination_id = [9; 32];
    let mut storage = TransactionalOpenMlsStorage::new();
    let material = GroupJoinMaterial::issue(
        &member,
        creator.root_public(),
        group_id,
        coordination_id,
        &mut storage,
    )
    .unwrap();

    assert!(
        material
            .verify_for(other_creator.root_public(), group_id, coordination_id)
            .is_err()
    );
    assert!(
        material
            .verify_for(
                creator.root_public(),
                GroupId::from_bytes([8; 32]),
                coordination_id,
            )
            .is_err()
    );
    assert!(
        material
            .verify_for(creator.root_public(), group_id, [10; 32])
            .is_err()
    );
}

#[test]
fn group_policy_authenticates_every_member_key_binding() {
    let creator = TestIdentity::new(1);
    let bob = TestIdentity::new(20);
    let carol = TestIdentity::new(30);
    let group_id = GroupId::from_bytes([7; 32]);
    let coordination_id = [9; 32];
    let owner = creator.root_public();
    let keys = [&creator, &bob, &carol]
        .into_iter()
        .map(|identity| GroupMemberKeys::issue(identity, owner, group_id).unwrap())
        .collect();
    let policy = PigeonGroupPolicy::new(
        group_id,
        owner,
        keys,
        "Birds",
        "https://relay.example",
        CoordinatorBinding::new(
            coordination_id,
            TestIdentity::new(COORDINATOR).root_public(),
        ),
    )
    .unwrap();

    let decoded = PigeonGroupPolicy::decode(&policy.encode()).unwrap();
    assert_eq!(
        decoded.member_capability_key(bob.root_public()),
        Some(bob.capability.verifying_key().to_bytes())
    );

    let cross_group =
        GroupMemberKeys::issue(&TestIdentity::new(40), owner, GroupId::from_bytes([8; 32]))
            .unwrap();
    assert_eq!(
        PigeonGroupPolicy::new(
            group_id,
            owner,
            vec![
                GroupMemberKeys::issue(&creator, owner, group_id).unwrap(),
                GroupMemberKeys::issue(&bob, owner, group_id).unwrap(),
                cross_group,
            ],
            "Birds",
            "https://relay.example",
            CoordinatorBinding::new(
                coordination_id,
                TestIdentity::new(COORDINATOR).root_public()
            ),
        ),
        Err(PolicyError::InvalidRoster)
    );
}

#[test]
fn admin_invite_separates_key_package_consumer_from_permanent_owner() {
    let owner = TestIdentity::new(1);
    let admin = TestIdentity::new(10);
    let member = TestIdentity::new(20);
    let group_id = GroupId::from_bytes([7; 32]);
    let coordination_id = [9; 32];
    let request = GroupJoinRequest::create_for_owner(
        &admin,
        owner.root_public(),
        group_id,
        coordination_id,
        "https://relay.example",
    )
    .unwrap();
    assert_eq!(request.requester_identity(), admin.root_public());
    assert_eq!(request.owner_identity(), owner.root_public());

    let mut storage = TransactionalOpenMlsStorage::new();
    let material = GroupJoinMaterial::issue_for(
        &member,
        request.requester_identity(),
        request.owner_identity(),
        group_id,
        coordination_id,
        &mut storage,
    )
    .unwrap();
    material
        .verify_for_requester(
            admin.root_public(),
            owner.root_public(),
            group_id,
            coordination_id,
        )
        .unwrap();
    assert!(
        material
            .verify_for_requester(
                owner.root_public(),
                admin.root_public(),
                group_id,
                coordination_id,
            )
            .is_err()
    );
}
