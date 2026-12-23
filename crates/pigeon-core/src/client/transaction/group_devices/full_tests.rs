// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A group with no leaf left. Built from its policy alone, because filling one
//! takes 127 clients.

use sha2::{Digest, Sha256};

use super::*;
use crate::client::event::{GroupInviteEnvelopeOutcome, GroupMessageOutcome};
use crate::client::{ClientCommand, ClientOutput};
use crate::directory::{AccountName, DeviceList, ListedDevice, PinnedDirectory};
use crate::group::{CoordinatorBinding, CoordinatorChain, GroupId, GroupRelayRegistration};
use crate::identity::{ContactCard, GroupMemberKeys, IdentityError, Signature, SigningKeypair};
use crate::storage::MemoryStateStore;

const DIRECTORY: &str = "Example Accounts";
const RELAY: &str = "wss://relay.example/ws";
const PHONE: u8 = 1;
const TABLET: u8 = 200;

struct Device(u8);

impl Device {
    fn key(&self, purpose: &IdentityPurpose) -> SigningKeypair {
        let salt = u8::from(*purpose != IdentityPurpose::Root);
        let mut seed = [salt; 32];
        seed[0] = self.0;
        SigningKeypair::from_seed(&seed)
    }
}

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

fn root(seed: u8) -> SigningPublicKey {
    Device(seed).key(&IdentityPurpose::Root).public_key()
}

/// The user's phone, in a group with 126 others. Their tablet is on the list
/// and not in the group.
fn full_group() -> (
    PigeonClient<MemoryStateStore, Device>,
    proto::ClientCheckpoint,
    PigeonGroupPolicy,
) {
    let key = SigningKeypair::from_seed(&[9; 32]);
    let directory = PinnedDirectory::new(DIRECTORY, vec![key.public_key()]).unwrap();
    let devices = [PHONE, TABLET].map(|seed| ListedDevice {
        card: ContactCard::new(&root(seed), "", vec![RELAY.into()]).unwrap(),
        added_version: 1,
    });
    let account = AccountName::new(DIRECTORY, "ada").unwrap();
    let signed = DeviceList::new(account, 1, 1, devices.to_vec())
        .unwrap()
        .sign(&key)
        .encode();
    let list = GroupList::vouched(&directory, &directory.verify(&signed).unwrap()).unwrap();

    let mut client = PigeonClient::new(MemoryStateStore::default(), Device(PHONE)).unwrap();
    client.pin_directory(directory);
    for command in [
        ClientCommand::set_own_account("own", "ada"),
        ClientCommand::apply_device_list("list", signed, None, 1),
    ] {
        client.execute(command.unwrap()).unwrap();
    }

    let group_id = GroupId::from_bytes([7; 32]);
    let keys = (PHONE..=127)
        .map(|seed| GroupMemberKeys::issue(&Device(seed), root(PHONE), group_id).unwrap())
        .collect();
    let policy = PigeonGroupPolicy::new(
        group_id,
        root(PHONE),
        keys,
        "Everyone",
        RELAY,
        CoordinatorBinding::new([8; 32], root(201)),
    )
    .unwrap()
    .of_persons(DIRECTORY, &[list])
    .unwrap();
    let mut state = client.state.clone();
    state.groups.push(proto::StoredGroup {
        group_id: group_id.as_bytes().to_vec(),
        policy: policy.encode(),
        coordinator_chain: CoordinatorChain::new([8; 32], root(201)).encode(),
        ..Default::default()
    });
    (client, state, policy)
}

#[test]
fn a_full_group_says_once_that_a_device_has_no_room() {
    let (client, mut state, policy) = full_group();
    assert_eq!(policy.members().len(), policy.max_leaves());
    let person = policy.person_of(root(PHONE)).unwrap();
    let mut sync = |now_ms| {
        let sync = proto::SyncGroupDevices {
            group_id: policy.group_id().as_bytes().to_vec(),
            person_id: person.to_bytes(),
            now_ms,
            ..Default::default()
        };
        let mut output = ClientOutput {
            checkpoint_generation: 0,
            events: Vec::new(),
            outbound: Vec::new(),
            group_message_outcome: GroupMessageOutcome::Unspecified,
            invite_envelope_outcome: GroupInviteEnvelopeOutcome::Unspecified,
            is_held: false,
        };
        client
            .stage_sync_group_devices("sync", &sync, &mut state, &mut output)
            .unwrap();
        output
    };
    let told = sync(1);
    assert!(told.outbound.is_empty());
    let [event] = told.events.as_slice() else {
        panic!("one event, not {}", told.events.len());
    };
    let Some(proto::app_event::Body::GroupDeviceNotAdded(event)) = &event.inner.body else {
        panic!("{event:?}");
    };
    assert_eq!(event.member_id, MemberId::of(&root(TABLET)).as_bytes());
    assert_eq!(event.person_id, person.to_bytes());

    assert!(sync(1 << 40).events.is_empty());
}

#[test]
fn a_full_group_fits_the_relay_with_a_controller_that_is_nobodys_key() {
    let (_, _, policy) = full_group();
    let registration = GroupRelayRegistration::create(&Device(PHONE), &policy, 1).unwrap();
    let controller = registration.permanent_controller_public_key();
    assert_eq!(registration.capabilities().len(), 128);
    assert!(!policy.members().contains(&controller));
    let is_a_members = policy
        .members()
        .iter()
        .any(|member| policy.member_capability_key(*member) == Some(controller));
    assert!(!is_a_members);
    // MGF1-SHA-256 over the domain and coordination id, worked out apart from
    // this code.
    let hash = Sha256::digest(controller.as_slice());
    let expected = "42ea7e72825ae25cf9c2e8f0418effe0b5c65ac99456dba9d6d5bef035e5dd6c";
    assert_eq!(format!("{hash:x}"), expected);
}
