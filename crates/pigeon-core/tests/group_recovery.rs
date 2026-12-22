mod common;

use common::{COORDINATOR, TestIdentity};
use pigeon_core::{
    CoordinatorBinding, GroupAction, GroupId, GroupMemberKeys, PigeonGroupPolicy,
    RecoveryCertificate, RecoveryEndorsement, RecoveryError, RecoveryProposal,
};

const GROUP_ID: GroupId = GroupId::from_bytes([9; 32]);
const COORDINATION_ID: [u8; 32] = [8; 32];
const EPOCH: u64 = 4;
const RECEIPT_HEAD: [u8; 32] = [7; 32];

fn member_keys(byte: u8) -> GroupMemberKeys {
    GroupMemberKeys::issue(
        &TestIdentity::new(byte),
        TestIdentity::new(1).root_public(),
        GROUP_ID,
    )
    .unwrap()
}

fn policy_with_non_owner_admins() -> PigeonGroupPolicy {
    let mut policy = PigeonGroupPolicy::new(
        GROUP_ID,
        TestIdentity::new(1).root_public(),
        (1..=4).map(member_keys).collect(),
        "Friends",
        "https://relay.example",
        CoordinatorBinding::new(
            COORDINATION_ID,
            TestIdentity::new(COORDINATOR).root_public(),
        ),
    )
    .unwrap();
    for admin in [2, 3] {
        policy = policy
            .apply(&GroupAction::Promote {
                actor: TestIdentity::new(1).root_public(),
                subject: TestIdentity::new(admin).root_public(),
            })
            .unwrap()
            .0;
    }
    policy
}

fn replacement() -> CoordinatorBinding {
    CoordinatorBinding::new([44; 32], TestIdentity::new(61).root_public())
}

#[test]
fn strict_majority_of_non_owner_admins_recovers_without_owner() {
    let policy = policy_with_non_owner_admins();
    let proposal = RecoveryProposal::new(
        &policy,
        EPOCH,
        RECEIPT_HEAD,
        "https://replacement.example",
        replacement(),
    )
    .unwrap();
    let certificate = RecoveryCertificate::new(
        proposal.clone(),
        vec![
            RecoveryEndorsement::sign(&proposal, &TestIdentity::new(2)).unwrap(),
            RecoveryEndorsement::sign(&proposal, &TestIdentity::new(3)).unwrap(),
        ],
    )
    .unwrap();

    certificate.verify(&policy, EPOCH, RECEIPT_HEAD).unwrap();
    assert_eq!(
        RecoveryCertificate::decode(&certificate.encode()).unwrap(),
        certificate
    );
}

#[test]
fn recovery_rejects_minorities_removed_members_and_stale_contexts() {
    let policy = policy_with_non_owner_admins();
    let proposal = RecoveryProposal::new(
        &policy,
        EPOCH,
        RECEIPT_HEAD,
        "wss://replacement.example/ws",
        replacement(),
    )
    .unwrap();
    let minority = RecoveryCertificate::new(
        proposal.clone(),
        vec![RecoveryEndorsement::sign(&proposal, &TestIdentity::new(2)).unwrap()],
    )
    .unwrap();
    assert_eq!(
        minority.verify(&policy, EPOCH, RECEIPT_HEAD),
        Err(RecoveryError::InsufficientQuorum)
    );

    let removed = RecoveryCertificate::new(
        proposal.clone(),
        vec![RecoveryEndorsement::sign(&proposal, &TestIdentity::new(4)).unwrap()],
    )
    .unwrap();
    assert_eq!(
        removed.verify(&policy, EPOCH, RECEIPT_HEAD),
        Err(RecoveryError::UnauthorizedSigner)
    );
    assert_eq!(
        minority.verify(&policy, EPOCH + 1, RECEIPT_HEAD),
        Err(RecoveryError::InvalidContext)
    );
    assert_eq!(
        minority.verify(&policy, EPOCH, [6; 32]),
        Err(RecoveryError::InvalidContext)
    );
}

#[test]
fn owner_is_required_only_when_there_are_no_non_owner_admins() {
    let policy = PigeonGroupPolicy::new(
        GROUP_ID,
        TestIdentity::new(1).root_public(),
        (1..=3).map(member_keys).collect(),
        "Friends",
        "https://relay.example",
        CoordinatorBinding::new(
            COORDINATION_ID,
            TestIdentity::new(COORDINATOR).root_public(),
        ),
    )
    .unwrap();
    let proposal = RecoveryProposal::new(
        &policy,
        EPOCH,
        RECEIPT_HEAD,
        "https://replacement.example",
        replacement(),
    )
    .unwrap();
    let certificate = RecoveryCertificate::new(
        proposal.clone(),
        vec![RecoveryEndorsement::sign(&proposal, &TestIdentity::new(1)).unwrap()],
    )
    .unwrap();

    certificate.verify(&policy, EPOCH, RECEIPT_HEAD).unwrap();
}
