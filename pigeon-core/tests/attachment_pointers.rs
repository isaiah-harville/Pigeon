//! Attachment pointer validation where pointers enter the core: host
//! commands. Each rule in docs/design/attachments.md is refused on its own.

mod common;

use common::attachment::{photo_pointer, plaintext, seal};
use pigeon_core::{
    AttachmentPointer, CHUNK_BYTES, ClientCommand, Error, MAX_ATTACHMENT_BYTES,
    MAX_ATTACHMENTS_PER_MESSAGE, MAX_THUMBNAIL_BYTES, PROTOCOL_VERSION, wire_proto,
};
use prost::Message;

const MAX_RELAY_URL: usize = 2 * 1024;

fn group_send(
    body: &[u8],
    attachments: Vec<wire_proto::AttachmentPointer>,
) -> Result<ClientCommand, Error> {
    let command = wire_proto::ClientCommand {
        version: PROTOCOL_VERSION,
        command_id: "send".into(),
        body: Some(wire_proto::client_command::Body::SendGroupMessage(
            wire_proto::SendGroupMessage {
                group_id: vec![9; 32],
                message_id: "send".into(),
                body: body.to_vec(),
                reply_to_message_id: String::new(),
                sender_timestamp_ms: 1,
                attachments,
                link_preview: None,
            },
        )),
    };
    ClientCommand::decode(&command.encode_to_vec())
}

fn direct_send(
    text: &str,
    attachments: Vec<wire_proto::AttachmentPointer>,
) -> Result<ClientCommand, Error> {
    let command = wire_proto::ClientCommand {
        version: PROTOCOL_VERSION,
        command_id: "direct".into(),
        body: Some(wire_proto::client_command::Body::SendDirectApplication(
            wire_proto::SendDirectApplication {
                recipient_member_id: vec![7; 48],
                application: Some(wire_proto::DirectApplication {
                    application_id: "direct".into(),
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
    ClientCommand::decode(&command.encode_to_vec())
}

/// Every pointer `edit` makes is refused by both send commands and by
/// `AttachmentPointer::from_proto`.
fn refused(rule: &str, edit: impl Fn(&mut wire_proto::AttachmentPointer)) {
    let mut pointer = photo_pointer();
    edit(&mut pointer);
    assert!(
        AttachmentPointer::from_proto(&pointer).is_err(),
        "pointer accepted: {rule}"
    );
    assert!(
        group_send(b"", vec![pointer.clone()]).is_err(),
        "group send accepted: {rule}"
    );
    assert!(
        direct_send("hi", vec![pointer]).is_err(),
        "direct send accepted: {rule}"
    );
}

#[test]
fn a_valid_pointer_is_accepted_and_round_trips() {
    let pointer = photo_pointer();
    let parsed = AttachmentPointer::from_proto(&pointer).unwrap();
    assert_eq!(parsed.to_proto(), pointer);
    assert_eq!(parsed.file_name(), Some("photo.jpg"));
    assert_eq!(parsed.media_type(), "image/jpeg");
    assert!(group_send(b"look", vec![pointer.clone()]).is_ok());
    assert!(direct_send("look", vec![pointer]).is_ok());
}

#[test]
fn local_relays_and_unnamed_files_are_accepted() {
    let mut pointer = photo_pointer();
    pointer.relay_url = "ws://127.0.0.1:8080".into();
    pointer.file_name.clear();
    pointer.thumbnail = vec![1; MAX_THUMBNAIL_BYTES];
    let parsed = AttachmentPointer::from_proto(&pointer).unwrap();
    assert_eq!(parsed.file_name(), None);
}

#[test]
fn each_pointer_rule_is_enforced() {
    refused("empty relay url", |p| p.relay_url.clear());
    refused("https relay url", |p| {
        p.relay_url = "https://relay.example".into()
    });
    refused("relay url without a host", |p| {
        p.relay_url = "wss://".into()
    });
    refused("oversized relay url", |p| {
        p.relay_url = format!("wss://{}", "a".repeat(MAX_RELAY_URL))
    });
    refused("no locators", |p| p.chunk_locators.clear());
    refused("short locator", |p| p.chunk_locators[0].truncate(31));
    refused("more locators than the size implies", |p| {
        p.chunk_locators.push(vec![0; 32])
    });
    refused("fewer locators than the size implies", |p| {
        p.size = CHUNK_BYTES as u64 + 1
    });
    refused("101 locators", |p| {
        p.size = MAX_ATTACHMENT_BYTES + 1;
        p.chunk_locators = vec![vec![0; 32]; 101];
    });
    refused("short key", |p| p.key.truncate(31));
    refused("long key", |p| p.key.push(0));
    refused("empty media type", |p| p.media_type.clear());
    refused("media type without a slash", |p| {
        p.media_type = "jpeg".into()
    });
    refused("media type with two slashes", |p| {
        p.media_type = "image/jpeg/x".into()
    });
    refused("media type with a control byte", |p| {
        p.media_type = "image/\tjpeg".into()
    });
    refused("non-ASCII media type", |p| {
        p.media_type = "image/jpég".into()
    });
    refused("128-byte media type", |p| {
        p.media_type = format!("image/{}", "a".repeat(122))
    });
    refused("file name with a slash", |p| {
        p.file_name = "../photo.jpg".into()
    });
    refused("file name with a backslash", |p| {
        p.file_name = "dir\\photo.jpg".into()
    });
    refused("file name with NUL", |p| p.file_name = "photo\0.jpg".into());
    refused("file name with a newline", |p| {
        p.file_name = "photo\n.jpg".into()
    });
    refused("256-byte file name", |p| p.file_name = "a".repeat(256));
    refused("oversized thumbnail", |p| {
        p.thumbnail = vec![0; MAX_THUMBNAIL_BYTES + 1]
    });
}

#[test]
fn a_full_size_attachment_is_accepted_and_one_byte_more_is_not() {
    let mut pointer = photo_pointer();
    pointer.size = MAX_ATTACHMENT_BYTES;
    pointer.chunk_locators = vec![vec![0; 32]; 100];
    assert!(AttachmentPointer::from_proto(&pointer).is_ok());
    pointer.size += 1;
    assert!(AttachmentPointer::from_proto(&pointer).is_err());
}

#[test]
fn a_message_carries_at_most_ten_attachments() {
    let ten = vec![photo_pointer(); MAX_ATTACHMENTS_PER_MESSAGE];
    assert!(group_send(b"", ten.clone()).is_ok());
    assert!(direct_send("", ten.clone()).is_ok());
    let mut eleven = ten;
    eleven.push(photo_pointer());
    assert!(matches!(
        group_send(b"", eleven.clone()),
        Err(Error::ResourceLimit("attachments per message"))
    ));
    assert!(matches!(
        direct_send("", eleven),
        Err(Error::ResourceLimit("attachments per message"))
    ));
}

#[test]
fn a_message_carries_at_most_64_kib_of_pointers() {
    let mut big = photo_pointer();
    big.thumbnail = vec![0; MAX_THUMBNAIL_BYTES];
    let three = vec![big.clone(); 3];
    assert!(group_send(b"", three).is_ok());
    let four = vec![big; 4];
    assert!(matches!(
        group_send(b"", four.clone()),
        Err(Error::ResourceLimit("attachment pointer bytes"))
    ));
    assert!(matches!(
        direct_send("", four),
        Err(Error::ResourceLimit("attachment pointer bytes"))
    ));
}

#[test]
fn text_may_be_empty_only_with_an_attachment() {
    assert!(group_send(b"", vec![photo_pointer()]).is_ok());
    assert!(direct_send("", vec![photo_pointer()]).is_ok());
    assert!(matches!(
        group_send(b"", Vec::new()),
        Err(Error::MalformedBundle)
    ));
    assert!(matches!(
        direct_send("", Vec::new()),
        Err(Error::MalformedBundle)
    ));
}

#[test]
fn an_empty_attachment_is_one_padded_chunk() {
    let (blobs, pointer) = seal(&plaintext(0));
    assert_eq!(blobs.len(), 1);
    assert_eq!(pointer.chunk_locators.len(), 1);
    assert!(AttachmentPointer::from_proto(&pointer).is_ok());
}
