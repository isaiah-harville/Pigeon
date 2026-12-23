// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{wire_proto as proto, SigningKeypair};

use super::group_world::device;
use super::*;
use crate::client::group::group_event;
use crate::event::{EventBody, LinkPreview};

const TEXT: &str = "read https://pigeon.example/docs";

fn sent_preview() -> proto::LinkPreview {
    proto::LinkPreview {
        url: "https://pigeon.example/docs".into(),
        title: "Pigeon\u{202E} docs".into(),
        site_name: "Pigeon".into(),
        description: "Private\u{0007} messages.".into(),
        image_attachment_index: None,
    }
}

fn shown_preview() -> LinkPreview {
    LinkPreview {
        url: "https://pigeon.example/docs".into(),
        title: "Pigeon docs".into(),
        site_name: "Pigeon".into(),
        description: "Private messages.".into(),
    }
}

#[test]
fn a_received_direct_message_carries_the_senders_preview_cleaned_for_display() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to = alice.resolve("Bob").unwrap().member().unwrap();
    alice
        .execute_proto(
            "send-link".into(),
            proto::client_command::Body::SendDirectApplication(proto::SendDirectApplication {
                recipient_member_id: to.as_bytes().to_vec(),
                application: Some(proto::DirectApplication {
                    application_id: "send-link".into(),
                    body: Some(proto::direct_application::Body::Message(
                        proto::DirectMessage {
                            text: TEXT.into(),
                            reply_snippet: String::new(),
                            sender_timestamp_ms: 1,
                            attachments: Vec::new(),
                            link_preview: Some(sent_preview()),
                        },
                    )),
                }),
                sender_contact_card: Vec::new(),
            }),
        )
        .unwrap();

    let bodies = deliver(&mut alice, &mut bob);
    assert!(bodies.iter().any(|body| matches!(
        body,
        EventBody::Message { text, link_preview: Some(preview), .. }
            if text == TEXT && *preview == shown_preview()
    )));
}

#[test]
fn a_group_message_event_carries_the_senders_preview_cleaned_for_display() {
    let me = SigningKeypair::from_seed(&[1; 32]).public_key();
    let them = SigningKeypair::from_seed(&[2; 32]).public_key();
    let received = proto::app_event::Body::GroupMessageReceived(proto::GroupMessageReceived {
        sender_person_id: Vec::new(),
        group_id: vec![7; 32],
        message_id: "0".repeat(32),
        sender_identity: them.to_vec(),
        body: TEXT.as_bytes().to_vec(),
        reply_to_message_id: String::new(),
        epoch: 3,
        attachments: Vec::new(),
        link_preview: Some(sent_preview()),
    });
    assert!(matches!(
        group_event(received, &device(me)),
        Some(EventBody::GroupMessage { link_preview: Some(preview), .. })
            if preview == shown_preview()
    ));
}
