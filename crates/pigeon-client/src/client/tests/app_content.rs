// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Chat content against the bytes the iOS app writes and reads, in
//! `proto/content/app.json`. `PigeonContentCorpusTests` in the app's bridge
//! checks the same file, so neither side can change its form alone.

use pigeon_core::SigningKeypair;
use prost::Message;
use serde_json::Value;

use super::coordinator::{create_group, pending_item, trio};
use super::group_world::member_ref;
use super::*;
use crate::event::{ContactRef, LinkPreview};

const TARGET: &str = "6F9619FF-8B86-4D01-B42D-00CF4FC964FF";
const TEXT: &str = "read https://pigeon.example/docs";
const QUOTE: &str = "where are the docs?";
const RELAY: &str = "wss://relay.example/ws";
const SENT_AT_MS: i64 = 1_700_000_000_000;
const GROUP_TARGET: &str = "00112233445566778899aabbccddeeff";

fn golden<M: Message + Default>(name: &str) -> M {
    let corpus: Value =
        serde_json::from_str(include_str!("../../../../../proto/content/app.json")).unwrap();
    let bytes = hex::decode(corpus[name].as_str().unwrap_or_else(|| panic!("no {name}"))).unwrap();
    M::decode(bytes.as_slice()).unwrap()
}

pub(super) fn preview() -> LinkPreview {
    LinkPreview {
        url: "https://pigeon.example/docs".into(),
        title: "Pigeon docs".into(),
        site_name: "Pigeon".into(),
        description: "Private messages.".into(),
    }
}

/// Alice's core sends `application` exactly as the app's would.
fn send_as_app(alice: &mut Client, application: proto::DirectApplication) {
    let to = alice.resolve("Bob").unwrap().member().unwrap();
    alice
        .execute_proto(
            format!("send-direct:{}", new_uuid()),
            proto::client_command::Body::SendDirectApplication(proto::SendDirectApplication {
                recipient_member_id: to.as_bytes().to_vec(),
                application: Some(application),
                sender_contact_card: Vec::new(),
            }),
        )
        .unwrap();
}

#[test]
fn direct_content_from_the_app_reaches_the_host_typed() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let from = ContactRef {
        member_id: hex::encode(alice.member_id().as_bytes()),
        name: "Alice".into(),
        conversation_id: hex::encode(alice.member_id().as_bytes()),
    };
    let reacted = |reaction: Option<&str>| EventBody::Reaction {
        from: from.clone(),
        message_id: TARGET.into(),
        reaction: reaction.map(str::to_owned),
    };
    let ephemeral = |enabled| EventBody::EphemeralChanged {
        by: from.clone(),
        enabled,
    };
    let id = |name| golden::<proto::DirectApplication>(name).application_id;
    let expected = [
        (
            "direct_message",
            EventBody::Message {
                from: from.clone(),
                message_id: id("direct_message"),
                text: TEXT.into(),
                request: false,
                sent_at_ms: SENT_AT_MS,
                reply_quote: Some(QUOTE.into()),
                link_preview: Some(preview()),
                attachments: Vec::new(),
            },
        ),
        ("direct_reaction", reacted(Some("🕊️"))),
        ("direct_reaction_removed", reacted(None)),
        ("direct_ephemeral_on", ephemeral(true)),
        ("direct_ephemeral_off", ephemeral(false)),
        (
            "direct_screenshot",
            EventBody::ScreenshotNotice {
                from: from.clone(),
                message_id: id("direct_screenshot"),
            },
        ),
        (
            "direct_relay",
            EventBody::RelayRecommendation {
                from: from.clone(),
                message_id: id("direct_relay"),
                relay_urls: vec![RELAY.into()],
            },
        ),
    ];
    for (name, event) in expected {
        send_as_app(&mut alice, golden(name));
        assert_eq!(deliver(&mut alice, &mut bob), [event], "{name}");
        assert!(
            delivered_to(&deliver(&mut bob, &mut alice), "Bob"),
            "the app waits for a receipt for {name}"
        );
    }
}

#[test]
fn direct_content_from_the_client_is_what_the_app_would_send() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let to = alice.resolve("Bob").unwrap();
    type Send<'a> = &'a dyn Fn(&mut Client);
    let sends: [(&str, Send); 7] = [
        ("direct_message", &|alice| {
            let draft = Draft {
                link_preview: Some(preview()),
                ..TEXT.into()
            };
            alice
                .send_message(&to, &draft, Some(QUOTE), Some(TARGET))
                .unwrap();
        }),
        ("direct_reaction", &|alice| {
            alice.send_reaction(&to, TARGET, Some("🕊️")).unwrap();
        }),
        ("direct_reaction_removed", &|alice| {
            alice.send_reaction(&to, TARGET, None).unwrap();
        }),
        ("direct_ephemeral_on", &|alice| {
            alice.set_ephemeral(&to, true).unwrap();
        }),
        ("direct_ephemeral_off", &|alice| {
            alice.set_ephemeral(&to, false).unwrap();
        }),
        ("direct_screenshot", &|alice| {
            alice.send_screenshot_notice(&to, None).unwrap();
        }),
        ("direct_relay", &|alice| {
            alice.recommend_relays(&to, &[RELAY.into()], None).unwrap();
        }),
    ];
    for (name, send) in sends {
        send(&mut alice);
        for deposit in alice.pending_deposits().unwrap() {
            bob.receive(&decode(&deposit));
            alice.deposit_confirmed(&deposit.item_id);
        }
        let received = bob.snapshot().unwrap().pending_events.remove(0);
        let Some(proto::app_event::Body::DirectApplicationReceived(received)) = received.body
        else {
            panic!("{name}: {received:?}")
        };
        let mut sent = received.application.unwrap();
        let mut app: proto::DirectApplication = golden(name);
        assert!(super::super::send::message_id(Some(&sent.application_id)).is_ok());
        sent.application_id.clone_from(&app.application_id);
        for application in [&mut sent, &mut app] {
            if let Some(proto::direct_application::Body::Message(message)) = &mut application.body {
                assert!(message.sender_timestamp_ms > 0);
                message.sender_timestamp_ms = 0;
            }
        }
        assert_eq!(sent, app, "{name}");
        drain(&mut bob);
        drain(&mut alice);
    }
}

#[test]
fn group_content_matches_the_app_in_both_directions() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group, _) = create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    let group_id = hex::encode(group);
    let from = hex::encode(alice.member_id().as_bytes());
    let mut relayed = 0;
    let mut carry = |alice: &mut Client, bob: &mut Client| {
        relayed += 1;
        let item = pending_item(alice, proto::OutboundKind::GroupMessage).expect("a message");
        alice.forget_outbound(&item.item_id).unwrap();
        drain(alice);
        drain(bob);
        bob.execute(
            ClientCommand::apply_group_message(format!("entry-{relayed}"), item.payload).unwrap(),
        )
        .unwrap();
        bob.snapshot().unwrap().pending_events.remove(0)
    };

    let app: proto::SendGroupMessage = golden("group_message");
    let draft = Draft {
        link_preview: Some(preview()),
        ..TEXT.into()
    };
    alice
        .send_group_message(&group_id, &draft, Some(GROUP_TARGET), None)
        .unwrap();
    let from_sdk = carry(&mut alice, &mut bob);
    alice
        .execute_proto(
            app.message_id.clone(),
            proto::client_command::Body::SendGroupMessage(proto::SendGroupMessage {
                group_id: group.to_vec(),
                ..app.clone()
            }),
        )
        .unwrap();
    let from_app = carry(&mut alice, &mut bob);
    for event in [from_sdk, from_app] {
        let Some(proto::app_event::Body::GroupMessageReceived(received)) = &event.body else {
            panic!("{event:?}")
        };
        assert_eq!(received.body, app.body);
        assert_eq!(received.reply_to_message_id, app.reply_to_message_id);
        assert_eq!(received.link_preview, app.link_preview);
    }
    assert!(
        matches!(&drain(&mut bob)[..], [EventBody::GroupMessage { from: sender, text, reply_to, link_preview, .. }]
            if *sender == member_ref(from.clone()) && text == TEXT && reply_to.as_deref() == Some(GROUP_TARGET)
                && *link_preview == Some(preview()))
    );

    for (name, emoji) in [
        ("group_reaction", Some("🕊️")),
        ("group_reaction_removed", None),
    ] {
        let app: proto::SendGroupReaction = golden(name);
        alice
            .send_group_reaction(&group_id, GROUP_TARGET, emoji)
            .unwrap();
        let event = carry(&mut alice, &mut bob);
        let Some(proto::app_event::Body::GroupReactionReceived(received)) = event.body else {
            panic!("{event:?}")
        };
        assert_eq!(received.target_message_id, app.target_message_id, "{name}");
        assert_eq!(received.reaction, app.reaction, "{name}");
        assert_eq!(
            drain(&mut bob),
            [EventBody::GroupReaction {
                group_id: group_id.clone(),
                from: member_ref(from.clone()),
                message_id: GROUP_TARGET.into(),
                reaction: emoji.map(str::to_owned),
            }],
            "{name}"
        );
    }
}

#[test]
fn a_preview_of_a_link_the_text_does_not_show_is_refused_by_name() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, _bob) = paired(a_dir.path(), b_dir.path());
    let to = alice.resolve("Bob").unwrap();
    let hidden = Draft {
        link_preview: Some(preview()),
        ..Draft::from("trust me")
    };
    let refused = alice.send_message(&to, &hidden, None, None).unwrap_err();
    assert!(refused.to_string().contains("link preview"), "{refused}");

    let long = Draft {
        link_preview: Some(LinkPreview {
            title: "é".repeat(400),
            ..preview()
        }),
        ..TEXT.into()
    };
    alice.send_message(&to, &long, None, None).unwrap();
}

#[test]
fn only_an_accepted_contact_gets_reactions_and_notices() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut alice = client(a_dir.path(), "Alice", "wss://a.relay.example/ws");
    let bob = client(b_dir.path(), "Bob", "wss://b.relay.example/ws");
    let to = alice
        .add_contact(&card::share_link(&bob.card().unwrap()), false)
        .unwrap();
    for refused in [
        alice.send_reaction(&to, TARGET, Some("👍")).map(drop),
        alice.send_screenshot_notice(&to, None).map(drop),
        alice.set_ephemeral(&to, true).map(drop),
        alice.recommend_relays(&to, &[RELAY.into()], None).map(drop),
    ] {
        assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
    }
}

#[test]
fn a_shared_relay_is_a_tls_relay() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, _bob) = paired(a_dir.path(), b_dir.path());
    let to = alice.resolve("Bob").unwrap();
    for refused in ["ws://relay.example/ws", "https://relay.example", "relay"] {
        assert!(matches!(
            alice.recommend_relays(&to, &[refused.into()], None),
            Err(ClientError::InvalidRelayUrl(url)) if url == refused
        ));
    }
    assert!(matches!(
        alice.recommend_relays(&to, &[], None),
        Err(ClientError::NotAllowed(_))
    ));
}
