//! Attachment pointers carried inside MLS between two clients, and the
//! group relay put a member's capability key signs.

mod common;

use common::attachment::{BLOB_RELAY, parsed, photo_pointer, plaintext, seal};
use common::chat::{apply, chatting, envelopes, member};
use common::fixtures::{CreatedGroup, create_anchored_group, create_group_with_members};
use common::welcome::{deposit_welcome, join_from_notice};
use common::{
    COORDINATOR, TestIdentity, TestStore, created_group_id, decode_outbound, event, snapshot,
};
use pigeon_core::{
    AttachmentOpener, ClientCommand, ClientOutput, Error, MemberId, PROTOCOL_VERSION,
    SigningPublicKey, blob_locator, wire_proto,
};
use prost::Message;

fn direct(
    id: &str,
    to: MemberId,
    text: &str,
    attachments: Vec<wire_proto::AttachmentPointer>,
) -> ClientCommand {
    let command = wire_proto::ClientCommand {
        version: PROTOCOL_VERSION,
        command_id: id.into(),
        body: Some(wire_proto::client_command::Body::SendDirectApplication(
            wire_proto::SendDirectApplication {
                recipient_member_id: to.as_bytes().to_vec(),
                application: Some(wire_proto::DirectApplication {
                    application_id: id.into(),
                    body: Some(wire_proto::direct_application::Body::Message(
                        wire_proto::DirectMessage {
                            text: text.into(),
                            reply_snippet: String::new(),
                            sender_timestamp_ms: 1,
                            attachments,
                            link_preview: None,
                        },
                    )),
                }),
                local_only: false,
                sender_contact_card: Vec::new(),
            },
        )),
    };
    ClientCommand::decode(&command.encode_to_vec()).unwrap()
}

fn group_send(
    id: &str,
    group_id: pigeon_core::GroupId,
    body: &[u8],
    attachments: Vec<wire_proto::AttachmentPointer>,
) -> ClientCommand {
    let command = wire_proto::ClientCommand {
        version: PROTOCOL_VERSION,
        command_id: id.into(),
        body: Some(wire_proto::client_command::Body::SendGroupMessage(
            wire_proto::SendGroupMessage {
                group_id: group_id.as_bytes().to_vec(),
                message_id: id.into(),
                body: body.to_vec(),
                reply_to_message_id: String::new(),
                sender_timestamp_ms: 1,
                attachments,
                link_preview: None,
            },
        )),
    };
    ClientCommand::decode(&command.encode_to_vec()).unwrap()
}

fn received_direct(output: &ClientOutput) -> wire_proto::DirectMessage {
    (0..output.events.len())
        .find_map(|index| match event(output, index).body? {
            wire_proto::app_event::Body::DirectApplicationReceived(received) => {
                match received.application?.body? {
                    wire_proto::direct_application::Body::Message(message) => Some(message),
                    _ => None,
                }
            }
            _ => None,
        })
        .expect("a direct message event")
}

fn received_group(output: &ClientOutput) -> Vec<wire_proto::GroupMessageReceived> {
    (0..output.events.len())
        .filter_map(|index| match event(output, index).body? {
            wire_proto::app_event::Body::GroupMessageReceived(received) => Some(received),
            _ => None,
        })
        .collect()
}

#[test]
fn a_direct_message_carries_its_attachments_intact() {
    let (mut alice, mut bob) = chatting();
    let photo = plaintext(5000);
    let (blobs, pointer) = seal(&photo);
    let file = photo_pointer();

    let sent = alice
        .execute(direct(
            "photo",
            member(2),
            "look",
            vec![pointer.clone(), file.clone()],
        ))
        .unwrap();
    let received = apply(&mut bob, "bob-reads", &envelopes(&sent)[0]).unwrap();

    let message = received_direct(&received);
    assert_eq!(message.text, "look");
    assert_eq!(message.attachments, [pointer, file]);
    let opener = AttachmentOpener::new(&parsed(&message.attachments[0]));
    assert_eq!(opener.open_all(&blobs).unwrap(), photo);
}

#[test]
fn a_direct_message_may_be_only_attachments() {
    let (mut alice, mut bob) = chatting();
    let pointer = photo_pointer();
    let sent = alice
        .execute(direct("photo", member(2), "", vec![pointer.clone()]))
        .unwrap();
    let received = apply(&mut bob, "bob-reads", &envelopes(&sent)[0]).unwrap();
    let message = received_direct(&received);
    assert!(message.text.is_empty());
    assert_eq!(message.attachments, [pointer]);
}

#[test]
fn a_group_message_carries_its_attachments_to_every_member() {
    let CreatedGroup {
        mut owner,
        mut bob,
        created,
        ..
    } = create_group_with_members(
        TestStore::default(),
        [11, 12, 13],
        "create",
        "Photo Birds",
        TestIdentity::new(COORDINATOR).root_public(),
        false,
    );
    let group_id = created_group_id(&created);
    let (welcome, released) = deposit_welcome(&mut owner, "deposit");
    join_from_notice(
        &mut bob,
        &TestIdentity::new(12).root_public(),
        "welcome",
        &released,
        &welcome,
    );
    let photo = plaintext(70_000);
    let (blobs, pointer) = seal(&photo);

    let sent = owner
        .execute(group_send("photo", group_id, b"", vec![pointer.clone()]))
        .unwrap();
    let local = received_group(&sent);
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].attachments, std::slice::from_ref(&pointer));
    let ciphertext = decode_outbound(&sent.outbound[0]).payload;
    assert!(
        !ciphertext
            .windows(BLOB_RELAY.len())
            .any(|window| window == BLOB_RELAY.as_bytes()),
        "the pointer travels inside MLS"
    );

    let received = bob
        .execute(ClientCommand::apply_group_message("bob-reads", ciphertext).unwrap())
        .unwrap();
    let received = received_group(&received);
    assert_eq!(received.len(), 1);
    assert!(received[0].body.is_empty());
    assert_eq!(received[0].attachments, [pointer]);
    let opener = AttachmentOpener::new(&parsed(&received[0].attachments[0]));
    assert_eq!(opener.open_all(&blobs).unwrap(), photo);
}

#[test]
fn a_group_message_with_neither_text_nor_attachments_is_refused() {
    let anchored = create_anchored_group();
    let command = wire_proto::ClientCommand {
        version: PROTOCOL_VERSION,
        command_id: "empty".into(),
        body: Some(wire_proto::client_command::Body::SendGroupMessage(
            wire_proto::SendGroupMessage {
                group_id: anchored.group_id.as_bytes().to_vec(),
                message_id: "empty".into(),
                ..Default::default()
            },
        )),
    };
    assert!(matches!(
        ClientCommand::decode(&command.encode_to_vec()),
        Err(Error::MalformedBundle)
    ));
}

#[test]
fn a_group_blob_put_is_signed_by_the_members_capability_key() {
    let anchored = create_anchored_group();
    let (blobs, _) = seal(&plaintext(10));
    let locator = blob_locator(&blobs[0]);

    let authorization = anchored
        .owner
        .sign_group_blob_put(anchored.group_id, locator, 2)
        .unwrap();

    let group = &snapshot(&anchored.owner).groups[0];
    let capability_key = SigningPublicKey::from_bytes(&group.capability_public_key).unwrap();
    assert_eq!(authorization.coordination_id, anchored.coordination_id);
    assert_eq!(authorization.capability_id.as_slice(), group.capability_id);
    let mut transcript = b"pigeon/blob-put/v1".to_vec();
    transcript.extend_from_slice(&anchored.coordination_id);
    transcript.extend_from_slice(&group.capability_id);
    transcript.extend_from_slice(&locator);
    transcript.extend_from_slice(&2_u32.to_be_bytes());
    capability_key
        .verify(&transcript, &authorization.signature)
        .unwrap();

    let mut other_readers = transcript.clone();
    *other_readers.last_mut().unwrap() = 3;
    assert!(
        capability_key
            .verify(&other_readers, &authorization.signature)
            .is_err()
    );
}

#[test]
fn a_group_blob_put_names_between_one_and_a_full_group_of_readers() {
    let anchored = create_anchored_group();
    let locator = [7; 32];
    for readers in [0, 129] {
        assert!(matches!(
            anchored
                .owner
                .sign_group_blob_put(anchored.group_id, locator, readers),
            Err(Error::ResourceLimit("blob readers"))
        ));
    }
    assert!(
        anchored
            .owner
            .sign_group_blob_put(anchored.group_id, locator, 128)
            .is_ok()
    );
    assert!(matches!(
        anchored
            .owner
            .sign_group_blob_put(pigeon_core::GroupId::from_bytes([1; 32]), locator, 1),
        Err(Error::InvalidKey)
    ));
}
