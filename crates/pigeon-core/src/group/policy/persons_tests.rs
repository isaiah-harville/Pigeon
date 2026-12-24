// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeSet;

use prost::Message;

use super::*;
use crate::Error;
use crate::directory::{
    AccountName, DeviceEvidence, DeviceList, GroupList, HeldList, ListedDevice, PersonId,
    PinnedDirectory,
};
use crate::group::{CoordinatorBinding, GroupAction, PolicyEventKind};
use crate::identity::{
    ContactCard, GroupMemberKeys, IdentityError, IdentityPurpose, MemberId, SecureIdentity,
    Signature, SigningKeypair, SigningPublicKey,
};
use crate::wire::proto;

const DIRECTORY: &str = "Example Accounts";
pub(super) const KEY: u8 = 200;
pub(super) const NEXT_KEY: u8 = 201;

struct Device(u8);

impl SecureIdentity for Device {
    fn ensure_public_key(
        &self,
        purpose: IdentityPurpose,
    ) -> Result<SigningPublicKey, IdentityError> {
        Ok(self.key(&purpose).public_key())
    }

    fn sign(&self, purpose: IdentityPurpose, message: &[u8]) -> Result<Signature, IdentityError> {
        Ok(self.key(&purpose).sign(message))
    }
}

impl Device {
    fn key(&self, purpose: &IdentityPurpose) -> SigningKeypair {
        let salt = match purpose {
            IdentityPurpose::Root => 0,
            IdentityPurpose::Mls => 1,
            _ => 2,
        };
        SigningKeypair::from_seed(&std::array::from_fn(
            |at| {
                if at == 0 { self.0 } else { salt }
            },
        ))
    }
}

pub(super) fn root_key(seed: u8) -> SigningKeypair {
    Device(seed).key(&IdentityPurpose::Root)
}

pub(super) fn root(seed: u8) -> SigningPublicKey {
    root_key(seed).public_key()
}

fn id(seed: u8) -> MemberId {
    MemberId::of(&root(seed))
}

pub(super) fn person(name: &str) -> PersonId {
    AccountName::new(DIRECTORY, name).unwrap().person_id()
}

pub(super) fn keys(seeds: &[u8]) -> Vec<GroupMemberKeys> {
    seeds
        .iter()
        .map(|seed| GroupMemberKeys::issue(&Device(*seed), root(1), group_id()).unwrap())
        .collect()
}

fn group_id() -> GroupId {
    GroupId::from_bytes([7; 32])
}

fn pinned(keys: &[u8]) -> PinnedDirectory {
    let key = |seed: &u8| SigningKeypair::from_seed(&[*seed; 32]).public_key();
    PinnedDirectory::new(DIRECTORY, keys.iter().map(key).collect()).unwrap()
}

/// A list `key` signed, held by a host that pinned `pins`. Devices are given
/// as (seed, added version).
pub(super) fn list_from(
    key: u8,
    pins: &[u8],
    name: &str,
    version: u64,
    devices: &[(u8, u64)],
) -> DeviceEvidence {
    let devices = devices
        .iter()
        .map(|(seed, added)| ListedDevice {
            card: ContactCard::new(&root(*seed), "", vec!["wss://relay.example/ws".into()])
                .unwrap(),
            added_version: *added,
        })
        .collect();
    let account = AccountName::new(DIRECTORY, name).unwrap();
    let signed = DeviceList::new(account, version, 1, devices)
        .unwrap()
        .sign(&SigningKeypair::from_seed(&[key; 32]))
        .encode();
    let held: HeldList = pinned(&[key]).verify(&signed).unwrap();
    let signer = GroupList::vouched(&pinned(&[key]), &held).unwrap().signer();
    DeviceEvidence::Listed(GroupList::read(Some(&pinned(pins)), &signed, signer).unwrap())
}

pub(super) fn list(name: &str, version: u64, devices: &[(u8, u64)]) -> DeviceEvidence {
    list_from(KEY, &[KEY], name, version, devices)
}

/// Ada, who made the group on device 1, and Ben, on device 3. Ada also has
/// device 2 and Ben device 4, which have no leaf.
pub(super) fn group() -> PigeonGroupPolicy {
    PigeonGroupPolicy::new(
        group_id(),
        root(1),
        keys(&[1, 3]),
        "Book club",
        "wss://relay.example/ws",
        CoordinatorBinding::new([8; 32], root(99)),
    )
    .unwrap()
    .of_persons(
        DIRECTORY,
        &[
            list("ada", 1, &[(1, 1), (2, 1)]),
            list("ben", 1, &[(3, 1), (4, 1)]),
        ],
    )
    .unwrap()
}

pub(super) fn sync(actor: u8, evidence: DeviceEvidence, added: &[u8]) -> GroupAction {
    GroupAction::SyncDevices {
        actor: root(actor),
        evidence,
        member_keys: keys(added),
    }
}

pub(super) fn after(policy: &PigeonGroupPolicy, action: &GroupAction) -> PigeonGroupPolicy {
    let (next, event) = policy.apply(action).unwrap();
    let evidence = match action {
        GroupAction::SyncDevices { evidence, .. } => vec![evidence.clone()],
        GroupAction::AddPersons { evidence, .. } => evidence.clone(),
        _ => Vec::new(),
    };
    policy.validate_event(&next, &event, &evidence).unwrap();
    assert_eq!(PigeonGroupPolicy::decode(&next.encode()).unwrap(), next);
    next
}

pub(super) fn whole_group() -> PigeonGroupPolicy {
    let both = list("ada", 1, &[(1, 1), (2, 1)]);
    let with_ada = after(&group(), &sync(1, both, &[2]));
    let both = list("ben", 1, &[(3, 1), (4, 1)]);
    after(&with_ada, &sync(1, both, &[4]))
}

pub(super) fn leaves(policy: &PigeonGroupPolicy) -> BTreeSet<MemberId> {
    policy.members().iter().map(MemberId::of).collect()
}

pub(super) fn ids(seeds: &[u8]) -> BTreeSet<MemberId> {
    seeds.iter().map(|seed| id(*seed)).collect()
}

#[test]
fn a_directorys_group_skips_linked_devices_as_older_clients_do() {
    let policy = group();
    let mut encoded = proto::PigeonGroupPolicy::decode(policy.encode().as_slice()).unwrap();
    for person in &mut encoded.persons.as_mut().unwrap().persons {
        person.linked_devices = Some(proto::GroupLinkedDevices::default());
    }
    let read = PigeonGroupPolicy::decode(&encoded.encode_to_vec()).unwrap();
    assert_eq!(read, policy);
}

#[test]
fn a_person_may_lack_a_device_until_an_admin_adds_it() {
    let policy = group();
    let ben = policy.persons().unwrap().get(&person("ben")).unwrap();
    assert!(ben.awaits_device());
    assert_eq!(leaves(&whole_group()), ids(&[1, 2, 3, 4]));
}

#[test]
fn every_device_of_an_admin_is_one_and_acts_for_the_owner() {
    let policy = whole_group();
    assert!(policy.is_admin(root(1)) && policy.is_admin(root(2)));
    assert!(!policy.is_admin(root(3)) && !policy.is_admin(root(4)));
    let renamed = GroupAction::Rename {
        actor: root(2),
        name: "Chess".into(),
    };
    assert_eq!(after(&policy, &renamed).name(), "Chess");
}

#[test]
fn a_role_is_given_to_every_device_of_a_person_also_later_ones() {
    let promote = GroupAction::Promote {
        actor: root(1),
        subject: root(3),
    };
    let policy = after(&group(), &promote);
    let policy = after(&policy, &sync(1, list("ben", 1, &[(3, 1), (4, 1)]), &[4]));
    assert!(policy.is_admin(root(3)) && policy.is_admin(root(4)));
    let demote = GroupAction::Demote {
        actor: root(1),
        subject: root(4),
    };
    let policy = after(&policy, &demote);
    assert!(!policy.is_admin(root(3)) && !policy.is_admin(root(4)));
}

#[test]
fn a_leaf_the_list_does_not_name_is_refused() {
    let outside = sync(1, list("ben", 1, &[(3, 1), (4, 1)]), &[5]);
    assert_eq!(group().apply(&outside), Err(PolicyError::InvalidRoster));
}

#[test]
fn only_an_admin_commits_a_change_of_devices() {
    let own = sync(3, list("ben", 1, &[(3, 1), (4, 1)]), &[4]);
    assert_eq!(group().apply(&own), Err(PolicyError::Unauthorized));
}

#[test]
fn a_device_the_list_drops_leaves_without_waiting_for_a_new_one() {
    let policy = whole_group();
    let replaced = sync(1, list("ben", 2, &[(3, 1), (5, 2)]), &[]);
    let (next, event) = policy.apply(&replaced).unwrap();
    assert_eq!(leaves(&next), ids(&[1, 2, 3]));
    assert_eq!(event.kind, PolicyEventKind::DevicesChanged);
    assert_eq!(event.removed, [root(4)]);
    let ben = next.persons().unwrap().get(&person("ben")).unwrap();
    assert!(ben.awaits_device());
}

#[test]
fn a_person_whose_only_device_was_replaced_stays_in_the_group() {
    let policy = after(&group(), &sync(1, list("ben", 2, &[(5, 2)]), &[]));
    assert_eq!(leaves(&policy), ids(&[1]));
    let policy = after(&policy, &sync(1, list("ben", 2, &[(5, 2)]), &[5]));
    assert_eq!(leaves(&policy), ids(&[1, 5]));
}

#[test]
fn an_older_list_of_the_same_key_changes_nothing() {
    let policy = after(&whole_group(), &sync(1, list("ben", 3, &[(3, 1)]), &[]));
    let back = sync(1, list("ben", 2, &[(3, 1), (4, 1)]), &[4]);
    assert_eq!(policy.apply(&back), Err(PolicyError::StaleDeviceList));
}

#[test]
fn the_same_list_signed_again_by_the_next_key_still_adds_a_device() {
    let devices = [(3, 1), (4, 1)];
    let again = list_from(NEXT_KEY, &[KEY, NEXT_KEY], "ben", 1, &devices);
    let policy = group();
    assert!(policy.persons().unwrap().check_trust(&again).is_ok());
    let next = after(&policy, &sync(1, again, &[4]));
    assert_eq!(leaves(&next), ids(&[1, 3, 4]));

    let back = list_from(KEY, &[KEY, NEXT_KEY], "ben", 1, &devices);
    let refused = next.persons().unwrap().check_trust(&back);
    assert!(matches!(
        refused,
        Err(Error::GroupPolicy(PolicyError::StaleDeviceList))
    ));
}

#[test]
fn a_repeated_list_that_adds_nobody_is_no_change() {
    let repeat = sync(1, list("ben", 1, &[(3, 1), (4, 1)]), &[]);
    assert_eq!(whole_group().apply(&repeat), Err(PolicyError::NoChange));
}

#[test]
fn members_agree_on_a_restarted_list_and_only_trust_depends_on_the_pins() {
    let policy = after(&whole_group(), &sync(1, list("ben", 9, &[(3, 1)]), &[]));
    let restarted = |pins: &[u8]| list_from(NEXT_KEY, pins, "ben", 1, &[(3, 1), (6, 1)]);
    let rotated = restarted(&[KEY, NEXT_KEY]);
    let next = after(&policy, &sync(1, rotated.clone(), &[6]));
    let unpinned = restarted(&[KEY]);
    assert_eq!(after(&policy, &sync(1, unpinned.clone(), &[6])), next);

    let persons = policy.persons().unwrap();
    assert!(persons.check_trust(&rotated).is_ok());
    assert!(persons.check_trust(&unpinned).is_err());
    let old_key_again = list_from(KEY, &[KEY, NEXT_KEY], "ben", 1, &[(3, 1), (4, 1)]);
    let persons = next.persons().unwrap();
    assert!(persons.check_trust(&old_key_again).is_err());
}

#[test]
fn an_older_device_rejects_a_newer_one_which_then_stays_out() {
    let policy = after(
        &whole_group(),
        &sync(1, list("ben", 2, &[(3, 1), (4, 1), (5, 2)]), &[5]),
    );
    let reject = |by, device| GroupAction::RejectDevice {
        actor: root(by),
        committer: root(1),
        device: Box::new(root(device)),
    };
    assert_eq!(policy.apply(&reject(5, 3)), Err(PolicyError::Unauthorized));
    assert_eq!(policy.apply(&reject(1, 5)), Err(PolicyError::Unauthorized));
    let (next, event) = policy.apply(&reject(3, 5)).unwrap();
    policy.validate_event(&next, &event, &[]).unwrap();
    assert_eq!(event.kind, PolicyEventKind::DeviceRejected);
    assert_eq!(leaves(&next), ids(&[1, 2, 3, 4]));
    let again = sync(1, list("ben", 3, &[(3, 1), (4, 1), (5, 2)]), &[5]);
    assert_eq!(next.apply(&again), Err(PolicyError::InvalidRoster));
}

#[test]
fn a_person_leaves_and_is_removed_with_every_device() {
    let leave = GroupAction::Leave {
        actor: root(4),
        committer: root(2),
    };
    let (next, event) = whole_group().apply(&leave).unwrap();
    whole_group().validate_event(&next, &event, &[]).unwrap();
    assert_eq!(leaves(&next), ids(&[1, 2]));

    let remove = GroupAction::Remove {
        actor: root(1),
        subject: root(3),
    };
    assert_eq!(leaves(&after(&whole_group(), &remove)), ids(&[1, 2]));
}

#[test]
fn the_owner_can_neither_leave_nor_be_removed() {
    let policy = after(
        &whole_group(),
        &GroupAction::Promote {
            actor: root(1),
            subject: root(3),
        },
    );
    let leave = GroupAction::Leave {
        actor: root(2),
        committer: root(3),
    };
    let remove = GroupAction::Remove {
        actor: root(3),
        subject: root(2),
    };
    assert_eq!(policy.apply(&leave), Err(PolicyError::Unauthorized));
    assert_eq!(policy.apply(&remove), Err(PolicyError::Unauthorized));
}

#[test]
fn the_owner_stays_the_owner_after_the_founding_device_is_gone() {
    let policy = after(&whole_group(), &sync(2, list("ada", 2, &[(2, 1)]), &[]));
    assert_eq!(policy.founder(), root(1));
    assert_eq!(policy.owner(), root(2));
    assert!(policy.is_owner(root(2)) && !policy.is_owner(root(1)));
    let added = after(
        &policy,
        &sync(2, list("ben", 2, &[(3, 1), (4, 1), (5, 2)]), &[5]),
    );
    assert!(added.members().contains(&root(5)));
}

#[test]
fn someone_with_no_account_is_a_person_of_one_device() {
    let add = GroupAction::AddPersons {
        actor: root(2),
        member_keys: keys(&[6]),
        evidence: Vec::new(),
    };
    let policy = after(&whole_group(), &add);
    assert_eq!(policy.person_of(root(6)), Some(PersonId::Device(id(6))));
}

#[test]
fn a_version_4_change_has_no_place_in_a_group_of_persons() {
    let add = GroupAction::Add {
        actor: root(1),
        member_keys: keys(&[6]),
    };
    assert_eq!(
        whole_group().apply(&add),
        Err(PolicyError::UnexpectedTransition)
    );
}
