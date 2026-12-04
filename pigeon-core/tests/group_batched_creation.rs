//! Creating a group whose Welcomes do not fit one transaction's effect budget.
//!
//! `cargo test --release -p pigeon-core --test group_batched_creation --
//! --ignored --nocapture` builds the 128-member group and prints its cost.

mod common;

use std::collections::VecDeque;

use common::fixtures::register_pairwise_peers;
use common::{
    COORDINATOR, TestClient, TestIdentity, TestStore, coordinator_candidate, outbound,
    receipt_hash, snapshot,
};
use pigeon_core::{ClientCommand, GroupId, MAX_GROUP_MEMBERS, SigningPublicKey, wire_proto};
use prost::Message;

const OWNER: u8 = 1;
const FIRST_INVITEE: u8 = 100;
/// More invitees than one creation transaction can welcome.
const OVER_BUDGET: usize = 30;

type Items = Vec<wire_proto::OutboundItem>;

fn invitee_identity(index: usize) -> SigningPublicKey {
    TestIdentity::new(FIRST_INVITEE + index as u8).root_public()
}

/// An owner, its invitees, and a coordinator, connected the way a host
/// connects them: every owner effect is delivered and then acknowledged.
struct Flock {
    owner: TestClient<TestStore>,
    owner_store: TestStore,
    invitees: Vec<TestClient<TestStore>>,
    queue: VecDeque<Items>,
    sequence: u64,
    receipt_head: [u8; 32],
    commands: usize,
    owner_outbound_bytes: usize,
}

impl Flock {
    /// Sets up `invitees` contacts and sends the owner's CreateGroup.
    fn create(invitees: usize) -> Self {
        let owner_store = TestStore::default();
        let mut owner = TestClient::new(owner_store.clone(), TestIdentity::new(OWNER)).unwrap();
        let invitees = (0..invitees)
            .map(|index| {
                let mut invitee = TestClient::new(
                    TestStore::default(),
                    TestIdentity::new(FIRST_INVITEE + index as u8),
                )
                .unwrap();
                register_pairwise_peers(&mut owner, &mut invitee, &format!("invitee-{index}"));
                invitee
            })
            .collect::<Vec<_>>();
        let created = owner
            .execute(
                ClientCommand::create_group(
                    "create-flock",
                    "Flock",
                    (0..invitees.len()).map(invitee_identity).collect(),
                    "https://relay.example",
                    TestIdentity::new(COORDINATOR).root_public(),
                    false,
                )
                .unwrap(),
            )
            .unwrap();
        Self {
            owner,
            owner_store,
            invitees,
            queue: VecDeque::from([outbound(&created)]),
            sequence: 0,
            receipt_head: [0; 32],
            commands: 0,
            owner_outbound_bytes: 0,
        }
    }

    fn owner_executes(&mut self, label: &str, build: impl FnOnce(String) -> ClientCommand) {
        self.commands += 1;
        let output = self
            .owner
            .execute(build(format!("{label}-{}", self.commands)))
            .unwrap();
        self.queue.push_back(outbound(&output));
    }

    fn deliver(&mut self, items: Items) {
        for item in &items {
            self.owner_outbound_bytes += item.encoded_len();
            if item.kind == wire_proto::OutboundKind::Pairwise as i32 {
                self.deliver_to_invitee(item);
            } else if item.kind == wire_proto::OutboundKind::GroupCoordinator as i32 {
                let candidate = self.sequence(item);
                self.owner_executes("owner-sequenced", |id| {
                    ClientCommand::apply_group_coordinator_candidate(id, candidate).unwrap()
                });
            }
        }
        if !items.is_empty() {
            let ids = items.into_iter().map(|item| item.item_id).collect();
            self.owner_executes("owner-acknowledges", |id| {
                ClientCommand::acknowledge_effects(id, ids, Vec::new()).unwrap()
            });
        }
    }

    fn deliver_to_invitee(&mut self, item: &wire_proto::OutboundItem) {
        let index = (0..self.invitees.len())
            .find(|index| invitee_identity(*index).as_slice() == item.destination)
            .unwrap();
        self.commands += 1;
        let reply = self.invitees[index]
            .execute(
                ClientCommand::apply_pairwise_control(
                    format!("invitee-receives-{}", self.commands),
                    item.payload.clone(),
                )
                .unwrap(),
            )
            .unwrap();
        for answer in outbound(&reply) {
            self.owner_executes("owner-receives", |id| {
                ClientCommand::apply_pairwise_control(id, answer.payload).unwrap()
            });
        }
    }

    fn sequence(&mut self, item: &wire_proto::OutboundItem) -> Vec<u8> {
        let submission =
            wire_proto::GroupCoordinatorSubmission::decode(item.payload.as_slice()).unwrap();
        self.sequence += 1;
        let candidate = coordinator_candidate(
            &submission,
            self.sequence,
            self.receipt_head,
            item.destination.as_slice().try_into().unwrap(),
        );
        self.receipt_head = receipt_hash(&candidate);
        candidate
    }

    fn step(&mut self) -> bool {
        let Some(items) = self.queue.pop_front() else {
            return false;
        };
        self.deliver(items);
        true
    }

    fn deliver_all(&mut self) {
        while self.step() {}
    }

    /// Delivers until the owner's group exists and still has invitees to add.
    fn deliver_until_pending_invitees(&mut self) -> usize {
        loop {
            if let Some(group) = snapshot(&self.owner).groups.first()
                && !group.pending_invitee_identities.is_empty()
            {
                return group.pending_invitee_identities.len();
            }
            assert!(self.step());
        }
    }

    fn owner_group(&self) -> wire_proto::GroupState {
        let mut groups = snapshot(&self.owner).groups;
        assert_eq!(groups.len(), 1);
        groups.remove(0)
    }

    fn group_id(&self) -> GroupId {
        GroupId::from_bytes(self.owner_group().group_id.try_into().unwrap())
    }

    fn has_joined(&self, index: usize) -> bool {
        snapshot(&self.invitees[index]).groups.len() == 1
    }

    fn is_member(&self, index: usize) -> bool {
        self.owner_group()
            .member_identities
            .contains(&invitee_identity(index).to_vec())
    }

    fn assert_everyone_joined(&self) {
        let group = self.owner_group();
        assert_eq!(group.member_identities.len(), self.invitees.len() + 1);
        assert!(group.pending_invitee_identities.is_empty());
        for index in 0..self.invitees.len() {
            assert!(self.is_member(index) && self.has_joined(index), "{index}");
        }
    }
}

#[test]
fn creating_a_group_of_forty_adds_every_invitee_and_delivers_every_welcome() {
    let mut flock = Flock::create(40);

    flock.deliver_all();

    flock.assert_everyone_joined();
}

#[test]
#[ignore = "builds a 128-member group; scripts/check.sh runs it in release"]
fn creating_a_full_group_adds_every_invitee_and_delivers_every_welcome() {
    let started = std::time::Instant::now();
    let mut flock = Flock::create(MAX_GROUP_MEMBERS - 1);
    let contacts_and_command = started.elapsed();
    let first_batch = MAX_GROUP_MEMBERS - 1 - flock.deliver_until_pending_invitees();

    flock.deliver_all();

    flock.assert_everyone_joined();
    println!(
        "128-member creation: first batch {first_batch} invitees; contacts and CreateGroup \
         {contacts_and_command:?}; total {:?}; {} owner outbound bytes; {} coordinator commits",
        started.elapsed(),
        flock.owner_outbound_bytes,
        flock.sequence
    );
}

#[test]
fn small_groups_add_every_invitee_in_the_creation_commit() {
    let mut flock = Flock::create(3);

    flock.deliver_all();

    flock.assert_everyone_joined();
    assert_eq!(flock.sequence, 1);
}

#[test]
fn a_relaunched_creator_resumes_adding_invitees_without_repeating_any() {
    let mut flock = Flock::create(OVER_BUDGET);
    let pending = flock.deliver_until_pending_invitees();

    flock.owner = TestClient::new(flock.owner_store.clone(), TestIdentity::new(OWNER)).unwrap();
    flock.queue = VecDeque::from([snapshot(&flock.owner).pending_outbound]);
    flock.deliver_all();

    flock.assert_everyone_joined();
    assert_eq!(flock.sequence as usize, 1 + pending);
}

#[test]
fn removing_a_pending_invitee_stops_its_addition() {
    let mut flock = Flock::create(OVER_BUDGET);
    flock.deliver_until_pending_invitees();
    let removed = OVER_BUDGET - 1;
    let group_id = flock.group_id();

    flock.owner_executes("owner-removes-pending", |id| {
        ClientCommand::remove_group_member(id, group_id, invitee_identity(removed)).unwrap()
    });
    flock.deliver_all();

    let group = flock.owner_group();
    assert_eq!(group.member_identities.len(), OVER_BUDGET);
    assert!(group.pending_invitee_identities.is_empty());
    assert!(!flock.is_member(removed) && !flock.has_joined(removed));
    assert!((0..removed).all(|index| flock.is_member(index) && flock.has_joined(index)));
}

#[test]
fn dissolving_the_group_stops_adding_pending_invitees() {
    let mut flock = Flock::create(OVER_BUDGET);
    let pending = flock.deliver_until_pending_invitees();
    let group_id = flock.group_id();

    flock.owner_executes("owner-dissolves", |id| dissolve(id, group_id));
    flock.deliver_all();

    let group = flock.owner_group();
    assert!(group.dissolved);
    assert!(group.pending_invitee_identities.is_empty());
    assert_eq!(group.member_identities.len(), OVER_BUDGET + 1 - pending);
    assert!((OVER_BUDGET - pending..OVER_BUDGET).all(|index| !flock.has_joined(index)));
}

fn dissolve(command_id: String, group_id: GroupId) -> ClientCommand {
    let rename = ClientCommand::rename_group(command_id, group_id, "unused").unwrap();
    let mut command = wire_proto::ClientCommand::decode(rename.encode().as_slice()).unwrap();
    let Some(wire_proto::client_command::Body::ChangeGroupPolicy(change)) = &mut command.body
    else {
        panic!("expected a policy change");
    };
    change.kind = wire_proto::GroupPolicyChangeKind::Dissolved as i32;
    change.string_value.clear();
    ClientCommand::decode(&command.encode_to_vec()).unwrap()
}
