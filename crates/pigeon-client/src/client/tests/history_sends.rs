// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! History agrees with the events a host gets, and follows a client that sends
//! a message again or moves to another device.

use super::history::{chat, pair, recorded, texts, with_history};
use super::*;
use crate::history::HistoryBody;

/// Sends `body` as a client that skips this one's checks would.
fn send_raw(from: &mut Client, to: &Client, id: &str, body: proto::direct_application::Body) {
    let send = proto::SendDirectApplication {
        recipient_member_id: to.member_id().as_bytes().to_vec(),
        application: Some(proto::DirectApplication {
            application_id: id.to_owned(),
            body: Some(body),
        }),
        sender_contact_card: Vec::new(),
    };
    from.execute_proto(
        id.to_owned(),
        proto::client_command::Body::SendDirectApplication(send),
    )
    .unwrap();
}

#[test]
fn a_message_sent_again_is_in_history_once() {
    let mut pair = pair();
    let to_bob = pair.alice.resolve("Bob").unwrap();
    let draft = Draft::from("are you there?");
    let id = pair
        .alice
        .send_message(&to_bob, &draft, None, None)
        .unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    let first = chat(&pair.alice, &pair.bob)[0].recorded_at_ms;
    pair.alice.resend(&to_bob, &id, &draft, None, 1).unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    for (client, other) in [(&pair.alice, &pair.bob), (&pair.bob, &pair.alice)] {
        assert_eq!(chat(client, other).len(), 1);
    }
    assert_eq!(chat(&pair.alice, &pair.bob)[0].recorded_at_ms, first);
}

#[test]
fn a_message_from_an_ephemeral_chat_stays_out_when_sent_again() {
    let mut pair = pair();
    let to_bob = pair.alice.resolve("Bob").unwrap();
    pair.alice.set_ephemeral(&to_bob, true).unwrap();
    let draft = Draft::from("vanishes");
    let id = pair
        .alice
        .send_message(&to_bob, &draft, None, None)
        .unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    pair.alice.set_ephemeral(&to_bob, false).unwrap();
    settle(&mut pair.alice, &mut pair.bob);
    pair.alice.resend(&to_bob, &id, &draft, None, 1).unwrap();
    assert_eq!(pair.alice.pending_deposits().unwrap().len(), 1);
    assert!(texts(&pair.alice, &pair.bob).is_empty());
}

#[test]
fn an_export_keeps_an_unfinished_send_for_when_it_is_cancelled() {
    let mut pair = pair();
    let to_bob = pair.alice.resolve("Bob").unwrap();
    let command = proto::ClientCommand {
        version: pigeon_core::PROTOCOL_VERSION,
        command_id: "send-1".into(),
        body: Some(proto::client_command::Body::SendDirectApplication(
            proto::SendDirectApplication {
                recipient_member_id: to_bob.member().unwrap().as_bytes().to_vec(),
                application: Some(proto::DirectApplication {
                    application_id: new_uuid(),
                    body: Some(proto::direct_application::Body::Message(
                        proto::DirectMessage {
                            text: "noted".into(),
                            sender_timestamp_ms: 1,
                            ..Default::default()
                        },
                    )),
                }),
                sender_contact_card: Vec::new(),
            },
        )),
    };
    let history = pair.alice.history().unwrap();
    history.begin_send(&command.encode_to_vec()).unwrap();
    pair.alice.export_state().unwrap();
    drop(pair.alice);

    let mut alice = reopen(pair.a.path());
    with_history(&mut alice);
    assert!(matches!(
        alice.send_text(&to_bob, "too late"),
        Err(ClientError::Exported)
    ));
    assert!(texts(&alice, &pair.bob).is_empty());
    alice.cancel_export().unwrap();
    assert_eq!(texts(&alice, &pair.bob), [recorded(true, "noted")]);
    let received = settle(&mut alice, &mut pair.bob);
    assert_eq!(received.iter().filter_map(message).count(), 1);
}

#[test]
fn history_shows_received_content_as_the_event_does() {
    use proto::direct_application::Body;
    let mut pair = pair();
    let relay = "wss://a.example/ws";
    let message = |snippet: &str| {
        Body::Message(proto::DirectMessage {
            text: "hello".into(),
            reply_snippet: snippet.into(),
            sender_timestamp_ms: now_ms() + 86_400_000,
            ..Default::default()
        })
    };
    send_raw(&mut pair.alice, &pair.bob, "quoting", message("see\nyou"));
    send_raw(&mut pair.alice, &pair.bob, "blank", message(" \n "));
    let shared = proto::DirectRelayRecommendation {
        relay_urls: [relay; 2].map(str::to_owned).into(),
    };
    send_raw(
        &mut pair.alice,
        &pair.bob,
        "relays",
        Body::RelayRecommendation(shared),
    );
    let reaction = proto::DirectReaction {
        message_id: "quoting".into(),
        emoji: Some("\u{202E}".into()),
    };
    send_raw(
        &mut pair.alice,
        &pair.bob,
        "reaction",
        Body::Reaction(reaction),
    );
    settle(&mut pair.alice, &mut pair.bob);

    let messages = chat(&pair.bob, &pair.alice);
    let quotes: Vec<_> = messages[..2]
        .iter()
        .map(|message| match &message.body {
            HistoryBody::Text { reply, .. } => reply.as_ref().map(|reply| reply.quote.clone()),
            _ => panic!("not a text"),
        })
        .collect();
    assert_eq!(quotes, [Some("see you".to_owned()), None]);
    assert!(messages[0].sent_at_ms <= now_ms());
    assert!(messages[0].reactions.is_empty());
    assert!(messages[2].body == HistoryBody::RelaysShared(vec![relay.to_owned()]));
}
