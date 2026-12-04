//! An owner, its invitees, and a coordinator, driven the way a host drives
//! them, for group creation tests.

use std::collections::{HashMap, VecDeque};

use pigeon_core::{ClientCommand, GroupId, MAX_PENDING_EFFECT_BYTES, SigningPublicKey, wire_proto};
use prost::Message;

use super::fixtures::register_pairwise_peers;
use super::{
    COORDINATOR, TestClient, TestIdentity, TestStore, coordinator_candidate, created_group_id,
    event, outbound, receipt_hash, snapshot,
};

pub const OWNER: u8 = 1;
pub const FIRST_INVITEE: u8 = 100;
/// More invitees than one creation transaction can welcome behind a
/// backlog: see `Flock::create_with_backlog`.
pub const OVER_BUDGET: usize = 30;
/// The pending effect bytes a backlog leaves free: room for a batch of
/// about ten invitees into a group of thirty.
const BACKLOG_HEADROOM: usize = 600_000;
const BACKLOG_MESSAGE_BYTES: usize = 60_000;

type Items = Vec<wire_proto::OutboundItem>;

pub fn invitee_identity(index: usize) -> SigningPublicKey {
    TestIdentity::new(FIRST_INVITEE + index as u8).root_public()
}

/// An owner, its invitees, and a coordinator, connected the way a host
/// connects them: every owner effect is delivered and then acknowledged.
pub struct Flock {
    pub owner: TestClient<TestStore>,
    pub owner_store: TestStore,
    pub invitees: Vec<TestClient<TestStore>>,
    pub queue: VecDeque<Items>,
    pub sequence: u64,
    pub receipt_head: [u8; 32],
    pub commands: usize,
    pub owner_outbound_bytes: usize,
    pub largest_owner_effect: usize,
    /// Welcomes each invitee has joined from.
    pub joins: Vec<usize>,
    pub not_added: Vec<wire_proto::GroupInviteeNotAdded>,
    /// The group relay's Welcome drops, by locator.
    pub drops: HashMap<Vec<u8>, Vec<u8>>,
    pub deposits: usize,
    /// Every coordinator candidate, in sequence order.
    pub candidates: Vec<Vec<u8>>,
    /// The largest item the owner sent into a 1:1 chat.
    pub largest_pairwise_item: usize,
}

impl Flock {
    /// Sets up `invitees` contacts and sends the owner's CreateGroup.
    pub fn create(invitee_count: usize) -> Self {
        Self::create_after(invitee_count, |_| {})
    }

    /// Like `create`, but the owner first queues group messages the host has
    /// not sent, leaving `BACKLOG_HEADROOM` of the pending effect budget, so
    /// creation and each later batch add only a few invitees. Relaunching
    /// sends the backlog and frees the budget.
    pub fn create_with_backlog(invitee_count: usize) -> Self {
        Self::create_after(invitee_count, |owner| {
            let created = owner
                .execute(
                    ClientCommand::create_group(
                        "create-backlog",
                        "Backlog",
                        Vec::new(),
                        "https://relay.example",
                        TestIdentity::new(COORDINATOR).root_public(),
                        false,
                    )
                    .unwrap(),
                )
                .unwrap();
            let group_id = created_group_id(&created);
            let mut index = 0;
            while pending_effect_bytes(owner) + BACKLOG_HEADROOM < MAX_PENDING_EFFECT_BYTES {
                index += 1;
                owner
                    .execute(
                        ClientCommand::send_group_text(
                            format!("backlog-{index}"),
                            group_id,
                            vec![b'x'; BACKLOG_MESSAGE_BYTES],
                            "",
                        )
                        .unwrap(),
                    )
                    .unwrap();
            }
        })
    }

    fn create_after(
        invitee_count: usize,
        prepare: impl FnOnce(&mut TestClient<TestStore>),
    ) -> Self {
        let owner_store = TestStore::default();
        let mut owner = TestClient::new(owner_store.clone(), TestIdentity::new(OWNER)).unwrap();
        let invitees = (0..invitee_count)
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
        prepare(&mut owner);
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
            largest_owner_effect: 0,
            joins: vec![0; invitee_count],
            not_added: Vec::new(),
            drops: HashMap::new(),
            deposits: 0,
            candidates: Vec::new(),
            largest_pairwise_item: 0,
        }
    }

    pub fn owner_executes(&mut self, label: &str, build: impl FnOnce(String) -> ClientCommand) {
        self.commands += 1;
        let output = self
            .owner
            .execute(build(format!("{label}-{}", self.commands)))
            .unwrap();
        for index in 0..output.events.len() {
            if let Some(wire_proto::app_event::Body::GroupInviteeNotAdded(event)) =
                event(&output, index).body
            {
                self.not_added.push(event);
            }
        }
        self.queue.push_back(outbound(&output));
    }

    pub fn deliver(&mut self, items: Items) {
        for item in &items {
            self.owner_outbound_bytes += item.encoded_len();
            self.largest_owner_effect = self.largest_owner_effect.max(item.encoded_len());
            if item.kind == wire_proto::OutboundKind::Pairwise as i32 {
                self.largest_pairwise_item = self.largest_pairwise_item.max(item.encoded_len());
                self.deliver_to_invitee(item);
            } else if item.kind == wire_proto::OutboundKind::GroupWelcomeDrop as i32 {
                let drop = wire_proto::GroupWelcomeDrop::decode(item.payload.as_slice()).unwrap();
                self.deposits += 1;
                self.drops.insert(drop.locator, drop.welcome);
            } else if item.kind == wire_proto::OutboundKind::GroupCoordinator as i32 {
                let candidate = self.sequence(item);
                self.owner_executes("owner-sequenced", |id| {
                    ClientCommand::apply_group_coordinator_candidate(id, candidate).unwrap()
                });
            }
        }
        if !items.is_empty() {
            let ids = items.into_iter().map(|item| item.item_id).collect();
            let events = snapshot(&self.owner)
                .pending_events
                .into_iter()
                .map(|event| event.event_id)
                .collect();
            self.owner_executes("owner-acknowledges", |id| {
                ClientCommand::acknowledge_effects(id, ids, events).unwrap()
            });
        }
    }

    fn deliver_to_invitee(&mut self, item: &wire_proto::OutboundItem) {
        let index = (0..self.invitees.len())
            .find(|index| {
                pigeon_core::mailbox_address(&invitee_identity(*index)).as_slice()
                    == item.destination
            })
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
        self.handle_invitee_output(index, reply);
    }

    fn handle_invitee_output(&mut self, index: usize, reply: pigeon_core::ClientOutput) {
        if !reply.events.is_empty()
            && matches!(
                event(&reply, 0).body,
                Some(wire_proto::app_event::Body::GroupCreated(_))
            )
        {
            self.joins[index] += 1;
        }
        for answer in outbound(&reply) {
            if answer.kind == wire_proto::OutboundKind::GroupWelcomeFetch as i32 {
                self.fetch_welcome(index, answer);
                continue;
            }
            self.owner_executes("owner-receives", |id| {
                ClientCommand::apply_pairwise_control(id, answer.payload).unwrap()
            });
        }
    }

    /// Fetches a Welcome drop for an invitee, as its host does. When the relay
    /// no longer has it, the host acknowledges the fetch instead.
    fn fetch_welcome(&mut self, index: usize, fetch: wire_proto::OutboundItem) {
        self.commands += 1;
        let command = match self.drops.get(&fetch.destination) {
            Some(welcome) => ClientCommand::apply_group_welcome_drop(
                format!("invitee-fetches-{}", self.commands),
                welcome.clone(),
            ),
            None => ClientCommand::acknowledge_effects(
                format!("invitee-fetch-missing-{}", self.commands),
                vec![fetch.item_id],
                Vec::new(),
            ),
        };
        let reply = self.invitees[index].execute(command.unwrap()).unwrap();
        self.handle_invitee_output(index, reply);
    }

    pub fn sequence(&mut self, item: &wire_proto::OutboundItem) -> Vec<u8> {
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
        self.candidates.push(candidate.clone());
        candidate
    }

    /// Delivers the next host step. With nothing queued, the host sends
    /// whatever the owner still holds unsent, such as a backlog.
    pub fn step(&mut self) -> bool {
        let items = match self.queue.pop_front() {
            Some(items) => items,
            None => snapshot(&self.owner).pending_outbound,
        };
        let sent = !self.queue.is_empty() || !items.is_empty();
        self.deliver(items);
        sent
    }

    pub fn deliver_all(&mut self) {
        while self.step() {}
    }

    /// Delivers whole host steps until `reached` holds for the owner.
    pub fn deliver_until(&mut self, reached: impl Fn(&Self) -> bool) {
        while !reached(self) {
            assert!(self.step());
        }
    }

    /// Restarts the owner from its durable checkpoint, as a host does after a
    /// crash: undelivered work is whatever the checkpoint still holds.
    pub fn relaunch(&mut self) {
        self.owner = TestClient::new(self.owner_store.clone(), TestIdentity::new(OWNER)).unwrap();
        self.queue = VecDeque::from([snapshot(&self.owner).pending_outbound]);
    }

    /// Delivers until the owner's group exists and still has invitees to add.
    pub fn deliver_until_pending_invitees(&mut self) -> usize {
        loop {
            if let Some(group) = snapshot(&self.owner)
                .groups
                .iter()
                .find(|group| group.name == "Flock")
                && !group.pending_invitee_identities.is_empty()
            {
                return group.pending_invitee_identities.len();
            }
            assert!(self.step());
        }
    }

    pub fn owner_group(&self) -> wire_proto::GroupState {
        snapshot(&self.owner)
            .groups
            .into_iter()
            .find(|group| group.name == "Flock")
            .unwrap()
    }

    pub fn group_id(&self) -> GroupId {
        GroupId::from_bytes(self.owner_group().group_id.try_into().unwrap())
    }

    pub fn has_joined(&self, index: usize) -> bool {
        snapshot(&self.invitees[index]).groups.len() == 1
    }

    pub fn is_member(&self, index: usize) -> bool {
        self.owner_group()
            .member_identities
            .contains(&invitee_identity(index).to_vec())
    }

    pub fn assert_everyone_joined(&self) {
        let group = self.owner_group();
        assert_eq!(group.member_identities.len(), self.invitees.len() + 1);
        assert!(group.pending_invitee_identities.is_empty());
        for index in 0..self.invitees.len() {
            assert!(self.is_member(index) && self.has_joined(index), "{index}");
            assert_eq!(self.joins[index], 1, "{index}");
        }
    }
}

fn pending_effect_bytes(owner: &TestClient<TestStore>) -> usize {
    let snapshot = snapshot(owner);
    snapshot
        .pending_outbound
        .iter()
        .map(Message::encoded_len)
        .chain(snapshot.pending_events.iter().map(Message::encoded_len))
        .sum()
}
