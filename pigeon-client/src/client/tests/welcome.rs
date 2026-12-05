// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::SigningKeypair;

use super::*;
use crate::group_relay::Settled;

/// The core's first pending item of `kind`, if any.
fn item(client: &Client, kind: proto::OutboundKind) -> Option<proto::OutboundItem> {
    client
        .snapshot()
        .unwrap()
        .pending_outbound
        .into_iter()
        .find(|item| item.kind == kind as i32)
}

/// Alice creates a group with Bob, deposits its Welcome drop, and Bob has
/// her locator notice. Returns Bob's fetch item id and the drop's bytes.
fn invited(alice: &mut Client, bob: &mut Client) -> (String, Vec<u8>) {
    let coordinator = SigningKeypair::from_seed(&[0x61; 32]).public_key();
    alice
        .execute(
            ClientCommand::create_group(
                "create",
                "Birds",
                vec![bob.public_identity()],
                "https://relay.example",
                coordinator,
                false,
            )
            .unwrap(),
        )
        .unwrap();
    settle(alice, bob);
    let drop = item(alice, proto::OutboundKind::GroupWelcomeDrop).expect("a Welcome drop");
    let welcome = proto::GroupWelcomeDrop::decode(drop.payload.as_slice())
        .unwrap()
        .welcome;
    alice.group_item_delivered(&drop.item_id).unwrap();
    settle(alice, bob);
    let fetch = item(bob, proto::OutboundKind::GroupWelcomeFetch).expect("a Welcome fetch");
    (fetch.item_id, welcome)
}

fn groups(client: &Client) -> usize {
    client.snapshot().unwrap().groups.len()
}

#[test]
fn a_fetched_drop_joins_the_group_and_ends_the_fetch() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let (fetch, welcome) = invited(&mut alice, &mut bob);

    assert!(matches!(
        bob.settle_welcome_fetch(&fetch, Some(welcome)),
        Settled::Joined
    ));
    assert_eq!(groups(&bob), 1);
    assert_eq!(item(&bob, proto::OutboundKind::GroupWelcomeFetch), None);
}

#[test]
fn a_fetched_drop_whose_hash_does_not_match_the_notice_is_refused() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let (fetch, mut welcome) = invited(&mut alice, &mut bob);
    *welcome.last_mut().unwrap() ^= 1;

    assert!(matches!(
        bob.settle_welcome_fetch(&fetch, Some(welcome)),
        Settled::Refused(_)
    ));
    assert_eq!(groups(&bob), 0);
    assert_eq!(
        item(&bob, proto::OutboundKind::GroupWelcomeFetch),
        None,
        "the same relay would serve the same bytes again"
    );
}

#[test]
fn a_drop_the_relay_no_longer_has_ends_the_fetch_and_is_reported() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let (fetch, _) = invited(&mut alice, &mut bob);

    assert!(matches!(
        bob.settle_welcome_fetch(&fetch, None),
        Settled::Missing
    ));
    assert_eq!(groups(&bob), 0);
    assert_eq!(item(&bob, proto::OutboundKind::GroupWelcomeFetch), None);
}
