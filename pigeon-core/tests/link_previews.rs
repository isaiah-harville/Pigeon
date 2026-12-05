// SPDX-License-Identifier: MPL-2.0

//! Link previews ride inside the encrypted message, as the sender built them
//! (ADR 0011). The core carries them and bounds them; it never fetches.

mod common;

use common::attachment::photo_pointer;
use common::chat::{self, apply, chatting, envelopes, member};
use common::fixtures::{ThreeMemberGroup, three_member_group};
use common::{decode_outbound, event};
use pigeon_core::{ClientCommand, ClientOutput, Error, GroupId, PROTOCOL_VERSION, wire_proto};
use prost::Message;

const TEXT: &str = "the docs are at https://pigeon.example/docs, have a look";

fn preview() -> wire_proto::LinkPreview {
    wire_proto::LinkPreview {
        url: "https://pigeon.example/docs".into(),
        title: "Pigeon docs".into(),
        site_name: "Pigeon".into(),
        description: "How Pigeon keeps messages private.".into(),
        image_attachment_index: None,
    }
}

fn command(id: &str, body: wire_proto::client_command::Body) -> Result<ClientCommand, Error> {
    ClientCommand::decode(
        &wire_proto::ClientCommand {
            version: PROTOCOL_VERSION,
            command_id: id.into(),
            body: Some(body),
        }
        .encode_to_vec(),
    )
}

fn direct_text(
    id: &str,
    text: &str,
    preview: wire_proto::LinkPreview,
    attachments: Vec<wire_proto::AttachmentPointer>,
) -> Result<ClientCommand, Error> {
    command(
        id,
        wire_proto::client_command::Body::SendDirectApplication(
            wire_proto::SendDirectApplication {
                recipient_member_id: member(2).as_bytes().to_vec(),
                application: Some(wire_proto::DirectApplication {
                    application_id: id.into(),
                    body: Some(wire_proto::direct_application::Body::Message(
                        wire_proto::DirectMessage {
                            text: text.into(),
                            reply_snippet: String::new(),
                            sender_timestamp_ms: 1,
                            attachments,
                            link_preview: Some(preview),
                        },
                    )),
                }),
                local_only: false,
                sender_contact_card: Vec::new(),
            },
        ),
    )
}

fn group_text(
    id: &str,
    group_id: GroupId,
    text: &str,
    preview: wire_proto::LinkPreview,
    attachments: Vec<wire_proto::AttachmentPointer>,
) -> Result<ClientCommand, Error> {
    command(
        id,
        wire_proto::client_command::Body::SendGroupMessage(wire_proto::SendGroupMessage {
            group_id: group_id.as_bytes().to_vec(),
            message_id: id.into(),
            body: text.as_bytes().to_vec(),
            reply_to_message_id: String::new(),
            sender_timestamp_ms: 1,
            attachments,
            link_preview: Some(preview),
        }),
    )
}

fn received_direct_preview(output: &ClientOutput) -> Option<wire_proto::LinkPreview> {
    output.events.iter().find_map(|event| {
        let event = wire_proto::AppEvent::decode(event.encode().as_slice()).unwrap();
        let Some(wire_proto::app_event::Body::DirectApplicationReceived(received)) = event.body
        else {
            return None;
        };
        match received.application?.body? {
            wire_proto::direct_application::Body::Message(message) => message.link_preview,
            _ => None,
        }
    })
}

fn group_message_events(output: &ClientOutput) -> Vec<wire_proto::GroupMessageReceived> {
    (0..output.events.len())
        .filter_map(|index| match event(output, index).body? {
            wire_proto::app_event::Body::GroupMessageReceived(received) => Some(received),
            _ => None,
        })
        .collect()
}

#[test]
fn a_direct_message_delivers_the_senders_preview_unchanged() {
    let (mut alice, mut bob) = chatting();
    let sent = alice
        .execute(direct_text("link", TEXT, preview(), Vec::new()).unwrap())
        .unwrap();
    let received = apply(&mut bob, "bob-reads", &envelopes(&sent)[0]).unwrap();
    assert_eq!(chat::received_texts(&received), [TEXT]);
    assert_eq!(received_direct_preview(&received), Some(preview()));
}

#[test]
fn a_group_message_delivers_the_senders_preview_to_sender_and_members() {
    let ThreeMemberGroup {
        mut owner,
        mut bob,
        group_id,
        ..
    } = three_member_group();
    let sent = owner
        .execute(group_text("link", group_id, TEXT, preview(), Vec::new()).unwrap())
        .unwrap();
    let local = group_message_events(&sent);
    assert_eq!(local.len(), 1);
    assert_eq!(local[0].link_preview, Some(preview()));

    let ciphertext = sent
        .outbound
        .iter()
        .map(decode_outbound)
        .find(|item| item.kind == wire_proto::OutboundKind::GroupMessage as i32)
        .unwrap()
        .payload;
    let received = bob
        .execute(ClientCommand::apply_group_message("bob-reads", ciphertext).unwrap())
        .unwrap();
    let messages = group_message_events(&received);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].body, TEXT.as_bytes());
    assert_eq!(messages[0].link_preview, Some(preview()));
}

#[test]
fn a_preview_whose_link_is_typed_without_a_scheme_is_accepted() {
    let (mut alice, _) = chatting();
    let preview = wire_proto::LinkPreview {
        url: "http://pigeon.example".into(),
        ..preview()
    };
    alice
        .execute(direct_text("bare", "try pigeon.example today", preview, Vec::new()).unwrap())
        .unwrap();
}

#[test]
fn previews_that_misrepresent_their_link_are_refused() {
    let long = |bytes: usize| "x".repeat(bytes);
    let refused = [
        (
            "not in text",
            wire_proto::LinkPreview {
                url: "https://elsewhere.example/".into(),
                ..preview()
            },
        ),
        (
            "no url",
            wire_proto::LinkPreview {
                url: String::new(),
                ..preview()
            },
        ),
        (
            "script scheme",
            wire_proto::LinkPreview {
                url: "javascript:alert(1)".into(),
                ..preview()
            },
        ),
        (
            "title",
            wire_proto::LinkPreview {
                title: long(513),
                ..preview()
            },
        ),
        (
            "site",
            wire_proto::LinkPreview {
                site_name: long(513),
                ..preview()
            },
        ),
        (
            "description",
            wire_proto::LinkPreview {
                description: long(1025),
                ..preview()
            },
        ),
        (
            "image index past the attachments",
            wire_proto::LinkPreview {
                image_attachment_index: Some(1),
                ..preview()
            },
        ),
    ];
    let text = format!("{TEXT} javascript:alert(1)");
    let mut not_an_image = photo_pointer();
    not_an_image.media_type = "application/pdf".into();
    let refused = refused
        .into_iter()
        .map(|(label, preview)| (label, preview, vec![photo_pointer()]))
        .chain([(
            "image index naming a file",
            wire_proto::LinkPreview {
                image_attachment_index: Some(0),
                ..preview()
            },
            vec![not_an_image],
        )]);
    for (label, preview, attachments) in refused {
        assert!(
            direct_text(label, &text, preview.clone(), attachments.clone()).is_err(),
            "direct preview with bad {label} was accepted"
        );
        assert!(
            group_text(
                label,
                GroupId::from_bytes([1; 32]),
                &text,
                preview,
                attachments
            )
            .is_err(),
            "group preview with bad {label} was accepted"
        );
    }
}

#[test]
fn a_preview_image_is_an_image_attachment_of_the_same_message() {
    let (mut alice, mut bob) = chatting();
    let preview = wire_proto::LinkPreview {
        image_attachment_index: Some(1),
        ..preview()
    };
    let attachments = vec![photo_pointer(), photo_pointer()];
    let sent = alice
        .execute(direct_text("image", TEXT, preview.clone(), attachments).unwrap())
        .unwrap();
    let received = apply(&mut bob, "bob-reads", &envelopes(&sent)[0]).unwrap();
    assert_eq!(received_direct_preview(&received), Some(preview));
}
