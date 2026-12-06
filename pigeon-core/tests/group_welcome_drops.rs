//! Welcomes travel once, as a drop on the group relay (ADR 0005). Members
//! get a small notice naming the drop and its hash; contacts in their chat,
//! invite joiners in their reply inbox.

mod common;

use common::fixtures::{CreatedGroup, create_group_with_members, group_text};
use common::invite::{InviteJoin, NOW, invite_join, invite_reply};
use common::welcome::{deposit_welcome, join_from_notice, pending_drops};
use common::{COORDINATOR, TestClient, TestIdentity, created_group_id, event, outbound, snapshot};
use pigeon_core::{ClientCommand, Error, MemoryStateStore, wire_proto};
use prost::Message;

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

fn notice_for(released: &[wire_proto::OutboundItem], member: u8) -> wire_proto::OutboundItem {
    released
        .iter()
        .find(|item| {
            item.kind == wire_proto::OutboundKind::Pairwise as i32
                && item.destination
                    == pigeon_core::mailbox_address(&TestIdentity::new(member).root_public())
        })
        .unwrap()
        .clone()
}

fn pending_fetches(client: &TestClient) -> Vec<wire_proto::OutboundItem> {
    snapshot(client)
        .pending_outbound
        .into_iter()
        .filter(|item| item.kind == wire_proto::OutboundKind::GroupWelcomeFetch as i32)
        .collect()
}

#[test]
fn a_commit_deposits_one_drop_and_notices_wait_for_the_deposit() {
    let CreatedGroup {
        mut owner, created, ..
    } = created();

    let drops = pending_drops(&owner);
    assert_eq!(drops.len(), 1);
    let (item, drop) = &drops[0];
    assert_eq!(drop.readers, 2);
    assert_eq!(drop.locator.len(), 32);
    assert_eq!(
        item.destination,
        snapshot(&owner).groups[0].coordination_id,
        "the drop goes to the group's relay log"
    );
    assert!(
        outbound(&created)
            .iter()
            .all(|item| item.kind != wire_proto::OutboundKind::Pairwise as i32),
        "no notice before the relay stores the drop"
    );

    let (_, released) = deposit_welcome(&mut owner, "deposit");
    let notices: Vec<_> = released
        .iter()
        .filter(|item| item.kind == wire_proto::OutboundKind::Pairwise as i32)
        .collect();
    assert_eq!(notices.len(), 2);
    assert!(
        notices.iter().all(|item| item.encoded_len() < 16 * 1024),
        "a notice is small; the Welcome never travels in a chat"
    );
}

#[test]
fn contacts_join_from_the_drop_and_exchange_group_messages() {
    let CreatedGroup {
        mut owner,
        mut bob,
        created,
        ..
    } = created();
    let group_id = created_group_id(&created);
    let (welcome, released) = deposit_welcome(&mut owner, "deposit");

    let joined = join_from_notice(
        &mut bob,
        &TestIdentity::new(2).root_public(),
        "bob",
        &released,
        &welcome,
    );

    assert!(matches!(
        event(&joined, 0).body,
        Some(wire_proto::app_event::Body::GroupCreated(_))
    ));
    assert!(pending_fetches(&bob).is_empty(), "the fetch is done");
    let from_owner = group_text(&mut owner, "owner-says", group_id);
    let received = bob
        .execute(ClientCommand::apply_group_message("bob-reads", from_owner).unwrap())
        .unwrap();
    assert!(matches!(
        event(&received, 0).body,
        Some(wire_proto::app_event::Body::GroupMessageReceived(_))
    ));
    let from_bob = group_text(&mut bob, "bob-says", group_id);
    let received = owner
        .execute(ClientCommand::apply_group_message("owner-reads", from_bob).unwrap())
        .unwrap();
    assert!(matches!(
        event(&received, 0).body,
        Some(wire_proto::app_event::Body::GroupMessageReceived(_))
    ));
}

#[test]
fn a_welcome_whose_hash_no_notice_names_is_refused() {
    let CreatedGroup {
        mut owner, mut bob, ..
    } = created();
    let (welcome, released) = deposit_welcome(&mut owner, "deposit");
    let notice = notice_for(&released, 2);
    bob.execute(ClientCommand::apply_pairwise_control("notice", notice.payload).unwrap())
        .unwrap();
    let mut altered = welcome.clone();
    let last = altered.len() - 1;
    altered[last] ^= 1;

    let refused = bob.execute(ClientCommand::apply_group_welcome_drop("altered", altered).unwrap());

    assert!(matches!(refused, Err(Error::InvalidSignature)));
    assert!(snapshot(&bob).groups.is_empty());
    assert_eq!(pending_fetches(&bob).len(), 1, "the fetch still waits");
    bob.execute(ClientCommand::apply_group_welcome_drop("genuine", welcome).unwrap())
        .unwrap();
    assert_eq!(snapshot(&bob).groups.len(), 1);
}

#[test]
fn a_welcome_without_a_notice_is_refused() {
    let CreatedGroup {
        mut owner, mut bob, ..
    } = created();
    let (welcome, _) = deposit_welcome(&mut owner, "deposit");

    let refused = bob.execute(ClientCommand::apply_group_welcome_drop("unasked", welcome).unwrap());

    assert!(matches!(refused, Err(Error::InvalidSignature)));
    assert!(snapshot(&bob).groups.is_empty());
}

#[test]
fn a_repeated_notice_queues_one_fetch() {
    let CreatedGroup {
        mut owner, mut bob, ..
    } = created();
    let (_, released) = deposit_welcome(&mut owner, "deposit");
    let notice = notice_for(&released, 2);

    bob.execute(ClientCommand::apply_pairwise_control("first", notice.payload.clone()).unwrap())
        .unwrap();
    bob.execute(ClientCommand::apply_pairwise_control("again", notice.payload).unwrap())
        .unwrap();

    assert_eq!(pending_fetches(&bob).len(), 1);
}

#[test]
fn an_expired_drop_ends_the_fetch_without_a_join() {
    let CreatedGroup {
        mut owner, mut bob, ..
    } = created();
    let (_, released) = deposit_welcome(&mut owner, "deposit");
    bob.execute(
        ClientCommand::apply_pairwise_control("notice", notice_for(&released, 2).payload).unwrap(),
    )
    .unwrap();
    let fetch = pending_fetches(&bob).remove(0);

    bob.execute(
        ClientCommand::acknowledge_effects("drop-missing", vec![fetch.item_id], Vec::new())
            .unwrap(),
    )
    .unwrap();

    assert!(pending_fetches(&bob).is_empty());
    assert!(snapshot(&bob).groups.is_empty());
}

#[test]
fn an_invite_joiner_who_is_not_a_contact_joins_from_the_drop() {
    let InviteJoin {
        mut admin,
        joiner: mut carol,
        group,
        reply_address,
        welcome,
        notice,
    } = invite_join(1, 3);
    assert_eq!(notice.destination, reply_address);
    let dashes: Vec<_> = notice
        .item_id
        .match_indices('-')
        .map(|(at, _)| at)
        .collect();
    assert_eq!(
        (notice.item_id.len(), dashes),
        (36, vec![8, 13, 18, 23]),
        "invite relays take UUID request ids"
    );
    let fetch = invite_reply(&mut carol, "notice", &notice, NOW);
    assert_eq!(fetch.outbound.len(), 1);
    assert_eq!(
        fetch.outbound[0].kind,
        wire_proto::OutboundKind::GroupWelcomeFetch as i32
    );
    assert_eq!(fetch.outbound[0].relay_url, "https://relay.example/group");
    carol
        .execute(ClientCommand::apply_group_welcome_drop("fetched", welcome).unwrap())
        .unwrap();

    let joined = snapshot(&carol);
    assert_eq!(joined.groups.len(), 1);
    assert_eq!(joined.groups[0].group_id, group.group_id);
    assert_eq!(
        joined.group_invite_joins[0].progress,
        wire_proto::GroupInviteProgress::Joined as i32
    );
    let group_id = created_group_id_of(&joined.groups[0]);
    let from_admin = group_text(&mut admin, "admin-says", group_id);
    let received = carol
        .execute(ClientCommand::apply_group_message("carol-reads", from_admin).unwrap())
        .unwrap();
    assert!(matches!(
        event(&received, 0).body,
        Some(wire_proto::app_event::Body::GroupMessageReceived(_))
    ));
    let from_carol = group_text(&mut carol, "carol-says", group_id);
    let received = admin
        .execute(ClientCommand::apply_group_message("admin-reads", from_carol).unwrap())
        .unwrap();
    assert!(matches!(
        event(&received, 0).body,
        Some(wire_proto::app_event::Body::GroupMessageReceived(_))
    ));
}

fn created_group_id_of(group: &wire_proto::GroupState) -> pigeon_core::GroupId {
    pigeon_core::GroupId::from_bytes(group.group_id.clone().try_into().unwrap())
}
