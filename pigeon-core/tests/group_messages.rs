mod common;

use common::{EngineMember, TestIdentity, engine_group, join_material};
use pigeon_core::{
    BufferDisposition, DeliveryLedger, GroupAction, GroupApplication, GroupCiphertext,
    GroupDeliveryState, GroupEngine, GroupId, TransactionalOpenMlsStorage,
};
use prost::Message;

fn send(sender: &mut EngineMember, body: &[u8], sent_at: i64) -> GroupCiphertext {
    sender
        .group
        .encrypt_application(
            &sender.identity,
            &mut sender.storage,
            GroupApplication::text(body.to_vec(), None, sent_at),
        )
        .unwrap()
}

#[test]
fn joiner_reads_join_epoch_but_not_prejoin_ciphertext() {
    let group_id = GroupId::from_bytes([6; 32]);
    let coordination_id = [7; 32];
    let (mut alice, [mut bob, mut carol]) =
        engine_group(1, [2, 3], group_id, coordination_id, "Birds");
    let dave = TestIdentity::new(4);
    let mut dave_storage = TransactionalOpenMlsStorage::new();

    let before = send(&mut alice, b"before", 1);
    let dave_material = join_material(
        &dave,
        &alice.identity,
        group_id,
        coordination_id,
        &mut dave_storage,
    );
    let add = alice
        .group
        .stage_candidate(
            &alice.identity,
            &mut alice.storage,
            GroupAction::Add {
                actor: alice.identity.root_public(),
                member_keys: Box::new(dave_material.member_keys()),
            },
            Some(dave_material),
        )
        .unwrap();
    for member in [&mut alice, &mut bob, &mut carol] {
        member.merge(add.commit());
    }
    let mut dave_group =
        GroupEngine::join_welcome(&dave, &mut dave_storage, add.welcome().unwrap()).unwrap();

    assert_eq!(
        bob.group
            .decrypt_application(&mut bob.storage, &before)
            .unwrap()
            .application()
            .text_body(),
        Some(b"before".as_slice())
    );
    assert!(
        dave_group
            .decrypt_application(&mut dave_storage, &before)
            .is_err()
    );
    let after = send(&mut alice, b"after", 2);
    let received = dave_group
        .decrypt_application(&mut dave_storage, &after)
        .unwrap();
    assert_eq!(received.sender_identity(), alice.identity.root_public());
    assert_eq!(
        received.application().text_body(),
        Some(b"after".as_slice())
    );
}

#[test]
fn removed_member_cannot_read_the_next_epoch() {
    let (mut alice, [mut bob, mut carol, mut dave]) = engine_group(
        11,
        [12, 13, 14],
        GroupId::from_bytes([16; 32]),
        [8; 32],
        "Birds",
    );

    let remove = alice.stage(GroupAction::Remove {
        actor: alice.identity.root_public(),
        subject: dave.identity.root_public(),
    });
    for member in [&mut alice, &mut bob, &mut carol, &mut dave] {
        member.merge(remove.commit());
    }

    let ciphertext = send(&mut alice, b"after removal", 3);
    assert!(
        dave.group
            .decrypt_application(&mut dave.storage, &ciphertext)
            .is_err()
    );
}

#[test]
fn ciphertext_hints_are_checked_against_authenticated_content() {
    let (mut alice, [mut bob, _]) = engine_group(
        21,
        [22, 23],
        GroupId::from_bytes([26; 32]),
        [9; 32],
        "Birds",
    );
    let ciphertext = send(&mut alice, b"authenticated", 4);

    let mut wire =
        pigeon_core::wire_proto::GroupApplicationCiphertext::decode(ciphertext.encode().as_slice())
            .unwrap();
    wire.message_id[0] ^= 1;
    let substituted = GroupCiphertext::decode(&wire.encode_to_vec()).unwrap();
    assert!(
        bob.group
            .decrypt_application(&mut bob.storage, &substituted)
            .is_err()
    );
}

#[test]
fn processed_secret_tree_state_survives_checkpoint_reload() {
    let (mut alice, [mut bob, _]) = engine_group(
        31,
        [32, 33],
        GroupId::from_bytes([36; 32]),
        [10; 32],
        "Birds",
    );
    let ciphertext = send(&mut alice, b"once", 5);
    bob.group
        .decrypt_application(&mut bob.storage, &ciphertext)
        .unwrap();

    let checkpoint = bob.storage.export_checkpoint().unwrap();
    let mut restored = TransactionalOpenMlsStorage::from_checkpoint(&checkpoint).unwrap();
    assert!(
        bob.group
            .decrypt_application(&mut restored, &ciphertext)
            .is_err()
    );
}

#[test]
fn acknowledgements_only_settle_the_authenticated_members_slot() {
    let group_id = pigeon_core::GroupId::from_bytes([1; 32]);
    let message_id = pigeon_core::GroupMessageId::from_bytes([2; 16]);
    let alice = common::public_key(3);
    let bob = common::public_key(4);
    let carol = common::public_key(5);
    let mut ledger = DeliveryLedger::new(group_id, message_id, 7, alice, vec![bob, carol]).unwrap();

    assert_eq!(ledger.state(), GroupDeliveryState::Sending);
    ledger.mark_sent();
    assert_eq!(ledger.state(), GroupDeliveryState::Sent);
    assert!(ledger.acknowledge(bob, carol, message_id).is_err());
    assert_eq!(ledger.state(), GroupDeliveryState::Sent);
    assert!(ledger.acknowledge(bob, alice, message_id).unwrap());
    assert_eq!(
        ledger.state(),
        GroupDeliveryState::DeliveredTo {
            delivered: 1,
            intended: 2,
        }
    );
    assert!(!ledger.acknowledge(bob, alice, message_id).unwrap());
    assert!(ledger.acknowledge(carol, alice, message_id).unwrap());
    assert_eq!(ledger.state(), GroupDeliveryState::Delivered);
}

#[test]
fn future_epoch_buffer_is_bounded_and_requests_missing_epochs() {
    let mut buffer = pigeon_core::EpochBuffer::new(2, 2 * 1024 * 1024, 2);
    let group_id = pigeon_core::GroupId::from_bytes([8; 32]);
    let first = test_ciphertext(group_id, 6, [1; 16]);
    let duplicate = first.clone();
    let too_far = test_ciphertext(group_id, 8, [2; 16]);

    assert_eq!(
        buffer.push(5, first).unwrap(),
        BufferDisposition::Buffered {
            missing_from: 6,
            missing_to: 6,
        }
    );
    assert_eq!(
        buffer.push(5, duplicate).unwrap(),
        BufferDisposition::Duplicate
    );
    assert_eq!(
        buffer.push(5, too_far).unwrap(),
        BufferDisposition::DroppedFutureGap
    );
    assert_eq!(buffer.drain_epoch(6).len(), 1);
}

fn test_ciphertext(
    group_id: pigeon_core::GroupId,
    epoch: u64,
    message_id: [u8; 16],
) -> GroupCiphertext {
    let wire = pigeon_core::wire_proto::GroupApplicationCiphertext {
        version: pigeon_core::PROTOCOL_VERSION,
        group_id: group_id.as_bytes().to_vec(),
        epoch,
        message_id: message_id.to_vec(),
        ciphertext: vec![0; 32],
    };
    GroupCiphertext::decode(&wire.encode_to_vec()).unwrap()
}
