// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Replies, link previews, reactions, screenshot notices, ephemeral chats,
//! and shared relays over a real relay.

use pigeon_client::client::{now_ms, Draft};
use pigeon_client::event::{EventBody, LinkPreview};
use pigeon_e2e::group;
use pigeon_e2e::scenario::{pair, wait_until_delivered};
use pigeon_e2e::World;

const TEXT: &str = "read https://pigeon.example/docs";

fn draft() -> Draft {
    Draft {
        link_preview: Some(LinkPreview {
            url: "https://pigeon.example/docs".into(),
            title: "Pigeon docs".into(),
            site_name: "Pigeon".into(),
            description: String::new(),
        }),
        ..TEXT.into()
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn everything_a_one_to_one_chat_carries_reaches_the_contact_typed() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let to = alice.contact("Bob");

    let before = now_ms();
    let id = alice
        .client()
        .send_message(&to, &draft(), Some("where are the docs?"), None)
        .expect("send a reply");
    alice.kick();
    bob.expect("the reply with its preview", |b| {
        matches!(b, EventBody::Message { message_id, reply_quote, link_preview, sent_at_ms, .. }
            if *message_id == id && reply_quote.as_deref() == Some("where are the docs?")
                && *link_preview == draft().link_preview
                && (before..=now_ms()).contains(sent_at_ms))
    });

    for reaction in [Some("🕊️"), None] {
        alice
            .client()
            .send_reaction(&to, &id, reaction)
            .expect("send a reaction");
        alice.kick();
        bob.expect("the reaction", |b| {
            matches!(b, EventBody::Reaction { message_id, reaction: got, .. }
                if *message_id == id && got.as_deref() == reaction)
        });
    }

    alice
        .client()
        .set_ephemeral(&to, true)
        .expect("turn on the ephemeral chat");
    alice.kick();
    bob.expect("the ephemeral chat", |b| {
        matches!(b, EventBody::EphemeralChanged { enabled: true, .. })
    });

    let notice = alice
        .client()
        .send_screenshot_notice(&to, None)
        .expect("send a screenshot notice");
    alice.kick();
    bob.expect(
        "the screenshot notice",
        |b| matches!(b, EventBody::ScreenshotNotice { message_id, .. } if *message_id == notice),
    );
    wait_until_delivered(&mut alice, &notice);

    let shared = ["wss://relay.example/ws".to_owned()];
    let suggestion = alice
        .client()
        .recommend_relays(&to, &shared, None)
        .expect("share a relay");
    alice.kick();
    bob.expect("the shared relay", |b| {
        matches!(b, EventBody::RelayRecommendation { message_id, relay_urls, .. }
            if *message_id == suggestion && *relay_urls == shared)
    });
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_group_reply_names_the_message_it_answers_and_carries_its_preview() {
    let world = World::start();
    let mut alice = world.peer("Alice");
    let mut bob = world.peer("Bob");
    pair(&mut alice, &mut bob);
    let group = group::create(&mut alice, &mut [&mut bob], &world.relay_url());
    let question = group::send(&alice, &group, "where are the docs?");
    bob.expect("the question", |b| {
        matches!(b, EventBody::GroupMessage { message_id, reply_to: None, .. }
            if *message_id == question)
    });

    bob.client()
        .send_group_message(&group, &draft(), Some(&question), None)
        .expect("send a group reply");
    bob.kick();
    alice.expect("the reply", |b| {
        matches!(b, EventBody::GroupMessage { text, reply_to, link_preview, .. }
            if text == TEXT && reply_to.as_ref() == Some(&question)
                && *link_preview == draft().link_preview)
    });
}
