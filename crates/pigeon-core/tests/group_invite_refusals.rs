//! An invite inbox is read in order, so an envelope the admin can never use
//! is refused for good, and one it cannot use yet waits in the core.

mod common;

use common::invite::*;
use common::*;
use openmls::prelude::*;
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;
use pigeon_core::{
    ClientCommand, Error, GroupInviteInbox, GroupInviteTicket, GroupJoinMaterial, MemoryStateStore,
    TransactionalOpenMlsStorage, wire_proto,
};
use prost::Message;
use sha2::{Digest, Sha256};
use tls_codec::Serialize as _;
use wire_proto::client_command::Body;

struct Asked {
    admin: TestClient,
    ticket: GroupInviteTicket,
    request_id: [u8; 32],
}

/// An admin whose public link one joiner (seed 2) used and was approved on.
fn asked() -> Asked {
    let mut admin = TestClient::new(MemoryStateStore::default(), TestIdentity::new(1)).unwrap();
    execute(
        &mut admin,
        "create",
        Body::CreateGroup(wire_proto::CreateGroup {
            name: "Open".into(),
            relay_url: "https://relay.example/group".into(),
            coordinator_public_key: TestIdentity::new(COORDINATOR).root_public().to_vec(),
            ..Default::default()
        }),
    );
    let group_id = snapshot(&admin).groups.remove(0).group_id;
    execute(
        &mut admin,
        "invite",
        Body::CreateGroupInvite(wire_proto::CreateGroupInvite {
            group_id,
            mode: wire_proto::GroupInviteMode::Public as i32,
            expires_at_ms: EXPIRY,
            now_ms: NOW,
        }),
    );
    let ticket = snapshot(&admin).group_invites[0].ticket.clone();
    let mut joiner = TestClient::new(MemoryStateStore::default(), TestIdentity::new(2)).unwrap();
    let started = execute(
        &mut joiner,
        "start",
        Body::StartGroupInviteJoin(wire_proto::StartGroupInviteJoin {
            ticket: ticket.clone(),
            now_ms: NOW,
        }),
    );
    invite_envelope(&mut admin, "request", &started.outbound[0]);
    let request_id = snapshot(&joiner).group_invite_joins[0]
        .request_id
        .clone()
        .try_into()
        .unwrap();
    Asked {
        admin,
        ticket: GroupInviteTicket::decode(&ticket).unwrap(),
        request_id,
    }
}

fn material(ticket: &GroupInviteTicket) -> wire_proto::GroupJoinMaterial {
    let owner = TestIdentity::new(1).root_public();
    let issued = GroupJoinMaterial::issue_for(
        &TestIdentity::new(2),
        owner,
        owner,
        ticket.group_id(),
        ticket.coordination_id(),
        &mut TransactionalOpenMlsStorage::new(),
    )
    .unwrap();
    wire_proto::GroupJoinMaterial::decode(issued.encode().as_slice()).unwrap()
}

fn send(
    asked: &mut Asked,
    id: &str,
    material: &wire_proto::GroupJoinMaterial,
) -> Result<pigeon_core::ClientOutput, Error> {
    let material = GroupJoinMaterial::decode(&material.encode_to_vec()).unwrap();
    let ciphertext =
        GroupInviteInbox::seal_material(&asked.ticket, asked.request_id, &material, NOW).unwrap();
    let command = wire_proto::ClientCommand {
        version: pigeon_core::PROTOCOL_VERSION,
        command_id: id.into(),
        body: Some(Body::ApplyGroupInviteInboxEnvelope(
            wire_proto::ApplyGroupInviteInboxEnvelope {
                inbox_address: asked.ticket.inbox_address().to_vec(),
                ciphertext,
                now_ms: NOW,
            },
        )),
    };
    asked
        .admin
        .execute(ClientCommand::decode(&command.encode_to_vec()).unwrap())
}

fn is_rejected(output: &pigeon_core::ClientOutput) -> bool {
    let output = wire_proto::ClientOutput::decode(output.encode().as_slice()).unwrap();
    output.invite_envelope_outcome() == wire_proto::GroupInviteEnvelopeOutcome::Rejected
}

/// `material` with its KeyPackage replaced, and the reservation signed again
/// by the joiner, so only the KeyPackage itself is wrong.
fn with_key_package(
    ticket: &GroupInviteTicket,
    key_package: Vec<u8>,
) -> wire_proto::GroupJoinMaterial {
    let mut material = material(ticket);
    let mut reserved =
        wire_proto::ReservedKeyPackage::decode(material.reserved_key_package.as_slice()).unwrap();
    let hash: [u8; 32] = Sha256::digest(&key_package).into();
    let mut message = b"pigeon.mls.key-package.consumer.v1".to_vec();
    message.extend_from_slice(TestIdentity::new(1).root_public().as_bytes());
    message.extend_from_slice(&hash);
    reserved.key_package = key_package;
    reserved.package_hash = hash.to_vec();
    reserved.reservation_signature = TestIdentity::new(2).root.sign(&message).to_vec();
    material.reserved_key_package = reserved.encode_to_vec();
    material
}

fn classical_key_package() -> Vec<u8> {
    let suite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;
    let signer = SignatureKeyPair::new(suite.signature_algorithm()).unwrap();
    KeyPackage::builder()
        .build(
            suite,
            &OpenMlsRustCrypto::default(),
            &signer,
            CredentialWithKey {
                credential: BasicCredential::new(b"member".to_vec()).into(),
                signature_key: signer.public().into(),
            },
        )
        .unwrap()
        .key_package()
        .tls_serialize_detached()
        .unwrap()
}

#[test]
fn unusable_join_material_is_refused_for_good() {
    let mut asked = asked();
    for (id, key_package) in [
        ("another-suite", classical_key_package()),
        ("not-a-key-package", vec![0xff; 40]),
    ] {
        let bad = with_key_package(&asked.ticket, key_package);
        assert!(is_rejected(&send(&mut asked, id, &bad).unwrap()), "{id}");
    }

    let good = material(&asked.ticket);
    assert!(!is_rejected(&send(&mut asked, "good", &good).unwrap()));
    assert_eq!(checkpoint(&asked.admin).pending_group_mutations.len(), 1);
}

#[test]
fn join_material_that_arrives_during_another_change_is_used_after_it() {
    let mut asked = asked();
    let group_id = asked.ticket.group_id();
    let renamed = asked
        .admin
        .execute(ClientCommand::rename_group("rename", group_id, "Busy").unwrap())
        .unwrap();
    let good = material(&asked.ticket);

    assert!(!is_rejected(&send(&mut asked, "good", &good).unwrap()));

    let candidate = sequence_submission(&renamed, 1, [0; 32], asked.ticket.coordination_id());
    apply_candidate(&mut asked.admin, "renamed", candidate);
    common::fixtures::acknowledge_all(&mut asked.admin, "settled");
    let pending = checkpoint(&asked.admin).pending_group_mutations;
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].subject_identities,
        [TestIdentity::new(2).root_public().to_vec()]
    );
}
