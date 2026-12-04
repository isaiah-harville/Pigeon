mod common;

use common::{COORDINATOR, TestClient, TestIdentity, checkpoint, coordinator_candidate, snapshot};
use pigeon_core::{ClientCommand, MemoryStateStore, wire_proto};
use prost::Message;

use wire_proto::client_command::Body;

const NOW: i64 = 1_700_000_000_000;
const EXPIRY: i64 = NOW + 7 * 24 * 60 * 60 * 1000;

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

fn owner_with_group() -> TestClient {
    let mut owner = TestClient::new(MemoryStateStore::default(), TestIdentity::new(1)).unwrap();
    execute(
        &mut owner,
        "create",
        Body::CreateGroup(wire_proto::CreateGroup {
            name: "Open Event".to_owned(),
            member_identities: vec![],
            relay_url: "https://relay.example/group".to_owned(),
            mesh_enabled: false,
            coordinator_public_key: TestIdentity::new(COORDINATOR).root_public().to_vec(),
        }),
    );
    owner
}

fn joiner(seed: u8) -> TestClient {
    TestClient::new(MemoryStateStore::default(), TestIdentity::new(seed)).unwrap()
}

fn create_invite(admin: &mut TestClient, id: &str, mode: wire_proto::GroupInviteMode) -> Vec<u8> {
    let group_id = snapshot(admin).groups[0].group_id.clone();
    execute(
        admin,
        id,
        Body::CreateGroupInvite(wire_proto::CreateGroupInvite {
            group_id,
            mode: mode as i32,
            expires_at_ms: EXPIRY,
            now_ms: NOW,
        }),
    );
    snapshot(admin).group_invites.last().unwrap().ticket.clone()
}

fn start_join(joiner: &mut TestClient, id: &str, ticket: Vec<u8>) -> wire_proto::ClientOutput {
    execute(
        joiner,
        id,
        Body::StartGroupInviteJoin(wire_proto::StartGroupInviteJoin {
            ticket,
            now_ms: NOW,
        }),
    )
}

fn deliver_to_inbox(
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

fn deliver_reply(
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

fn reject_first_request(
    admin: &mut TestClient,
    id: &str,
    request: &wire_proto::OutboundItem,
) -> wire_proto::ClientOutput {
    let request_id = snapshot(admin).group_invites[0].requests[0]
        .request_id
        .clone();
    execute(
        admin,
        id,
        Body::DecideGroupInviteRequest(wire_proto::DecideGroupInviteRequest {
            inbox_address: request.destination.clone(),
            request_id,
            approve: false,
            now_ms: NOW,
        }),
    )
}

fn refresh(client: &mut TestClient, id: &str, now_ms: i64) {
    execute(
        client,
        id,
        Body::RefreshGroupInvites(wire_proto::RefreshGroupInvites { now_ms }),
    );
}

#[test]
fn public_invite_auto_approves_and_material_stages_only_after_checkpoint() {
    let mut admin = owner_with_group();
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Public);
    let mut joiner = joiner(2);
    let started = start_join(&mut joiner, "start", ticket);
    assert_eq!(started.outbound.len(), 1);
    assert_eq!(
        started.outbound[0].kind,
        wire_proto::OutboundKind::GroupInviteRequest as i32
    );
    let approved = deliver_to_inbox(&mut admin, "receive", &started.outbound[0]);
    assert_eq!(approved.outbound.len(), 1);
    assert_eq!(
        approved.outbound[0].kind,
        wire_proto::OutboundKind::GroupInviteReply as i32
    );
    let material = deliver_reply(&mut joiner, "reply", &approved.outbound[0], NOW);
    assert_eq!(material.outbound.len(), 1);
    assert_eq!(
        material.outbound[0].kind,
        wire_proto::OutboundKind::GroupInviteMaterial as i32
    );
    let staged = deliver_to_inbox(&mut admin, "material", &material.outbound[0]);
    assert_eq!(staged.outbound.len(), 1);
    assert_eq!(
        staged.outbound[0].kind,
        wire_proto::OutboundKind::GroupCoordinator as i32
    );
    assert_eq!(
        snapshot(&joiner).group_invite_joins[0].progress,
        wire_proto::GroupInviteProgress::Approved as i32
    );
}

#[test]
fn private_invite_waits_for_approval_and_can_be_rejected() {
    let mut admin = owner_with_group();
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Private);
    let mut joiner = joiner(2);
    let started = start_join(&mut joiner, "start", ticket.clone());
    let request = &started.outbound[0];
    let pending = deliver_to_inbox(&mut admin, "receive", request);
    assert!(pending.outbound.is_empty());
    let rejected = reject_first_request(&mut admin, "reject", request);
    assert_eq!(rejected.outbound.len(), 1);
    let response = &rejected.outbound[0];
    let result = deliver_reply(&mut joiner, "reply", response, NOW);
    assert!(result.outbound.is_empty());
    assert_eq!(
        result.invite_envelope_outcome,
        wire_proto::GroupInviteEnvelopeOutcome::Accepted as i32
    );
    let replay = deliver_reply(&mut joiner, "reply-replay", response, NOW);
    assert_eq!(
        replay.invite_envelope_outcome,
        wire_proto::GroupInviteEnvelopeOutcome::Rejected as i32
    );
    assert_eq!(
        snapshot(&joiner).group_invite_joins[0].progress,
        wire_proto::GroupInviteProgress::Rejected as i32
    );
    start_join(&mut joiner, "retry-after-rejection", ticket);
    assert_eq!(snapshot(&joiner).group_invite_joins.len(), 1);
}

#[test]
fn replayed_invite_request_is_durably_rejected_without_a_second_approval() {
    let mut admin = owner_with_group();
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Public);
    let request = start_join(&mut joiner(2), "start", ticket)
        .outbound
        .remove(0);
    let first = deliver_to_inbox(&mut admin, "first", &request);
    assert_eq!(
        first.invite_envelope_outcome,
        wire_proto::GroupInviteEnvelopeOutcome::Accepted as i32
    );
    let before = snapshot(&admin);
    let replay = deliver_to_inbox(&mut admin, "replay", &request);
    assert_eq!(
        replay.invite_envelope_outcome,
        wire_proto::GroupInviteEnvelopeOutcome::Rejected as i32
    );
    assert!(replay.outbound.is_empty());
    let after = snapshot(&admin);
    assert_eq!(after.group_invites[0].requests.len(), 1);
    assert_eq!(after.pending_outbound.len(), before.pending_outbound.len());
}

#[test]
fn invite_mailbox_challenge_signer_uses_only_active_stored_keys() {
    let mut admin = owner_with_group();
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Private);
    let ticket = pigeon_core::GroupInviteTicket::decode(&ticket).unwrap();
    let nonce = [7u8; 32];
    let signature = admin
        .sign_group_invite_mailbox_challenge(ticket.inbox_address().as_slice(), &nonce)
        .unwrap();
    ticket
        .inbox_address()
        .verify(
            &pigeon_core::mailbox_challenge_transcript(&nonce),
            &signature,
        )
        .unwrap();
    execute(
        &mut admin,
        "revoke",
        Body::RevokeGroupInvite(wire_proto::RevokeGroupInvite {
            inbox_address: ticket.inbox_address().to_vec(),
        }),
    );
    assert!(
        admin
            .sign_group_invite_mailbox_challenge(ticket.inbox_address().as_slice(), &nonce)
            .is_err()
    );
}

#[test]
fn public_request_waits_for_pending_mutation_then_auto_approves_on_receipt() {
    let mut admin = owner_with_group();
    let group = snapshot(&admin).groups.remove(0);
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Public);
    let changed = execute(
        &mut admin,
        "rename",
        Body::ChangeGroupPolicy(wire_proto::ChangeGroupPolicy {
            group_id: group.group_id,
            kind: wire_proto::GroupPolicyChangeKind::NameChanged as i32,
            subject_identity: Vec::new(),
            string_value: "Changed".to_owned(),
            bool_value: false,
        }),
    );
    let submission =
        wire_proto::GroupCoordinatorSubmission::decode(changed.outbound[0].payload.as_slice())
            .unwrap();
    let request = start_join(&mut joiner(2), "start", ticket)
        .outbound
        .remove(0);
    let pending = deliver_to_inbox(&mut admin, "receive", &request);
    assert!(pending.outbound.is_empty());
    assert_eq!(
        snapshot(&admin).group_invites[0].requests[0].progress,
        wire_proto::GroupInviteProgress::Pending as i32
    );

    let coordination_id: [u8; 32] = group.coordination_id.try_into().unwrap();
    let receipt = coordinator_candidate(&submission, 1, [0; 32], coordination_id);
    let released = execute(
        &mut admin,
        "coordinator",
        Body::ApplyInbound(wire_proto::ApplyInbound {
            kind: wire_proto::OutboundKind::GroupCoordinator as i32,
            payload: receipt,
            request_id: "coordinator".to_owned(),
            now_ms: NOW + 1,
        }),
    );
    assert_eq!(
        released
            .outbound
            .iter()
            .filter(|item| item.kind == wire_proto::OutboundKind::GroupInviteReply as i32)
            .count(),
        1
    );
    assert_eq!(
        snapshot(&admin).group_invites[0].requests[0].progress,
        wire_proto::GroupInviteProgress::Approved as i32
    );
}

#[test]
fn expired_invites_are_pruned_before_active_invite_limit() {
    let mut admin = owner_with_group();
    let group_id = snapshot(&admin).groups[0].group_id.clone();
    let invite = |expires_at_ms, now_ms| {
        Body::CreateGroupInvite(wire_proto::CreateGroupInvite {
            group_id: group_id.clone(),
            mode: wire_proto::GroupInviteMode::Private as i32,
            expires_at_ms,
            now_ms,
        })
    };
    for index in 0..16 {
        execute(&mut admin, &format!("invite-{index}"), invite(NOW + 1, NOW));
    }
    assert_eq!(snapshot(&admin).group_invites.len(), 16);
    execute(&mut admin, "fresh-invite", invite(EXPIRY, NOW + 2));
    assert_eq!(snapshot(&admin).group_invites.len(), 1);
}

#[test]
fn terminal_request_is_pruned_without_losing_replay_defense() {
    let mut admin = owner_with_group();
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Private);
    let first_request = start_join(&mut joiner(2), "start-first", ticket.clone())
        .outbound
        .remove(0);
    deliver_to_inbox(&mut admin, "first-request", &first_request);
    reject_first_request(&mut admin, "reject", &first_request);
    let second_request = start_join(&mut joiner(3), "start-second", ticket)
        .outbound
        .remove(0);
    deliver_to_inbox(&mut admin, "second-request", &second_request);
    assert_eq!(snapshot(&admin).group_invites[0].requests.len(), 1);
    let replay = deliver_to_inbox(&mut admin, "first-replay", &first_request);
    assert_eq!(
        replay.invite_envelope_outcome,
        wire_proto::GroupInviteEnvelopeOutcome::Rejected as i32
    );
}

#[test]
fn authenticated_reply_after_ticket_expiry_terminates_pending_join() {
    let mut admin = owner_with_group();
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Private);
    let mut joiner = joiner(2);
    let request = start_join(&mut joiner, "start", ticket).outbound.remove(0);
    deliver_to_inbox(&mut admin, "receive", &request);
    let response = reject_first_request(&mut admin, "reject", &request)
        .outbound
        .remove(0);
    let result = deliver_reply(&mut joiner, "late-reply", &response, EXPIRY + 1);
    assert_eq!(
        result.invite_envelope_outcome,
        wire_proto::GroupInviteEnvelopeOutcome::Accepted as i32
    );
    assert_eq!(
        snapshot(&joiner).group_invite_joins[0].progress,
        wire_proto::GroupInviteProgress::Expired as i32
    );
}

#[test]
fn refresh_expires_unanswered_join_and_removes_unsent_request() {
    let mut admin = owner_with_group();
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Private);
    let mut joiner = joiner(2);
    start_join(&mut joiner, "start", ticket);
    assert_eq!(snapshot(&joiner).pending_outbound.len(), 1);
    refresh(&mut joiner, "refresh", EXPIRY + 1);
    let refreshed = snapshot(&joiner);
    assert_eq!(
        refreshed.group_invite_joins[0].progress,
        wire_proto::GroupInviteProgress::Expired as i32
    );
    assert!(refreshed.pending_outbound.is_empty());
    let state = checkpoint(&joiner);
    assert!(state.group_invite_joins[0].reply_inbox_state.is_empty());
    assert_eq!(
        state.group_invite_joins[0].reply_address.len(),
        pigeon_core::SIGNING_PUBLIC_KEY_BYTES
    );
    refresh(&mut joiner, "refresh-again", EXPIRY + 2);
    assert!(snapshot(&joiner).group_invite_joins.is_empty());
    refresh(&mut admin, "refresh", EXPIRY + 1);
    assert!(snapshot(&admin).group_invites.is_empty());
}

#[test]
fn invite_envelopes_fit_the_invite_ciphertext_limits() {
    let mut admin = owner_with_group();
    let ticket = create_invite(&mut admin, "invite", wire_proto::GroupInviteMode::Public);
    let mut joiner = joiner(2);
    let request = start_join(&mut joiner, "start", ticket).outbound.remove(0);
    let reply = deliver_to_inbox(&mut admin, "receive", &request)
        .outbound
        .remove(0);
    let material = deliver_reply(&mut joiner, "reply", &reply, NOW)
        .outbound
        .remove(0);
    assert!(request.payload.len() <= pigeon_core::MAX_GROUP_INVITE_CIPHERTEXT_BYTES);
    assert!(material.payload.len() <= pigeon_core::MAX_GROUP_INVITE_CIPHERTEXT_BYTES);
    assert!(reply.payload.len() <= pigeon_core::MAX_GROUP_INVITE_REPLY_BYTES);
}
