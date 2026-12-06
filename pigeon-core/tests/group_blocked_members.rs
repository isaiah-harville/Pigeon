//! Blocking reaches into groups (ADR 0015): a Welcome whose adder is blocked
//! is refused without a join or an event, and a blocked member's messages in a
//! group already shared still arrive, for the host to collapse.

mod common;

use common::fixtures::{CreatedGroup, create_group_with_members, group_text};
use common::invite::{InviteJoin, NOW, invite_join, invite_reply};
use common::welcome::deposit_welcome;
use common::{COORDINATOR, TestClient, TestIdentity, created_group_id, event, snapshot};
use pigeon_core::{ClientCommand, MemberId, MemoryStateStore, wire_proto};

fn block(client: &mut TestClient, label: &str, seed: u8) {
    client
        .execute(
            ClientCommand::block_pairwise_contact(
                label,
                MemberId::of(&TestIdentity::new(seed).root_public()),
            )
            .unwrap(),
        )
        .unwrap();
}

fn pending_fetches(client: &TestClient) -> usize {
    snapshot(client)
        .pending_outbound
        .iter()
        .filter(|item| item.kind == wire_proto::OutboundKind::GroupWelcomeFetch as i32)
        .count()
}

fn created() -> CreatedGroup<MemoryStateStore> {
    create_group_with_members(
        MemoryStateStore::default(),
        [1, 2, 3],
        "create",
        "Friends",
        TestIdentity::new(COORDINATOR).root_public(),
        false,
    )
}

#[test]
fn a_welcome_from_an_adder_blocked_after_the_notice_is_refused_quietly() {
    let CreatedGroup {
        mut owner, mut bob, ..
    } = created();
    let (welcome, released) = deposit_welcome(&mut owner, "deposit");
    let notice = released
        .iter()
        .find(|item| {
            item.kind == wire_proto::OutboundKind::Pairwise as i32
                && item.destination
                    == pigeon_core::mailbox_address(&TestIdentity::new(2).root_public())
        })
        .unwrap();
    bob.execute(ClientCommand::apply_pairwise_control("notice", notice.payload.clone()).unwrap())
        .unwrap();
    block(&mut bob, "block-owner", 1);

    let refused = bob
        .execute(ClientCommand::apply_group_welcome_drop("fetched", welcome.clone()).unwrap())
        .expect("a blocked adder's Welcome is consumed, not an error");

    assert!(refused.events.is_empty(), "no event for a refused Welcome");
    assert!(refused.outbound.is_empty());
    assert!(snapshot(&bob).groups.is_empty(), "Bob did not join");
    assert_eq!(pending_fetches(&bob), 0, "the fetch is consumed");
    let replay = bob.execute(ClientCommand::apply_group_welcome_drop("again", welcome).unwrap());
    assert!(replay.is_err(), "a replayed Welcome names no fetch");
    assert!(snapshot(&bob).groups.is_empty());
}

#[test]
fn an_invite_joiner_who_blocks_the_admin_refuses_the_welcome_and_ends_the_join() {
    let InviteJoin {
        mut joiner,
        welcome,
        notice,
        ..
    } = invite_join(1, 3);
    let fetch = invite_reply(&mut joiner, "notice", &notice, NOW);
    assert_eq!(fetch.outbound.len(), 1, "the notice queues a fetch");
    block(&mut joiner, "block-admin", 1);

    let refused = joiner
        .execute(ClientCommand::apply_group_welcome_drop("fetched", welcome).unwrap())
        .unwrap();

    assert!(refused.events.is_empty());
    let state = snapshot(&joiner);
    assert!(state.groups.is_empty(), "the joiner did not join");
    assert_eq!(pending_fetches(&joiner), 0);
    assert_eq!(
        state.group_invite_joins[0].progress,
        wire_proto::GroupInviteProgress::Rejected as i32,
        "the join ends instead of waiting for a group it will never enter"
    );
}

#[test]
fn an_unblocked_adders_welcome_still_joins() {
    let InviteJoin {
        mut joiner,
        welcome,
        notice,
        ..
    } = invite_join(1, 3);
    block(&mut joiner, "block-someone-else", 9);
    invite_reply(&mut joiner, "notice", &notice, NOW);

    joiner
        .execute(ClientCommand::apply_group_welcome_drop("fetched", welcome).unwrap())
        .unwrap();

    assert_eq!(snapshot(&joiner).groups.len(), 1);
}

#[test]
fn a_blocked_members_messages_in_a_shared_group_still_arrive() {
    let CreatedGroup {
        mut owner,
        mut bob,
        created,
        ..
    } = created();
    let group_id = created_group_id(&created);
    let (welcome, released) = deposit_welcome(&mut owner, "deposit");
    common::welcome::join_from_notice(
        &mut bob,
        &TestIdentity::new(2).root_public(),
        "bob",
        &released,
        &welcome,
    );
    block(&mut bob, "block-owner", 1);

    let from_owner = group_text(&mut owner, "owner-says", group_id);
    let received = bob
        .execute(ClientCommand::apply_group_message("bob-reads", from_owner).unwrap())
        .unwrap();

    let Some(wire_proto::app_event::Body::GroupMessageReceived(message)) = event(&received, 0).body
    else {
        panic!("the blocked member's message still reaches the host");
    };
    assert_eq!(
        message.sender_identity,
        TestIdentity::new(1).root_public().to_vec(),
        "the host can tell it is from the blocked member"
    );
}
