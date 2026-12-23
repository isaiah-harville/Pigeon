//! A group's changes in the coordinator's order: what the owner makes, and how
//! a member reads it.

use pigeon_core::{ClientCommand, ClientOutput, Error, GroupId, StateStore, wire_proto};
use prost::Message;

use super::fixtures::*;
use super::welcome::deposit_welcome;
use super::*;

/// Where the coordinator's order stands.
pub struct Ordered {
    pub sequence: u64,
    pub head: [u8; 32],
    pub coordination_id: [u8; 32],
}

impl Ordered {
    pub fn after(group: &GroupWithDave) -> Self {
        Self {
            sequence: 2,
            head: group.receipt_head,
            coordination_id: group.coordination_id,
        }
    }

    pub fn next(&mut self, output: &ClientOutput) -> Vec<u8> {
        self.sequence += 1;
        let candidate = sequence_submission(output, self.sequence, self.head, self.coordination_id);
        self.head = receipt_hash(&candidate);
        candidate
    }
}

pub fn acknowledge_relay_controls<S: StateStore>(client: &mut TestClient<S>, id: &str) {
    let controls = snapshot(client)
        .pending_outbound
        .into_iter()
        .filter(|item| item.kind == wire_proto::OutboundKind::GroupRelayControl as i32)
        .map(|item| item.item_id)
        .collect();
    client
        .execute(ClientCommand::acknowledge_effects(id, controls, Vec::new()).unwrap())
        .unwrap();
}

/// Whether the admin's client tells a new member where to start reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admin {
    NamesThePlace,
    Older,
}

/// Leaves the member who joined as `seed` where a Welcome that names no place
/// leaves them.
pub fn joined_from(by: Admin, client: &mut TestClient, seed: u8) {
    if by == Admin::NamesThePlace {
        return;
    }
    let mut state = checkpoint(client);
    let group = &mut state.groups[0];
    let mut chain =
        wire_proto::CoordinatorChainState::decode(group.coordinator_chain.as_slice()).unwrap();
    chain.last_sequence = 0;
    chain.receipt_head = vec![0; 32];
    group.coordinator_chain = chain.encode_to_vec();
    *client = super::chat::launched(state, seed);
}

/// The group's owner adds `seed`, and returns the Welcome with the notice that
/// names it.
pub fn add(
    admin: &mut TestClient,
    invitee: &mut TestClient,
    seed: u8,
    group_id: GroupId,
    ordered: &mut Ordered,
    label: &str,
) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let member = TestIdentity::new(seed).root_public();
    let invited = admin
        .execute(
            ClientCommand::add_group_member(format!("{label}-invite"), group_id, member).unwrap(),
        )
        .unwrap();
    let material = receive_pairwise_control(invitee, &format!("{label}-ask"), &invited.outbound[0]);
    let staged =
        receive_pairwise_control(admin, &format!("{label}-material"), &material.outbound[0]);
    let candidate = ordered.next(&staged);
    apply_candidate(admin, &format!("{label}-merge"), candidate.clone());
    let (welcome, notice) = send_welcome(admin, label);
    (welcome, notice, candidate)
}

/// Deposits the Welcome `admin` keeps, and returns it with its notice.
pub fn send_welcome(admin: &mut TestClient, label: &str) -> (Vec<u8>, Vec<u8>) {
    acknowledge_relay_controls(admin, &format!("{label}-control"));
    let (welcome, released) = deposit_welcome(admin, &format!("{label}-deposit"));
    let notice = released
        .iter()
        .find(|item| item.kind == wire_proto::OutboundKind::Pairwise as i32)
        .unwrap()
        .payload
        .clone();
    (welcome, notice)
}

pub fn join(
    client: &mut TestClient,
    label: &str,
    notice: Vec<u8>,
    welcome: Vec<u8>,
) -> Result<ClientOutput, Error> {
    client
        .execute(ClientCommand::apply_pairwise_control(format!("{label}-notice"), notice).unwrap())
        .unwrap();
    client
        .execute(ClientCommand::apply_group_welcome_drop(format!("{label}-join"), welcome).unwrap())
}

pub fn assert_group_works(
    from: &mut TestClient,
    to: &mut TestClient,
    group_id: GroupId,
    label: &str,
) {
    let sent = group_text(from, label, group_id);
    let received = to
        .execute(ClientCommand::apply_group_message(format!("{label}-in"), sent).unwrap())
        .unwrap();
    assert_eq!(received.events.len(), 1, "{label}");
}

pub fn remove_dave(group: &mut GroupWithDave, ordered: &mut Ordered) -> Vec<u8> {
    let dave = TestIdentity::new(4).root_public();
    let removed = group
        .owner
        .execute(ClientCommand::remove_group_member("remove", group.group_id, dave).unwrap())
        .unwrap();
    let candidate = ordered.next(&removed);
    apply_candidate(&mut group.owner, "owner-remove", candidate.clone());
    acknowledge_all(&mut group.owner, "owner-removed");
    candidate
}

pub fn promote_dave(group: &mut GroupWithDave, ordered: &mut Ordered) {
    let dave = TestIdentity::new(4).root_public();
    let promoted = group
        .owner
        .execute(ClientCommand::promote_group_admin("promote", group.group_id, dave).unwrap())
        .unwrap();
    let candidate = ordered.next(&promoted);
    apply_candidate(&mut group.owner, "owner-promote", candidate.clone());
    apply_candidate(&mut group.dave, "dave-promote", candidate);
    acknowledge_all(&mut group.owner, "owner-promoted");
}

/// Reads the order from its start, naming each entry by its place, as hosts do.
pub fn read_order(client: &mut TestClient, order: &[Vec<u8>]) -> Result<(), Error> {
    read_order_from(client, 1, order)
}

/// Reads what a relay has left: `entries`, of which the first is at `place`.
pub fn read_order_from(
    client: &mut TestClient,
    place: usize,
    entries: &[Vec<u8>],
) -> Result<(), Error> {
    for (place, entry) in (place..).zip(entries) {
        client.execute(
            ClientCommand::apply_group_coordinator_candidate(
                format!("order-{place}"),
                entry.clone(),
            )
            .unwrap(),
        )?;
    }
    Ok(())
}

/// Dave reads on to his removal, and is added again. Returns the
/// order, which ends at the second addition.
pub fn dave_is_added_again(
    by: Admin,
    group: &mut GroupWithDave,
    ordered: &mut Ordered,
) -> Vec<Vec<u8>> {
    let mut order = group.order.clone();
    order.push(remove_dave(group, ordered));
    read_order_from(&mut group.dave, 3, &order[2..]).unwrap();
    let (welcome, notice, again) = add(
        &mut group.owner,
        &mut group.dave,
        4,
        group.group_id,
        ordered,
        "again",
    );
    join(&mut group.dave, "again", notice, welcome).unwrap();
    joined_from(by, &mut group.dave, 4);
    order.push(again);
    order
}

pub fn rename(group: &mut GroupWithDave, ordered: &mut Ordered, name: &str) -> Vec<u8> {
    let renamed = group
        .owner
        .execute(ClientCommand::rename_group(name, group.group_id, name).unwrap())
        .unwrap();
    let entry = ordered.next(&renamed);
    apply_candidate(&mut group.owner, &format!("owner-{name}"), entry.clone());
    acknowledge_all(&mut group.owner, &format!("ack-{name}"));
    entry
}
