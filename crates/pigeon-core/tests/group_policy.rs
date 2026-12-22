mod common;

use common::{COORDINATOR, TestIdentity};
use pigeon_core::{
    CoordinatorBinding, GroupAction, GroupId, GroupMemberKeys, GroupRelayControl,
    GroupRelayControlKind, PigeonGroupPolicy, PolicyError, SigningPublicKey, validate_transition,
};
use sha2::{Digest, Sha256};

const GROUP_ID: GroupId = GroupId::from_bytes([9; 32]);
const COORDINATION_ID: [u8; 32] = [8; 32];

fn root(byte: u8) -> SigningPublicKey {
    TestIdentity::new(byte).root_public()
}

fn member_keys(byte: u8) -> GroupMemberKeys {
    GroupMemberKeys::issue(&TestIdentity::new(byte), root(1), GROUP_ID).unwrap()
}

fn coordinator_key() -> SigningPublicKey {
    TestIdentity::new(COORDINATOR).root_public()
}

fn new_policy(member_keys: Vec<GroupMemberKeys>) -> Result<PigeonGroupPolicy, PolicyError> {
    PigeonGroupPolicy::new(
        GROUP_ID,
        root(1),
        member_keys,
        "Friends",
        "https://relay.example",
        CoordinatorBinding::new(COORDINATION_ID, coordinator_key()),
    )
}

fn policy() -> PigeonGroupPolicy {
    let mut policy = new_policy(vec![member_keys(1), member_keys(2), member_keys(3)]).unwrap();
    policy = policy
        .apply(&GroupAction::Promote {
            actor: root(1),
            subject: root(2),
        })
        .unwrap()
        .0;
    policy
}

#[test]
fn policy_role_matrix_is_fail_closed() {
    let policy = policy();
    let four_members = policy
        .apply(&GroupAction::Add {
            actor: root(2),
            member_keys: vec![member_keys(4)],
        })
        .unwrap()
        .0;
    assert!(
        four_members
            .apply(&GroupAction::Leave {
                actor: root(3),
                committer: root(2),
            })
            .is_ok()
    );
    assert!(
        policy
            .apply(&GroupAction::Add {
                actor: root(3),
                member_keys: vec![member_keys(4)],
            })
            .is_err()
    );
    assert!(
        policy
            .apply(&GroupAction::Leave {
                actor: root(3),
                committer: root(2),
            })
            .is_ok(),
        "a member can leave while the owner remains"
    );
    assert!(
        policy
            .apply(&GroupAction::Leave {
                actor: root(1),
                committer: root(2),
            })
            .is_err()
    );
    assert!(
        policy
            .apply(&GroupAction::Demote {
                actor: root(2),
                subject: root(2),
            })
            .is_err()
    );
    assert!(
        policy
            .apply(&GroupAction::Rename {
                actor: root(2),
                name: "no".into(),
            })
            .is_err()
    );
    assert!(
        policy
            .apply(&GroupAction::SetMesh {
                actor: root(1),
                enabled: true,
            })
            .is_ok()
    );
}

#[test]
fn owner_and_terminal_invariants_cannot_be_bypassed() {
    let policy = policy();
    assert!(
        policy
            .apply(&GroupAction::Remove {
                actor: root(2),
                subject: root(1),
            })
            .is_err()
    );
    assert!(
        policy
            .apply(&GroupAction::Demote {
                actor: root(2),
                subject: root(1),
            })
            .is_err()
    );
    let dissolved = policy
        .apply(&GroupAction::Dissolve { actor: root(1) })
        .unwrap()
        .0;
    assert!(
        dissolved
            .apply(&GroupAction::SetMesh {
                actor: root(1),
                enabled: true,
            })
            .is_err()
    );
}

#[test]
fn roster_bounds_and_duplicates_are_rejected() {
    assert!(
        new_policy(vec![member_keys(1), member_keys(1), member_keys(3)]).is_err(),
        "duplicate member identities and key bindings must fail"
    );

    let members = (1u8..=128).map(member_keys).collect();
    let at_cap = new_policy(members).unwrap();
    assert_eq!(at_cap.members().len(), 128);
    assert!(
        at_cap
            .apply(&GroupAction::Add {
                actor: root(1),
                member_keys: vec![member_keys(129)],
            })
            .is_err()
    );
}

#[test]
fn membership_transitions_derive_exact_relay_capability_changes() {
    let initial = new_policy(vec![member_keys(1), member_keys(2), member_keys(3)]).unwrap();
    let (promoted, promoted_event) = initial
        .apply(&GroupAction::Promote {
            actor: root(1),
            subject: root(2),
        })
        .unwrap();
    let promote = GroupRelayControl::for_transition(&initial, &promoted, 1, 2, &promoted_event)
        .unwrap()
        .unwrap();
    assert_eq!(promote.kind(), GroupRelayControlKind::ReplaceAll);
    assert!(promote.capabilities().iter().any(|capability| {
        capability.public_key() == member_keys(2).capability_public_key()
            && capability.can_control()
    }));
    let (demoted, demoted_event) = promoted
        .apply(&GroupAction::Demote {
            actor: root(1),
            subject: root(2),
        })
        .unwrap();
    let demote = GroupRelayControl::for_transition(&promoted, &demoted, 2, 3, &demoted_event)
        .unwrap()
        .unwrap();
    assert_eq!(demote.kind(), GroupRelayControlKind::ReplaceAll);

    let prior = policy();
    let dave_keys = member_keys(4);
    let dave_capability = dave_keys.capability_public_key();
    let (with_dave, added) = prior
        .apply(&GroupAction::Add {
            actor: root(2),
            member_keys: vec![dave_keys],
        })
        .unwrap();
    let grant = GroupRelayControl::for_transition(&prior, &with_dave, 1, 2, &added)
        .unwrap()
        .unwrap();
    assert_eq!(grant.kind(), GroupRelayControlKind::ReplaceAll);
    assert!(
        grant
            .capabilities()
            .iter()
            .any(|capability| capability.public_key() == dave_capability)
    );
    assert_eq!(grant.coordination_id(), COORDINATION_ID);
    assert_eq!(GroupRelayControl::decode(&grant.encode()).unwrap(), grant);

    let (without_dave, removed) = with_dave
        .apply(&GroupAction::Remove {
            actor: root(2),
            subject: root(4),
        })
        .unwrap();
    let revoke = GroupRelayControl::for_transition(&with_dave, &without_dave, 2, 3, &removed)
        .unwrap()
        .unwrap();
    assert_eq!(revoke.kind(), GroupRelayControlKind::ReplaceAll);
    assert!(
        !revoke
            .capabilities()
            .iter()
            .any(|capability| capability.public_key() == dave_capability)
    );

    let (renamed, renamed_event) = without_dave
        .apply(&GroupAction::Rename {
            actor: root(1),
            name: "Best Friends".into(),
        })
        .unwrap();
    let renamed_control =
        GroupRelayControl::for_transition(&without_dave, &renamed, 3, 4, &renamed_event)
            .unwrap()
            .unwrap();
    assert_eq!(renamed_control.kind(), GroupRelayControlKind::ReplaceAll);
    assert!(GroupRelayControl::for_transition(&prior, &renamed, 1, 2, &added).is_err());

    let (dissolved, dissolved_event) = renamed
        .apply(&GroupAction::Dissolve { actor: root(1) })
        .unwrap();
    let terminal = GroupRelayControl::for_transition(&renamed, &dissolved, 4, 5, &dissolved_event)
        .unwrap()
        .unwrap();
    assert_eq!(terminal.kind(), GroupRelayControlKind::RevokeAll);
    assert!(terminal.capabilities().is_empty());
    assert_eq!(
        GroupRelayControl::decode(&terminal.encode()).unwrap(),
        terminal
    );
}

#[test]
fn coordinator_signing_key_is_bound_into_the_policy() {
    let policy = policy();
    assert_eq!(policy.coordinator_public_key(), coordinator_key());
    assert_eq!(PigeonGroupPolicy::decode(&policy.encode()).unwrap(), policy);
}

#[test]
fn deterministic_policy_vectors_are_stable() {
    let initial = new_policy(vec![member_keys(1), member_keys(2), member_keys(3)]).unwrap();
    let renamed = initial
        .apply(&GroupAction::Rename {
            actor: root(1),
            name: "Best Friends".into(),
        })
        .unwrap()
        .0;
    let mesh = renamed
        .apply(&GroupAction::SetMesh {
            actor: root(1),
            enabled: true,
        })
        .unwrap()
        .0;

    let hashes: Vec<String> = [initial, renamed, mesh]
        .iter()
        .map(|policy| {
            Sha256::digest(policy.encode())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        })
        .collect();
    assert_eq!(
        hashes,
        [
            "771a9618850fe32b6a69fc87d2bddfa1417425cee4ed01932797eee21afd3ea1",
            "2a2686fa1edf4baced88fcd914c75c38e7667c9fd0183cfa776d1769f6a3f8dc",
            "66becf9f4658f08a485c5465d0e920cd0757d382c053c28c153f75e2a77a3e87",
        ]
    );
}

#[test]
fn transition_requires_exactly_the_authenticated_action() {
    let prior = policy();
    let action = GroupAction::Rename {
        actor: root(1),
        name: "Best Friends".into(),
    };
    let (next, _) = prior.apply(&action).unwrap();
    validate_transition(&prior, &next, &action).unwrap();

    let mut bytes = next.encode();
    let mut decoded = PigeonGroupPolicy::decode(&bytes).unwrap();
    assert_eq!(decoded.encode(), bytes);
    bytes.reverse();
    assert!(PigeonGroupPolicy::decode(&bytes).is_err());

    decoded = decoded
        .apply(&GroupAction::SetMesh {
            actor: root(1),
            enabled: true,
        })
        .unwrap()
        .0;
    assert!(matches!(
        validate_transition(&prior, &decoded, &action),
        Err(PolicyError::InvalidRevision)
    ));
}

#[test]
fn names_must_already_be_canonical_nfc() {
    let policy = policy();
    assert!(
        policy
            .apply(&GroupAction::Rename {
                actor: root(1),
                name: "Cafe\u{301}".into(),
            })
            .is_err()
    );
    assert!(
        policy
            .apply(&GroupAction::Rename {
                actor: root(1),
                name: "Café".into(),
            })
            .is_ok()
    );
    assert!(
        policy
            .apply(&GroupAction::Rename {
                actor: root(1),
                name: "Alice\u{202e}Bob".into(),
            })
            .is_err()
    );
    assert!(
        policy
            .apply(&GroupAction::Rename {
                actor: root(1),
                name: "x".repeat(65),
            })
            .is_err()
    );
}

#[test]
fn one_add_event_names_every_member_of_its_batch() {
    let (next, event) = policy()
        .apply(&GroupAction::Add {
            actor: root(2),
            member_keys: vec![member_keys(6), member_keys(4), member_keys(5)],
        })
        .unwrap();

    let mut added = vec![root(4), root(5), root(6)];
    added.sort_unstable();
    assert_eq!(event.subjects, added);
    assert_eq!(next.members().len(), 6);
    assert_eq!(event.revision, policy().revision() + 1);
}

#[test]
fn a_batch_with_one_member_that_cannot_join_adds_nobody() {
    let policy = policy();
    for batch in [
        vec![member_keys(4), member_keys(2)],
        vec![member_keys(4), member_keys(4)],
        Vec::new(),
    ] {
        assert_eq!(
            policy.apply(&GroupAction::Add {
                actor: root(2),
                member_keys: batch,
            }),
            Err(PolicyError::InvalidRoster)
        );
    }
    let foreign = GroupMemberKeys::issue(&TestIdentity::new(5), root(3), GROUP_ID).unwrap();
    assert!(
        policy
            .apply(&GroupAction::Add {
                actor: root(2),
                member_keys: vec![member_keys(4), foreign],
            })
            .is_err()
    );
}

#[test]
fn a_batch_may_not_grow_the_group_past_its_maximum() {
    let policy = policy();
    let room = pigeon_core::MAX_GROUP_MEMBERS - policy.members().len();
    let batch = |count: usize| -> Vec<_> {
        (0..count)
            .map(|index| member_keys(10 + index as u8))
            .collect()
    };

    assert!(
        policy
            .apply(&GroupAction::Add {
                actor: root(1),
                member_keys: batch(room),
            })
            .is_ok()
    );
    assert_eq!(
        policy.apply(&GroupAction::Add {
            actor: root(1),
            member_keys: batch(room + 1),
        }),
        Err(PolicyError::InvalidRoster)
    );
}
