//! Joining a group by invite link: the commands a host runs for the joiner and
//! the admin, carried through invite inboxes.

use pigeon_core::{ClientCommand, GroupId, MemoryStateStore, wire_proto};
use prost::Message;

use super::fixtures::acknowledge_all;
use super::welcome::deposit_welcome;
use super::{
    COORDINATOR, TestClient, TestIdentity, apply_candidate, coordinator_candidate, receipt_hash,
    sequence_submission, snapshot,
};

use wire_proto::client_command::Body;

pub const NOW: i64 = 1_700_000_000_000;
pub const EXPIRY: i64 = NOW + 7 * 24 * 60 * 60 * 1000;

pub fn execute(client: &mut TestClient, id: &str, body: Body) -> wire_proto::ClientOutput {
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

/// Delivers `item` to the admin's invite inbox.
pub fn invite_envelope(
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

/// Delivers `item` to the joiner's reply inbox.
pub fn invite_reply(
    joiner: &mut TestClient,
    id: &str,
    item: &wire_proto::OutboundItem,
    now_ms: i64,
) -> wire_proto::ClientOutput {
    execute(
        joiner,
        id,
        Body::ApplyGroupInviteReply(wire_proto::ApplyGroupInviteReply {
            reply_address: item.destination.clone(),
            ciphertext: item.payload.clone(),
            now_ms,
        }),
    )
}

/// An admin's group, open to a joiner by public link, up to the moment the
/// admin's Welcome is on the relay and its notice is on the way.
pub struct InviteJoin {
    pub admin: TestClient,
    pub joiner: TestClient,
    pub group: wire_proto::GroupState,
    pub reply_address: Vec<u8>,
    pub welcome: Vec<u8>,
    pub notice: wire_proto::OutboundItem,
    /// The change that added the joiner. It follows a rename, the group's first.
    pub landed: Vec<u8>,
}

/// Admin `admin_seed` creates a group and a public link, and joiner
/// `joiner_seed` follows it until the admin deposits the Welcome.
pub fn invite_join(admin_seed: u8, joiner_seed: u8) -> InviteJoin {
    let mut admin =
        TestClient::new(MemoryStateStore::default(), TestIdentity::new(admin_seed)).unwrap();
    execute(
        &mut admin,
        "create",
        Body::CreateGroup(wire_proto::CreateGroup {
            name: "Open Event".to_owned(),
            member_identities: vec![],
            relay_url: "https://relay.example/group".to_owned(),
            coordinator_public_key: TestIdentity::new(COORDINATOR).root_public().to_vec(),
        }),
    );
    let group = snapshot(&admin).groups.remove(0);
    let group_id = GroupId::from_bytes(group.group_id.clone().try_into().unwrap());
    let coordination_id: [u8; 32] = group.coordination_id.clone().try_into().unwrap();
    let renamed = admin
        .execute(ClientCommand::rename_group("rename", group_id, "Open Day").unwrap())
        .unwrap();
    let renamed = sequence_submission(&renamed, 1, [0; 32], coordination_id);
    apply_candidate(&mut admin, "renamed", renamed.clone());
    acknowledge_all(&mut admin, "rename-settled");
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
    let mut joiner =
        TestClient::new(MemoryStateStore::default(), TestIdentity::new(joiner_seed)).unwrap();
    let started = execute(
        &mut joiner,
        "start",
        Body::StartGroupInviteJoin(wire_proto::StartGroupInviteJoin {
            ticket,
            now_ms: NOW,
        }),
    );
    let approved = invite_envelope(&mut admin, "request", &started.outbound[0]);
    let material = invite_reply(&mut joiner, "approval", &approved.outbound[0], NOW);
    let staged = invite_envelope(&mut admin, "material", &material.outbound[0]);
    let submission =
        wire_proto::GroupCoordinatorSubmission::decode(staged.outbound[0].payload.as_slice())
            .unwrap();
    let landed = coordinator_candidate(&submission, 2, receipt_hash(&renamed), coordination_id);
    apply_candidate(&mut admin, "landed", landed.clone());
    let (welcome, released) = deposit_welcome(&mut admin, "deposit");
    let notice = released
        .into_iter()
        .find(|item| item.kind == wire_proto::OutboundKind::GroupInviteReply as i32)
        .expect("the notice goes to the joiner's reply inbox");
    InviteJoin {
        admin,
        joiner,
        group,
        reply_address: approved.outbound[0].destination.clone(),
        welcome,
        notice,
        landed,
    }
}
