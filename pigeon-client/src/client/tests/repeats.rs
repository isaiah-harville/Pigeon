// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

/// Sends Bob a text under an application id Alice chose, as a modified client
/// could.
fn send_as(alice: &mut Client, bob: &mut Client, application_id: &str, attempt: u8) {
    let recipient = alice.resolve("Bob").unwrap().member().unwrap();
    alice
        .execute_proto(
            format!("attempt-{attempt}"),
            proto::client_command::Body::SendDirectApplication(proto::SendDirectApplication {
                recipient_member_id: recipient.as_bytes().to_vec(),
                application: Some(proto::DirectApplication {
                    application_id: application_id.into(),
                    body: Some(proto::direct_application::Body::Message(
                        proto::DirectMessage {
                            text: "same id".into(),
                            ..Default::default()
                        },
                    )),
                }),
                ..Default::default()
            }),
        )
        .unwrap();
    for deposit in alice.pending_deposits().unwrap() {
        assert_eq!(
            bob.receive(&decode(&deposit)).disposition(),
            Disposition::Consumed
        );
        alice
            .execute_proto(
                format!("deposited-{attempt}"),
                proto::client_command::Body::AcknowledgeEffects(proto::AcknowledgeEffects {
                    outbound_item_ids: vec![deposit.item_id],
                    event_ids: Vec::new(),
                }),
            )
            .unwrap();
    }
}

#[test]
fn a_message_sent_again_under_the_same_id_does_not_hold_back_later_events() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    send_as(&mut alice, &mut bob, "chosen-id", 1);
    let first = bob.next_event().unwrap().unwrap();
    bob.ack(&first.id).unwrap();

    send_as(&mut alice, &mut bob, "chosen-id", 2);
    send_unread(&mut alice, &mut bob, "after");

    let next = bob.next_event().unwrap().unwrap();
    assert_eq!(message(&next.body), Some(("Alice", "after", false)));
    bob.ack(&next.id).unwrap();
    assert_eq!(bob.next_event().unwrap(), None);

    drop(bob);
    let mut bob = reopen(b_dir.path());
    send_as(&mut alice, &mut bob, "chosen-id", 3);
    let again = bob.next_event().unwrap().unwrap();
    assert_eq!(again.id, first.id, "hosts deduplicate a repeat by its id");
    bob.ack(&again.id).unwrap();
    assert_eq!(bob.next_event().unwrap(), None);
}
