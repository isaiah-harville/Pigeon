//! Join requests, join material, Welcome notices, and leave proposals are
//! addressed to a member's root key and travel only inside a 1:1 chat. A
//! control for someone with no chat could never be delivered, so the core
//! must not keep one in the checkpoint, where it would count against the
//! pending effect budget for good.

mod common;

use common::fixtures::register_pairwise_peers;
use common::fixtures::{create_group_with_dave, group_clients};
use common::{
    COORDINATOR, TestClient, TestIdentity, TestStore, apply_candidate, checkpoint, outbound,
    sequence_submission, snapshot,
};
use pigeon_core::{
    ClientCommand, Error, GroupId, GroupJoinRequest, MemberId, MemoryStateStore, SealedCheckpoint,
    wire_proto,
};
use prost::Message;
use sha2::{Digest, Sha256};

const STRANGER: u8 = 9;

fn held_controls<S: pigeon_core::StateStore>(
    client: &TestClient<S>,
) -> Vec<wire_proto::OutboundItem> {
    checkpoint(client)
        .pending_outbound
        .into_iter()
        .filter(|item| {
            matches!(
                wire_proto::OutboundKind::try_from(item.kind),
                Ok(wire_proto::OutboundKind::GroupJoinRequest
                    | wire_proto::OutboundKind::GroupJoinMaterial
                    | wire_proto::OutboundKind::GroupWelcome
                    | wire_proto::OutboundKind::GroupLeaveProposal)
            )
        })
        .collect()
}

fn held_bytes<S: pigeon_core::StateStore>(client: &TestClient<S>) -> usize {
    held_controls(client).iter().map(Message::encoded_len).sum()
}

#[test]
fn creating_a_group_with_someone_who_is_not_a_contact_is_refused() {
    let [mut owner, ..] = group_clients(MemoryStateStore::default(), [1, 2, 3]);

    let result = owner.execute(
        ClientCommand::create_group(
            "create-with-stranger",
            "Friends",
            vec![
                TestIdentity::new(2).root_public(),
                TestIdentity::new(STRANGER).root_public(),
            ],
            "https://relay.example",
            TestIdentity::new(COORDINATOR).root_public(),
            false,
        )
        .unwrap(),
    );

    assert!(matches!(result, Err(Error::InvalidKey)), "{result:?}");
    assert_eq!(held_bytes(&owner), 0);
    assert!(checkpoint(&owner).pending_group_creations.is_empty());
}

#[test]
fn adding_someone_who_is_not_a_contact_is_refused_and_later_adds_still_work() {
    let group = create_group_with_dave();
    let mut owner = group.owner;

    let result = owner.execute(
        ClientCommand::add_group_member(
            "add-stranger",
            group.group_id,
            TestIdentity::new(STRANGER).root_public(),
        )
        .unwrap(),
    );

    assert!(matches!(result, Err(Error::InvalidKey)), "{result:?}");
    assert_eq!(held_bytes(&owner), 0);
    let mut erin = TestClient::new(MemoryStateStore::default(), TestIdentity::new(5)).unwrap();
    register_pairwise_peers(&mut owner, &mut erin, "owner-erin");
    owner
        .execute(
            ClientCommand::add_group_member(
                "add-erin",
                group.group_id,
                TestIdentity::new(5).root_public(),
            )
            .unwrap(),
        )
        .unwrap();
}

#[test]
fn a_leave_reaches_only_the_admins_the_leaver_has_a_chat_with() {
    let group = create_group_with_dave();
    let mut owner = group.owner;
    let mut dave = group.dave;
    let promoted = owner
        .execute(
            ClientCommand::promote_group_admin(
                "promote-bob",
                group.group_id,
                TestIdentity::new(2).root_public(),
            )
            .unwrap(),
        )
        .unwrap();
    let canonical = sequence_submission(&promoted, 3, group.receipt_head, group.coordination_id);
    apply_candidate(&mut owner, "owner-merges-promotion", canonical.clone());
    apply_candidate(&mut dave, "dave-merges-promotion", canonical);

    let left = dave
        .execute(ClientCommand::leave_group("dave-leaves", group.group_id).unwrap())
        .unwrap();

    let sent = outbound(&left);
    assert_eq!(sent.len(), 1, "one proposal, to the owner");
    assert_eq!(sent[0].kind, wire_proto::OutboundKind::Pairwise as i32);
    assert_eq!(
        sent[0].destination,
        pigeon_core::mailbox_address(&TestIdentity::new(1).root_public())
    );
    assert_eq!(held_bytes(&dave), 0, "{:?}", held_controls(&dave));
}

#[test]
fn leaving_without_a_chat_with_any_admin_is_refused() {
    let group = create_group_with_dave();
    let mut dave = group.dave;
    dave.execute(
        ClientCommand::remove_pairwise_contact(
            "dave-removes-owner",
            MemberId::of(&TestIdentity::new(1).root_public()),
        )
        .unwrap(),
    )
    .unwrap();

    let result = dave.execute(ClientCommand::leave_group("dave-leaves", group.group_id).unwrap());

    assert!(matches!(result, Err(Error::InvalidKey)), "{result:?}");
    assert_eq!(held_bytes(&dave), 0);
    assert!(!snapshot(&dave).groups[0].local_leave_pending);
}

#[test]
fn join_material_is_issued_only_to_the_contact_that_asked_for_it() {
    let [mut owner, mut bob, _] = group_clients(MemoryStateStore::default(), [1, 2, 3]);
    let strangers_request = GroupJoinRequest::create(
        &TestIdentity::new(STRANGER),
        GroupId::from_bytes([7; 32]),
        [8; 32],
        "https://relay.example",
    )
    .unwrap();
    let forwarded = owner
        .execute(
            ClientCommand::send_pairwise_control(
                "owner-forwards-request",
                TestIdentity::new(2).root_public(),
                wire_proto::OutboundKind::GroupJoinRequest,
                strangers_request.encode(),
            )
            .unwrap(),
        )
        .unwrap();
    let payload = common::decode_outbound(&forwarded.outbound[0]).payload;

    let result = bob
        .execute(ClientCommand::apply_pairwise_control("bob-receives-forwarded", payload).unwrap());

    assert!(matches!(result, Err(Error::InvalidSignature)), "{result:?}");
    assert_eq!(held_bytes(&bob), 0);
}

#[test]
fn a_control_an_older_core_held_for_a_stranger_is_dropped_on_the_next_command() {
    let group = create_group_with_dave();
    let mut state = checkpoint(&group.dave);
    state.pending_outbound.push(wire_proto::OutboundItem {
        item_id: "older-leave-proposal".to_owned(),
        kind: wire_proto::OutboundKind::GroupLeaveProposal as i32,
        relay_url: "https://relay.example".to_owned(),
        destination: TestIdentity::new(STRANGER).root_public().to_vec(),
        payload: vec![1; 7_000],
        local_only: false,
    });
    let bytes = state.encode_to_vec();
    let store = TestStore::from_checkpoint(SealedCheckpoint {
        generation: state.generation,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    });
    let mut dave = TestClient::new(store, TestIdentity::new(4)).unwrap();
    assert!(held_bytes(&dave) > 0);

    dave.execute(
        ClientCommand::acknowledge_effects("dave-next-command", Vec::new(), Vec::new()).unwrap(),
    )
    .unwrap();

    assert_eq!(held_bytes(&dave), 0);
}
