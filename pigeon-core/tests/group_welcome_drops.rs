//! Welcomes travel once, as a drop on the group relay (ADR 0005). Members
//! get a small notice naming the drop and its hash; contacts in their chat,
//! invite joiners in their reply inbox.

mod common;

use common::fixtures::{CreatedGroup, create_group_with_members, group_text};
use common::welcome::{deposit_welcome, join_from_notice, pending_drops};
use common::{
    COORDINATOR, TestClient, TestIdentity, coordinator_candidate, created_group_id, event,
    outbound, snapshot,
};
use pigeon_core::{ClientCommand, Error, MemoryStateStore, wire_proto};
use prost::Message;

use wire_proto::client_command::Body;

const NOW: i64 = 1_700_000_000_000;
const EXPIRY: i64 = NOW + 7 * 24 * 60 * 60 * 1000;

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

fn execute(client: &mut TestClient, id: &str, body: Body) -> wire_proto::ClientOutput {
    let wire = wire_proto::ClientCommand {
        version: pigeon_core::PROTOCOL_VERSION,
        command_id: id.to_owned(),
        body: Some(body),
    }
    .encode_to_vec();
    wire_proto::ClientOutput::decode(
        client
            .execute(ClientCommand::decode(&wire).unwrap())
            .unwrap()
            .encode()
            .as_slice(),
    )
    .unwrap()
}

fn invite_envelope(
    admin: &mut TestClient,
    id: &str,
    item: &wire_proto::OutboundItem,
) -> wire_proto::ClientOutput {
    execute(
        admin,
        id,
        Body::ApplyGroupInviteInboxEnvelope(wire_proto::ApplyGroupInviteInboxEnvelope {
            inbox_address: item.destination.clone(),
            ciphertext: item.payload.clone(),
            now_ms: NOW,
        }),
    )
}

fn invite_reply(
    joiner: &mut TestClient,
    id: &str,
    item: &wire_proto::OutboundItem,
) -> wire_proto::ClientOutput {
    execute(
        joiner,
        id,
        Body::ApplyGroupInviteReply(wire_proto::ApplyGroupInviteReply {
            reply_address: item.destination.clone(),
            ciphertext: item.payload.clone(),
            now_ms: NOW,
        }),
    )
}

#[test]
fn an_invite_joiner_who_is_not_a_contact_joins_from_the_drop() {
    let mut admin = TestClient::new(MemoryStateStore::default(), TestIdentity::new(1)).unwrap();
    execute(
        &mut admin,
        "create",
        Body::CreateGroup(wire_proto::CreateGroup {
            name: "Open Event".to_owned(),
            member_identities: vec![],
            relay_url: "https://relay.example/group".to_owned(),
            mesh_enabled: false,
            coordinator_public_key: TestIdentity::new(COORDINATOR).root_public().to_vec(),
        }),
    );
    let group = snapshot(&admin).groups.remove(0);
    execute(
        &mut admin,
        "invite",
        Body::CreateGroupInvite(wire_proto::CreateGroupInvite {
            group_id: group.group_id.clone(),
            mode: wire_proto::GroupInviteMode::Public as i32,
            expires_at_ms: EXPIRY,
            now_ms: NOW,
        }),
    );
    let ticket = snapshot(&admin).group_invites[0].ticket.clone();
    let mut carol = TestClient::new(MemoryStateStore::default(), TestIdentity::new(3)).unwrap();
    let started = execute(
        &mut carol,
        "start",
        Body::StartGroupInviteJoin(wire_proto::StartGroupInviteJoin {
            ticket,
            now_ms: NOW,
        }),
    );
    let approved = invite_envelope(&mut admin, "request", &started.outbound[0]);
    let material = invite_reply(&mut carol, "approval", &approved.outbound[0]);
    let staged = invite_envelope(&mut admin, "material", &material.outbound[0]);
    let submission =
        wire_proto::GroupCoordinatorSubmission::decode(staged.outbound[0].payload.as_slice())
            .unwrap();
    let coordination_id: [u8; 32] = group.coordination_id.clone().try_into().unwrap();
    admin
        .execute(
            ClientCommand::apply_group_coordinator_candidate(
                "landed",
                coordinator_candidate(&submission, 1, [0; 32], coordination_id),
            )
            .unwrap(),
        )
        .unwrap();

    let (welcome, released) = deposit_welcome(&mut admin, "deposit");
    let notice = released
        .iter()
        .find(|item| item.kind == wire_proto::OutboundKind::GroupInviteReply as i32)
        .expect("the notice goes to the joiner's reply inbox");
    assert_eq!(notice.destination, approved.outbound[0].destination);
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
    let fetch = invite_reply(&mut carol, "notice", notice);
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
