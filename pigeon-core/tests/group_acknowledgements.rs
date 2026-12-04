mod common;

use common::fixtures::{
    CreatedGroup, ThreeMemberGroup, create_group_with_members, group_text, three_member_group,
};
use common::{
    COORDINATOR, TestIdentity, TestStore, created_group_id, decode_outbound, event, outbound,
};
use pigeon_core::{ClientCommand, ClientOutput, Error, wire_proto};
use prost::Message;

fn delivery_counts(output: &ClientOutput) -> Vec<(u32, u32)> {
    (0..output.events.len())
        .filter_map(|index| match event(output, index).body? {
            wire_proto::app_event::Body::GroupDeliveryChanged(delivery) => {
                Some((delivery.delivered_count, delivery.intended_count))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn relay_and_mesh_copies_emit_one_received_event_and_one_acknowledgement() {
    let CreatedGroup {
        owner: mut owner_client,
        bob: mut bob_client,
        created,
        ..
    } = create_group_with_members(
        TestStore::default(),
        [11, 12, 13],
        "create-mesh",
        "Mesh Birds",
        TestIdentity::new(COORDINATOR).root_public(),
        true,
    );
    let bob_store = bob_client.store().clone();
    let welcome = outbound(&created)
        .into_iter()
        .find(|item| {
            item.kind == wire_proto::OutboundKind::Pairwise as i32
                && item.destination
                    == pigeon_core::mailbox_address(&TestIdentity::new(12).root_public())
        })
        .unwrap();
    let group_id = created_group_id(&created);

    bob_client
        .execute(ClientCommand::apply_pairwise_control("welcome", welcome.payload).unwrap())
        .unwrap();

    let sent = owner_client
        .execute(
            ClientCommand::send_group_text("send-mesh", group_id, b"hello".to_vec(), "").unwrap(),
        )
        .unwrap();
    assert_eq!(sent.outbound.len(), 1, "MLS ciphertext is produced once");
    let ciphertext = decode_outbound(&sent.outbound[0]).payload;
    let mut future_hint =
        wire_proto::GroupApplicationCiphertext::decode(ciphertext.as_slice()).unwrap();
    future_hint.epoch += 1;
    let future = bob_client
        .execute(
            ClientCommand::apply_group_message("future-hint", future_hint.encode_to_vec()).unwrap(),
        )
        .unwrap();
    assert!(future.events.is_empty());
    assert_eq!(future.outbound.len(), 1);
    let fetch = decode_outbound(&future.outbound[0]);
    assert_eq!(
        fetch.kind,
        wire_proto::OutboundKind::GroupCoordinator as i32
    );
    let fetch = wire_proto::GroupEpochFetch::decode(fetch.payload.as_slice()).unwrap();
    assert_eq!(fetch.from_epoch, 2);
    assert_eq!(fetch.through_epoch, 2);
    let relay_command =
        ClientCommand::apply_group_message("relay-copy", ciphertext.clone()).unwrap();
    let generation = bob_client.checkpoint_generation();
    bob_store.set_fail_replace(true);
    assert!(matches!(
        bob_client.execute(relay_command.clone()),
        Err(Error::Persistence(_))
    ));
    assert_eq!(bob_client.checkpoint_generation(), generation);
    bob_store.set_fail_replace(false);
    let relay = bob_client.execute(relay_command).unwrap();
    assert_eq!(relay.events.len(), 1);
    assert!(
        relay.outbound.is_empty(),
        "receipts are queued, not sent per message"
    );
    let flushed = bob_client
        .execute(ClientCommand::flush_group_acknowledgements("bob-flush", None).unwrap())
        .unwrap();
    assert_eq!(
        flushed.outbound.len(),
        1,
        "one batched acknowledgement is produced"
    );
    let acknowledgement = decode_outbound(&flushed.outbound[0]);
    let delivered = owner_client
        .execute(ClientCommand::apply_group_message("bob-ack", acknowledgement.payload).unwrap())
        .unwrap();
    let wire_proto::app_event::Body::GroupDeliveryChanged(delivery) =
        event(&delivered, 0).body.unwrap()
    else {
        panic!("expected GroupDeliveryChanged");
    };
    assert_eq!(
        delivery.state,
        wire_proto::GroupDeliveryState::DeliveredTo as i32
    );
    assert_eq!(delivery.delivered_count, 1);
    assert_eq!(delivery.intended_count, 2);

    let mesh = bob_client
        .execute(ClientCommand::apply_group_message("mesh-copy", ciphertext).unwrap())
        .unwrap();
    assert!(mesh.events.is_empty());
    assert!(mesh.outbound.is_empty());
    let reflushed = bob_client
        .execute(ClientCommand::flush_group_acknowledgements("bob-reflush", None).unwrap())
        .unwrap();
    assert!(
        reflushed.outbound.is_empty(),
        "the duplicate copy queues no receipt"
    );
}

#[test]
fn one_batched_receipt_settles_every_senders_messages_and_bystanders_ignore_it() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        mut carol,
        group_id,
        ..
    } = three_member_group();
    let owner_first = group_text(&mut owner, "owner-first", group_id);
    let owner_second = group_text(&mut owner, "owner-second", group_id);
    let carol_text = group_text(&mut carol, "carol-text", group_id);
    for (index, message) in [owner_first, owner_second, carol_text]
        .into_iter()
        .enumerate()
    {
        let received = bob
            .execute(ClientCommand::apply_group_message(format!("bob-{index}"), message).unwrap())
            .unwrap();
        assert!(received.outbound.is_empty(), "no receipt per message");
    }

    let flushed = bob
        .execute(ClientCommand::flush_group_acknowledgements("bob-flush", Some(group_id)).unwrap())
        .unwrap();
    assert_eq!(
        flushed.outbound.len(),
        1,
        "three receipts share one ciphertext"
    );
    let batch = decode_outbound(&flushed.outbound[0]).payload;

    let owner_delivery = owner
        .execute(ClientCommand::apply_group_message("owner-receipts", batch.clone()).unwrap())
        .unwrap();
    assert_eq!(delivery_counts(&owner_delivery), vec![(1, 2), (1, 2)]);

    let carol_delivery = carol
        .execute(ClientCommand::apply_group_message("carol-receipts", batch).unwrap())
        .unwrap();
    assert_eq!(delivery_counts(&carol_delivery), vec![(1, 2)]);

    let generation = bob.checkpoint_generation();
    let idle = bob
        .execute(ClientCommand::flush_group_acknowledgements("bob-idle", None).unwrap())
        .unwrap();
    assert!(idle.outbound.is_empty(), "flushed receipts are not resent");
    assert_eq!(
        bob.checkpoint_generation(),
        generation,
        "an idle flush commits nothing"
    );
}

#[test]
fn a_full_receipt_batch_flushes_without_waiting_for_the_host() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let mut automatic = Vec::new();
    for index in 0..pigeon_core::MAX_GROUP_ACKNOWLEDGEMENT_BATCH {
        let message = group_text(&mut owner, &format!("burst-{index}"), group_id);
        let received = bob
            .execute(
                ClientCommand::apply_group_message(format!("bob-burst-{index}"), message).unwrap(),
            )
            .unwrap();
        automatic.extend(received.outbound);
    }
    assert_eq!(automatic.len(), 1, "the full batch is flushed exactly once");
    let batch = decode_outbound(&automatic[0]).payload;
    let delivered = owner
        .execute(ClientCommand::apply_group_message("owner-burst-receipts", batch).unwrap())
        .unwrap();
    assert_eq!(
        delivery_counts(&delivered).len(),
        pigeon_core::MAX_GROUP_ACKNOWLEDGEMENT_BATCH
    );
}

#[test]
fn acknowledgement_batches_are_bounded() {
    use pigeon_core::{AcknowledgedMessage, GroupApplication, GroupMessageId};
    assert!(GroupApplication::acknowledgements(Vec::new()).is_err());
    let one = AcknowledgedMessage {
        original_sender: common::public_key(1),
        message_id: GroupMessageId::from_bytes([2; 16]),
    };
    assert!(
        GroupApplication::acknowledgements(vec![one; pigeon_core::MAX_GROUP_ACKNOWLEDGEMENT_BATCH])
            .is_ok()
    );
    assert!(
        GroupApplication::acknowledgements(vec![
            one;
            pigeon_core::MAX_GROUP_ACKNOWLEDGEMENT_BATCH + 1
        ])
        .is_err()
    );
}
