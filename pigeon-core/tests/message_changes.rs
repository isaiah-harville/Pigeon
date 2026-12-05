// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Edits, deletes for everyone, read receipts, and typing in groups and 1:1
//! chats (ADR 0012).

mod common;

use common::chat::{self, Client, apply, chatting, envelopes, member, register};
use common::fixtures::{ThreeMemberGroup, group_text, three_member_group};
use common::{TestClient, TestIdentity, TestStore, checkpoint, decode_outbound, event};
use pigeon_core::{
    ClientCommand, ClientOutput, DELETE_WINDOW_MS, EDIT_WINDOW_MS, Error, GroupId,
    MAX_DIRECT_MESSAGE_BYTES, MAX_GROUP_APPLICATION_BYTES, MAX_READ_RECEIPT_IDS, MemberId,
    MessageChange, MessageChangeRefusal, OriginalMessage, PROTOCOL_VERSION, check_message_change,
    wire_proto,
};
use prost::Message;
use wire_proto::OutboundDelivery;
use wire_proto::app_event::Body as Event;
use wire_proto::direct_application::Body as Direct;

const OWNER: u8 = 21;
const BOB: u8 = 22;
const CAROL: u8 = 23;

fn identity(seed: u8) -> Vec<u8> {
    TestIdentity::new(seed).root_public().to_vec()
}

fn message_id(ciphertext: &[u8]) -> String {
    let outer = wire_proto::GroupApplicationCiphertext::decode(ciphertext).unwrap();
    outer
        .message_id
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Sends a text and returns its id and ciphertext.
fn text(client: &mut TestClient<TestStore>, id: &str, group_id: GroupId) -> (String, Vec<u8>) {
    let ciphertext = group_text(client, id, group_id);
    (message_id(&ciphertext), ciphertext)
}

/// Runs `command` and returns its one outbound item, checking it queues no event.
fn sent_change(
    client: &mut TestClient<TestStore>,
    command: ClientCommand,
) -> wire_proto::OutboundItem {
    let output = client.execute(command).unwrap();
    assert!(output.events.is_empty(), "a change has no local event");
    assert_eq!(output.outbound.len(), 1);
    let item = decode_outbound(&output.outbound[0]);
    assert_eq!(item.kind, wire_proto::OutboundKind::GroupMessage as i32);
    item
}

fn receive(client: &mut TestClient<TestStore>, id: &str, ciphertext: Vec<u8>) -> ClientOutput {
    client
        .execute(ClientCommand::apply_group_message(id, ciphertext).unwrap())
        .unwrap()
}

fn only_event(output: &ClientOutput) -> Event {
    assert_eq!(output.events.len(), 1);
    event(output, 0).body.unwrap()
}

fn flush_is_empty(client: &mut TestClient<TestStore>, id: &str) -> bool {
    client
        .execute(ClientCommand::flush_group_acknowledgements(id, None).unwrap())
        .unwrap()
        .outbound
        .is_empty()
}

#[test]
fn a_group_edit_and_deletion_arrive_naming_the_authenticated_sender() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let (original, ciphertext) = text(&mut owner, "original", group_id);
    receive(&mut bob, "bob-original", ciphertext);
    assert!(!flush_is_empty(&mut bob, "bob-ack-original"));

    let edit = sent_change(
        &mut owner,
        ClientCommand::send_group_edit("edit", group_id, &original, b"fixed".to_vec(), 2).unwrap(),
    );
    assert_eq!(edit.delivery, OutboundDelivery::Quiet as i32);
    let Event::GroupMessageEdited(edited) =
        only_event(&receive(&mut bob, "bob-edit", edit.payload))
    else {
        panic!("expected GroupMessageEdited");
    };
    assert_eq!(edited.group_id, group_id.as_bytes());
    assert_eq!(edited.sender_identity, identity(OWNER));
    assert_eq!(edited.target_message_id, original);
    assert_eq!(edited.body, b"fixed");
    assert_ne!(edited.message_id, original);

    let deletion = sent_change(
        &mut owner,
        ClientCommand::send_group_deletion("delete", group_id, &original, 3).unwrap(),
    );
    assert_eq!(deletion.delivery, OutboundDelivery::Quiet as i32);
    let Event::GroupMessageDeleted(deleted) =
        only_event(&receive(&mut bob, "bob-delete", deletion.payload))
    else {
        panic!("expected GroupMessageDeleted");
    };
    assert_eq!(deleted.sender_identity, identity(OWNER));
    assert_eq!(deleted.target_message_id, original);
    assert!(
        flush_is_empty(&mut bob, "bob-ack-changes"),
        "an edit or deletion queues no delivery receipt"
    );
}

#[test]
fn a_forged_edit_names_its_real_sender_so_the_check_refuses_it() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        mut carol,
        group_id,
        ..
    } = three_member_group();
    let (original, ciphertext) = text(&mut owner, "original", group_id);
    receive(&mut carol, "carol-original", ciphertext.clone());
    receive(&mut bob, "bob-original", ciphertext);

    let forged = sent_change(
        &mut bob,
        ClientCommand::send_group_edit("forged", group_id, &original, b"owned".to_vec(), 2)
            .unwrap(),
    );
    let Event::GroupMessageEdited(edited) =
        only_event(&receive(&mut carol, "carol-forged", forged.payload))
    else {
        panic!("expected GroupMessageEdited");
    };
    assert_eq!(edited.sender_identity, identity(BOB));
    let held = OriginalMessage {
        sender: &identity(OWNER),
        received_at_ms: 1_000,
        deleted: false,
        has_attachments: false,
    };
    let change = MessageChange::Edit { empty_text: false };
    assert_eq!(
        check_message_change(change, held, &edited.sender_identity, 1_001),
        Err(MessageChangeRefusal::NotOriginalSender)
    );
    assert_eq!(
        check_message_change(change, held, &identity(OWNER), 1_001),
        Ok(())
    );
}

#[test]
fn read_receipts_reach_only_the_original_senders_device() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        mut carol,
        group_id,
        ..
    } = three_member_group();
    let (owners, from_owner) = text(&mut owner, "owner-text", group_id);
    let (carols, from_carol) = text(&mut carol, "carol-text", group_id);
    receive(&mut bob, "bob-owner", from_owner);
    receive(&mut bob, "bob-carol", from_carol);
    let owner_key = TestIdentity::new(OWNER).root_public();
    let carol_key = TestIdentity::new(CAROL).root_public();

    let both = sent_change(
        &mut bob,
        ClientCommand::send_group_read_receipts(
            "read-both",
            group_id,
            vec![(owner_key, owners.clone()), (carol_key, carols.clone())],
        )
        .unwrap(),
    );
    assert_eq!(both.delivery, OutboundDelivery::Quiet as i32);
    for (client, label, mine) in [
        (&mut owner, "owner", &owners),
        (&mut carol, "carol", &carols),
    ] {
        let Event::GroupMessagesRead(read) = only_event(&receive(
            client,
            &format!("{label}-read"),
            both.payload.clone(),
        )) else {
            panic!("expected GroupMessagesRead");
        };
        assert_eq!(read.reader_identity, identity(BOB));
        assert_eq!(read.message_ids, std::slice::from_ref(mine));
        assert!(flush_is_empty(client, &format!("{label}-flush")));
    }

    let owners_only = sent_change(
        &mut bob,
        ClientCommand::send_group_read_receipts("read-owner", group_id, vec![(owner_key, owners)])
            .unwrap(),
    );
    let ignored = receive(&mut carol, "carol-not-hers", owners_only.payload);
    assert!(ignored.events.is_empty() && ignored.outbound.is_empty());
}

#[test]
fn typing_is_live_while_changes_are_quiet_and_texts_unchanged() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let sent = owner
        .execute(ClientCommand::send_group_text("plain", group_id, b"hi".to_vec(), "").unwrap())
        .unwrap();
    let plain = common::outbound_of(&sent, wire_proto::OutboundKind::GroupMessage);
    assert_eq!(plain.delivery, OutboundDelivery::Unspecified as i32);

    for (id, typing) in [("typing", true), ("stopped", false)] {
        let item = sent_change(
            &mut owner,
            ClientCommand::send_group_typing(id, group_id, typing).unwrap(),
        );
        assert_eq!(item.delivery, OutboundDelivery::Live as i32);
        let Event::GroupTypingChanged(changed) =
            only_event(&receive(&mut bob, &format!("bob-{id}"), item.payload))
        else {
            panic!("expected GroupTypingChanged");
        };
        assert_eq!(changed.sender_identity, identity(OWNER));
        assert_eq!(changed.typing, typing);
    }
    assert!(flush_is_empty(&mut bob, "bob-typing-flush"));
}

fn direct(id: &str, to: MemberId, body: Direct) -> Result<ClientCommand, Error> {
    let command = wire_proto::ClientCommand {
        version: PROTOCOL_VERSION,
        command_id: id.to_owned(),
        body: Some(wire_proto::client_command::Body::SendDirectApplication(
            wire_proto::SendDirectApplication {
                recipient_member_id: to.as_bytes().to_vec(),
                application: Some(wire_proto::DirectApplication {
                    application_id: id.to_owned(),
                    body: Some(body),
                }),
                local_only: false,
                sender_contact_card: Vec::new(),
            },
        )),
    };
    ClientCommand::decode(&command.encode_to_vec())
}

/// Sends `body` from `from` and returns what `to` received and the delivery
/// class of the one envelope that carried it.
fn direct_round_trip(
    from: &mut Client,
    to: (&mut Client, MemberId),
    id: &str,
    body: Direct,
) -> (Direct, i32) {
    let (to, recipient) = to;
    let sent = from.execute(direct(id, recipient, body).unwrap()).unwrap();
    assert_eq!(sent.outbound.len(), 1);
    let item = decode_outbound(&sent.outbound[0]);
    let received = apply(to, &format!("{id}-in"), &envelopes(&sent)[0]).unwrap();
    let Event::DirectApplicationReceived(received) = only_event(&received) else {
        panic!("expected DirectApplicationReceived");
    };
    (received.application.unwrap().body.unwrap(), item.delivery)
}

#[test]
fn direct_edits_deletes_receipts_and_typing_round_trip_with_their_delivery_class() {
    let (mut alice, mut bob) = chatting();
    let original = chat::text(&mut alice, "a-original", member(2), "helo");
    apply(&mut bob, "b-original", &envelopes(&original)[0]).unwrap();
    assert_eq!(
        decode_outbound(&original.outbound[0]).delivery,
        OutboundDelivery::Unspecified as i32
    );

    let edit = Direct::Edit(wire_proto::DirectEdit {
        message_id: "a-original".into(),
        text: "hello".into(),
    });
    let deletion = Direct::Deletion(wire_proto::DirectDeletion {
        message_id: "a-original".into(),
    });
    let typing = Direct::Typing(wire_proto::DirectTyping { typing: true });
    for (id, body, delivery) in [
        ("a-edit", edit, OutboundDelivery::Quiet),
        ("a-delete", deletion, OutboundDelivery::Quiet),
        ("a-typing", typing, OutboundDelivery::Live),
    ] {
        let (received, class) =
            direct_round_trip(&mut alice, (&mut bob, member(2)), id, body.clone());
        assert_eq!(received, body);
        assert_eq!(class, delivery as i32, "{id}");
    }

    let read = Direct::ReadReceipt(wire_proto::DirectReadReceipt {
        message_ids: vec!["a-original".into()],
    });
    let (received, class) =
        direct_round_trip(&mut bob, (&mut alice, member(1)), "b-read", read.clone());
    assert_eq!(received, read);
    assert_eq!(class, OutboundDelivery::Quiet as i32);
}

fn typing() -> Direct {
    Direct::Typing(wire_proto::DirectTyping { typing: true })
}

#[test]
fn typing_never_waits_for_a_chat_or_reaches_a_request_or_a_blocked_member() {
    let mut alice = chat::client(1);
    let mut bob = chat::client(2);
    let key_package = envelopes(&register(
        &mut alice,
        "alice-adds-bob",
        chat::card(&bob, "Bob"),
        wire_proto::PairwiseRelationship::Contact,
    ));
    let before = checkpoint(&alice);
    assert!(matches!(
        alice.execute(direct("no-chat", member(2), typing()).unwrap()),
        Err(Error::InvalidKey)
    ));
    assert_eq!(checkpoint(&alice), before, "typing is never queued");
    let deletion = Direct::Deletion(wire_proto::DirectDeletion {
        message_id: "earlier".into(),
    });
    let queued = alice.execute(direct("queued", member(2), deletion).unwrap());
    assert!(envelopes(&queued.unwrap()).is_empty(), "a deletion waits");
    let welcome = chat::pump(&mut bob, "bob-in", &key_package);
    let opened = apply(&mut alice, "alice-in", &welcome[0]).unwrap();
    let released: Vec<_> = opened.outbound.iter().map(decode_outbound).collect();
    assert_eq!(released.len(), 1);
    assert_eq!(released[0].delivery, OutboundDelivery::Quiet as i32);

    let mut requester = chat::client(3);
    let mut asked = chat::client(4);
    let key_package = envelopes(&register(
        &mut requester,
        "requester-adds",
        chat::card(&asked, "Asked"),
        wire_proto::PairwiseRelationship::OutgoingRequest,
    ));
    let welcome = chat::pump(&mut asked, "asked-in", &key_package);
    chat::pump(&mut requester, "requester-in", &welcome);
    assert!(chat::contact(&asked, member(3)).established);
    assert!(chat::contact(&requester, member(4)).established);
    for (client, to) in [(&mut asked, member(3)), (&mut requester, member(4))] {
        assert!(matches!(
            client.execute(direct("to-request", to, typing()).unwrap()),
            Err(Error::InvalidSignature)
        ));
    }

    let (mut alice, _bob) = chatting();
    alice
        .execute(ClientCommand::block_pairwise_contact("block", member(2)).unwrap())
        .unwrap();
    assert!(matches!(
        alice.execute(direct("to-blocked", member(2), typing()).unwrap()),
        Err(Error::InvalidKey)
    ));
}

#[test]
fn validation_refuses_too_many_receipt_ids_and_an_oversized_edit() {
    let ids = |count: usize| (0..count).map(|i| format!("m{i}")).collect::<Vec<_>>();
    let receipt = |count| {
        Direct::ReadReceipt(wire_proto::DirectReadReceipt {
            message_ids: ids(count),
        })
    };
    assert!(direct("read", member(2), receipt(MAX_READ_RECEIPT_IDS)).is_ok());
    assert!(matches!(
        direct("read", member(2), receipt(MAX_READ_RECEIPT_IDS + 1)),
        Err(Error::ResourceLimit(_))
    ));
    assert!(direct("read", member(2), receipt(0)).is_err());
    let edit = |len| {
        Direct::Edit(wire_proto::DirectEdit {
            message_id: "m".into(),
            text: "x".repeat(len),
        })
    };
    assert!(direct("edit", member(2), edit(0)).is_ok(), "may be empty");
    assert!(direct("edit", member(2), edit(MAX_DIRECT_MESSAGE_BYTES)).is_ok());
    assert!(matches!(
        direct("edit", member(2), edit(MAX_DIRECT_MESSAGE_BYTES + 1)),
        Err(Error::ResourceLimit(_))
    ));

    let group_id = GroupId::from_bytes([7; 32]);
    let target = "00".repeat(16);
    let reader = (TestIdentity::new(OWNER).root_public(), target.clone());
    assert!(
        ClientCommand::send_group_read_receipts("r", group_id, vec![reader.clone(); 128]).is_ok()
    );
    assert!(matches!(
        ClientCommand::send_group_read_receipts("r", group_id, vec![reader; 129]),
        Err(Error::ResourceLimit(_))
    ));
    assert!(ClientCommand::send_group_read_receipts("r", group_id, Vec::new()).is_err());
    let big = vec![b'x'; MAX_GROUP_APPLICATION_BYTES + 1];
    assert!(matches!(
        ClientCommand::send_group_edit("e", group_id, &target, big, 1),
        Err(Error::ResourceLimit(_))
    ));
    assert!(ClientCommand::send_group_edit("e", group_id, &target, Vec::new(), 1).is_ok());
    assert!(ClientCommand::send_group_edit("e", group_id, "not-an-id", b"x".to_vec(), 1).is_err());
}

const SENDER: &[u8] = b"sender";
const RECEIVED: u64 = 1_000_000;

fn original(deleted: bool, has_attachments: bool) -> OriginalMessage<'static> {
    OriginalMessage {
        sender: SENDER,
        received_at_ms: RECEIVED,
        deleted,
        has_attachments,
    }
}

const EDIT: MessageChange = MessageChange::Edit { empty_text: false };

#[test]
fn an_edit_is_allowed_through_the_fifteenth_minute_and_refused_after() {
    let at = |now| check_message_change(EDIT, original(false, false), SENDER, now);
    assert_eq!(EDIT_WINDOW_MS, 15 * 60 * 1000);
    assert_eq!(at(RECEIVED), Ok(()));
    assert_eq!(at(RECEIVED + EDIT_WINDOW_MS), Ok(()));
    assert_eq!(
        at(RECEIVED + EDIT_WINDOW_MS + 1),
        Err(MessageChangeRefusal::WindowClosed)
    );
    assert_eq!(
        at(RECEIVED - 1),
        Ok(()),
        "a clock that went back is not late"
    );
}

#[test]
fn a_delete_is_allowed_through_the_twenty_fourth_hour_and_refused_after() {
    let at = |now| check_message_change(MessageChange::Delete, original(false, false), SENDER, now);
    assert_eq!(DELETE_WINDOW_MS, 24 * 60 * 60 * 1000);
    assert_eq!(at(RECEIVED + EDIT_WINDOW_MS + 1), Ok(()));
    assert_eq!(at(RECEIVED + DELETE_WINDOW_MS), Ok(()));
    assert_eq!(
        at(RECEIVED + DELETE_WINDOW_MS + 1),
        Err(MessageChangeRefusal::WindowClosed)
    );
}

#[test]
fn only_the_original_sender_may_change_a_message_that_still_exists() {
    for change in [EDIT, MessageChange::Delete] {
        assert_eq!(
            check_message_change(change, original(false, false), b"someone else", RECEIVED),
            Err(MessageChangeRefusal::NotOriginalSender)
        );
        assert_eq!(
            check_message_change(change, original(true, false), SENDER, RECEIVED),
            Err(MessageChangeRefusal::AlreadyDeleted)
        );
    }
}

#[test]
fn an_edit_may_empty_the_text_only_of_a_message_with_attachments() {
    let empty = MessageChange::Edit { empty_text: true };
    assert_eq!(
        check_message_change(empty, original(false, false), SENDER, RECEIVED),
        Err(MessageChangeRefusal::EmptyText)
    );
    assert_eq!(
        check_message_change(empty, original(false, true), SENDER, RECEIVED),
        Ok(())
    );
}
