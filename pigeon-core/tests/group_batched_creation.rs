//! Creating a group larger than one transaction's effect budget.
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
use pigeon_core::{ClientCommand, ClientOutput, MAX_GROUP_MEMBERS, SigningPublicKey, wire_proto};
use prost::Message;

const OWNER: u8 = 1;
const FIRST_INVITEE: u8 = 100;

fn invitee_identity(index: usize) -> SigningPublicKey {
    TestIdentity::new(FIRST_INVITEE + index as u8).root_public()
}

struct Flock {
    owner: TestClient<TestStore>,
    invitees: Vec<TestClient<TestStore>>,
    coordination_id: [u8; 32],
    sequence: u64,
    receipt_head: [u8; 32],
    commands: usize,
    owner_outbound_bytes: usize,
}

impl Flock {
    fn new(invitees: usize) -> Self {
        let owner_store = TestStore::default();
        let mut owner = TestClient::new(owner_store, TestIdentity::new(OWNER)).unwrap();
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
            .collect();
        Self {
            owner,
            invitees,
            coordination_id: [0; 32],
            sequence: 0,
            receipt_head: [0; 32],
            commands: 0,
            owner_outbound_bytes: 0,
        }
    }

    fn command_id(&mut self, label: &str) -> String {
        self.commands += 1;
        format!("{label}-{}", self.commands)
    }

    fn create(&mut self) -> ClientOutput {
        let members = (0..self.invitees.len()).map(invitee_identity).collect();
        self.owner
            .execute(
                ClientCommand::create_group(
                    "create-flock",
                    "Flock",
                    members,
                    "https://relay.example",
                    TestIdentity::new(COORDINATOR).root_public(),
                    false,
                )
                .unwrap(),
            )
            .unwrap()
    }

    fn invitee_index(&self, destination: &[u8]) -> usize {
        (0..self.invitees.len())
            .find(|index| invitee_identity(*index).as_slice() == destination)
            .unwrap()
    }

    /// Delivers one owner output: every item is sent, then acknowledged, the
    /// way a host drains the core. Returns the owner outputs that delivery
    /// produced.
    fn deliver(&mut self, output: &ClientOutput) -> Vec<ClientOutput> {
        let mut produced = Vec::new();
        let items = outbound(output);
        for item in &items {
            self.owner_outbound_bytes += item.encoded_len();
            if item.kind == wire_proto::OutboundKind::Pairwise as i32 {
                let index = self.invitee_index(&item.destination);
                let command_id = self.command_id("invitee-receives");
                let reply = self.invitees[index]
                    .execute(
                        ClientCommand::apply_pairwise_control(command_id, item.payload.clone())
                            .unwrap(),
                    )
                    .unwrap();
                for answer in outbound(&reply) {
                    let command_id = self.command_id("owner-receives");
                    produced.push(
                        self.owner
                            .execute(
                                ClientCommand::apply_pairwise_control(command_id, answer.payload)
                                    .unwrap(),
                            )
                            .unwrap(),
                    );
                }
            } else if item.kind == wire_proto::OutboundKind::GroupCoordinator as i32 {
                self.coordination_id = item.destination.as_slice().try_into().unwrap();
                let submission =
                    wire_proto::GroupCoordinatorSubmission::decode(item.payload.as_slice())
                        .unwrap();
                self.sequence += 1;
                let candidate = coordinator_candidate(
                    &submission,
                    self.sequence,
                    self.receipt_head,
                    self.coordination_id,
                );
                self.receipt_head = receipt_hash(&candidate);
                let command_id = self.command_id("owner-sequenced");
                produced.push(
                    self.owner
                        .execute(
                            ClientCommand::apply_group_coordinator_candidate(command_id, candidate)
                                .unwrap(),
                        )
                        .unwrap(),
                );
            }
        }
        if !items.is_empty() {
            let command_id = self.command_id("owner-acknowledges");
            produced.push(
                self.owner
                    .execute(
                        ClientCommand::acknowledge_effects(
                            command_id,
                            items.into_iter().map(|item| item.item_id).collect(),
                            Vec::new(),
                        )
                        .unwrap(),
                    )
                    .unwrap(),
            );
        }
        produced
    }

    fn deliver_all(&mut self, first: ClientOutput) {
        let mut queue = VecDeque::from([first]);
        while let Some(output) = queue.pop_front() {
            queue.extend(self.deliver(&output));
        }
    }

    fn owner_group(&self) -> wire_proto::GroupState {
        let mut groups = snapshot(&self.owner).groups;
        assert_eq!(groups.len(), 1);
        groups.remove(0)
    }

    fn joined_invitees(&self) -> usize {
        self.invitees
            .iter()
            .filter(|invitee| snapshot(invitee).groups.len() == 1)
            .count()
    }

    fn assert_everyone_joined(&self) {
        let group = self.owner_group();
        assert_eq!(group.member_identities.len(), self.invitees.len() + 1);
        for index in 0..self.invitees.len() {
            assert!(
                group
                    .member_identities
                    .contains(&invitee_identity(index).to_vec())
            );
        }
        assert_eq!(self.joined_invitees(), self.invitees.len());
    }
}

#[test]
fn creating_a_group_of_forty_adds_every_invitee_and_delivers_every_welcome() {
    let mut flock = Flock::new(40);
    let created = flock.create();

    flock.deliver_all(created);

    flock.assert_everyone_joined();
}

#[test]
#[ignore = "builds a 128-member group; scripts/check.sh runs it in release"]
fn creating_a_full_group_adds_every_invitee_and_delivers_every_welcome() {
    let started = std::time::Instant::now();
    let mut flock = Flock::new(MAX_GROUP_MEMBERS - 1);
    let created = flock.create();

    flock.deliver_all(created);

    flock.assert_everyone_joined();
    println!(
        "128-member creation: {:?}, {} owner outbound bytes, {} coordinator commits",
        started.elapsed(),
        flock.owner_outbound_bytes,
        flock.sequence
    );
}
