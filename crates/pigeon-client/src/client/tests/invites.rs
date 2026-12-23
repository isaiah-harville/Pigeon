// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Invite links through the client, with this test carrying envelopes
//! between invite inboxes as the relay would, and acting as the relay
//! coordinator.

use crate::group_relay::wire::Receipt;
use pigeon_core::SigningKeypair;

use super::coordinator::{Coordinator, GROUP_RELAY, group, pending_item, submission};
use super::*;
use crate::client::invite::parse_link;
use crate::client::{InviteError, InviteMode, InviteProgress};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn invite_error(result: Result<impl std::fmt::Debug, ClientError>) -> InviteError {
    match result {
        Err(ClientError::Invite(error)) => error,
        other => panic!("expected an invite error, got {other:?}"),
    }
}

/// `admin` alone in a group. Creating it commits nothing to order.
fn solo_group(admin: &mut Client, coordinator: &mut Coordinator) -> String {
    admin
        .create_group("Birds", &[], GROUP_RELAY, coordinator.key.public_key())
        .unwrap();
    let state = group(admin);
    coordinator.coordination_id = state.coordination_id.clone().try_into().unwrap();
    assert_eq!(
        pending_item(admin, proto::OutboundKind::GroupCoordinator),
        None
    );
    hex::encode(state.group_id)
}

/// Orders `admin`'s pending coordinator submission and applies it.
fn order(coordinator: &mut Coordinator, admin: &mut Client) {
    let (item, submitted) = submission(admin);
    let receipt = coordinator.order(&submitted);
    admin
        .apply_coordinator_candidate(&receipt, submitted.candidate, &item)
        .unwrap();
    admin.forget_outbound(&item).unwrap();
}

/// Carries `from`'s invite envelopes into `to`'s inboxes, as the relay
/// would. Returns how many moved.
fn carry(from: &mut Client, to: &mut Client) -> usize {
    let inboxes = to.invite_work().unwrap().inboxes;
    let mut moved = 0;
    for publish in from.invite_work().unwrap().publishes {
        let Some(inbox) = inboxes
            .iter()
            .find(|inbox| inbox.address == publish.address)
        else {
            continue;
        };
        let ciphertext = base64::engine::general_purpose::STANDARD
            .decode(&publish.ciphertext)
            .unwrap();
        assert_eq!(
            to.apply_invite_envelope(&inbox.key, ciphertext, &publish.item_id),
            Disposition::Consumed
        );
        from.invite_delivered(&publish.item_id).unwrap();
        moved += 1;
    }
    moved
}

fn progress_of(joiner: &Client, link: &str) -> InviteProgress {
    joiner
        .joins()
        .unwrap()
        .into_iter()
        .find(|join| join.link == link)
        .expect("a join for the link")
        .progress
}

#[test]
fn a_link_round_trips_and_text_that_is_not_one_is_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut admin = client(dir.path(), "Admin", "wss://a.relay.example/ws");
    let mut coordinator = Coordinator {
        key: SigningKeypair::from_seed(&[0x61; 32]),
        coordination_id: [0; 32],
        sequence: 0,
        head: [0; 32],
    };
    let group_id = solo_group(&mut admin, &mut coordinator);
    let invite = admin
        .create_invite(&group_id, InviteMode::Public, now_ms() + DAY_MS)
        .unwrap();
    assert_eq!(invite.group_id, group_id);
    assert!(
        invite
            .link
            .starts_with("https://pigeonwire.app/group#ticket=")
    );
    assert!(parse_link(&format!("  {}\n", invite.link)).is_ok());

    let truncated = &invite.link[..invite.link.len() - 4];
    for text in [
        "https://pigeonwire.app/group".to_owned(),
        invite.link.replace("https://", "http://"),
        format!("{}=", invite.link),
        format!("{}?x", invite.link),
        truncated.to_owned(),
        card::share_link(&admin.card().unwrap()),
    ] {
        let shown = &text[..text.len().min(48)];
        assert_eq!(
            parse_link(&text).err(),
            Some(InviteError::InvalidLink),
            "{shown}"
        );
    }
    assert_eq!(
        invite_error(admin.join("not a link")),
        InviteError::InvalidLink
    );
    assert_eq!(
        invite_error(admin.join(&invite.link)),
        InviteError::AlreadyMember
    );
    assert_eq!(
        invite_error(admin.create_invite(&group_id, InviteMode::Public, now_ms() + 31 * DAY_MS)),
        InviteError::InvalidExpiry { max_days: 30 }
    );
}

#[test]
fn an_expired_or_revoked_link_is_refused_by_name_and_its_inbox_is_not_read() {
    let (a_dir, j_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut admin = client(a_dir.path(), "Admin", "wss://a.relay.example/ws");
    let mut joiner = client(j_dir.path(), "Joiner", "wss://j.relay.example/ws");
    let mut coordinator = Coordinator {
        key: SigningKeypair::from_seed(&[0x61; 32]),
        coordination_id: [0; 32],
        sequence: 0,
        head: [0; 32],
    };
    let group_id = solo_group(&mut admin, &mut coordinator);

    let brief = admin
        .create_invite(&group_id, InviteMode::Public, now_ms() + 3_000)
        .unwrap();
    assert_eq!(admin.invite_work().unwrap().inboxes.len(), 1);
    std::thread::sleep(std::time::Duration::from_millis(3_100));
    assert_eq!(invite_error(joiner.join(&brief.link)), InviteError::Expired);
    assert!(admin.invite_work().unwrap().inboxes.is_empty());
    assert!(admin.invites().unwrap().is_empty(), "it is no longer live");

    let revoked = admin
        .create_invite(&group_id, InviteMode::Private, now_ms() + DAY_MS)
        .unwrap();
    joiner.join(&revoked.link).unwrap();
    assert_eq!(
        invite_error(joiner.join(&revoked.link)),
        InviteError::AlreadyAsked
    );
    assert_eq!(carry(&mut joiner, &mut admin), 1);
    let request = admin.invites().unwrap().pop().unwrap().requests.remove(0);
    assert_eq!(
        request.member_id,
        hex::encode(joiner.member_id().as_bytes())
    );

    admin.revoke_invite(&revoked.link).unwrap();
    assert!(admin.invites().unwrap().is_empty());
    assert!(admin.invite_work().unwrap().inboxes.is_empty());
    assert_eq!(
        invite_error(admin.revoke_invite(&revoked.link)),
        InviteError::UnknownInvite
    );
    assert_eq!(
        invite_error(admin.decide_request(&revoked.link, &request.request_id, true)),
        InviteError::UnknownInvite
    );
    assert_eq!(progress_of(&joiner, &revoked.link), InviteProgress::Pending);
}

#[test]
fn a_link_that_expired_while_the_client_was_closed_has_ended_when_it_opens() {
    let (a_dir, j_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut admin = client(a_dir.path(), "Admin", "wss://a.relay.example/ws");
    let mut joiner = client(j_dir.path(), "Joiner", "wss://j.relay.example/ws");
    let mut coordinator = Coordinator {
        key: SigningKeypair::from_seed(&[0x61; 32]),
        coordination_id: [0; 32],
        sequence: 0,
        head: [0; 32],
    };
    let group_id = solo_group(&mut admin, &mut coordinator);
    let brief = admin
        .create_invite(&group_id, InviteMode::Private, now_ms() + 2_000)
        .unwrap();
    joiner.join(&brief.link).unwrap();
    drop((admin, joiner));
    std::thread::sleep(std::time::Duration::from_millis(2_100));

    assert!(reopen(a_dir.path()).invites().unwrap().is_empty());
    let mut joiner = reopen(j_dir.path());
    assert_eq!(progress_of(&joiner, &brief.link), InviteProgress::Expired);
    let work = joiner.invite_work().unwrap();
    assert!(work.inboxes.is_empty() && work.publishes.is_empty());
    assert_eq!(
        progress_of(&joiner, &brief.link),
        InviteProgress::Expired,
        "the host can still show how it ended"
    );
}

#[test]
fn a_private_request_joins_after_approval_and_a_second_request_from_a_member_is_full() {
    let (a_dir, j_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut admin = client(a_dir.path(), "Admin", "wss://a.relay.example/ws");
    let mut joiner = client(j_dir.path(), "Joiner", "wss://j.relay.example/ws");
    let mut coordinator = Coordinator {
        key: SigningKeypair::from_seed(&[0x61; 32]),
        coordination_id: [0; 32],
        sequence: 0,
        head: [0; 32],
    };
    let group_id = solo_group(&mut admin, &mut coordinator);
    let first = admin
        .create_invite(&group_id, InviteMode::Private, now_ms() + DAY_MS)
        .unwrap();
    let second = admin
        .create_invite(&group_id, InviteMode::Private, now_ms() + DAY_MS)
        .unwrap();
    joiner.join(&first.link).unwrap();
    joiner.join(&second.link).unwrap();
    assert_eq!(carry(&mut joiner, &mut admin), 2);
    assert_eq!(carry(&mut admin, &mut joiner), 0, "a private link waits");
    let request_on = |admin: &Client, link: &str| {
        admin
            .invites()
            .unwrap()
            .into_iter()
            .find(|invite| invite.link == link)
            .unwrap()
            .requests
            .remove(0)
    };
    let request = request_on(&admin, &first.link);
    assert_eq!(request.progress, InviteProgress::Pending);

    admin
        .decide_request(&first.link, &request.request_id, true)
        .unwrap();
    assert_eq!(
        invite_error(admin.decide_request(&first.link, &request.request_id, false)),
        InviteError::AlreadyDecided
    );
    assert_eq!(carry(&mut admin, &mut joiner), 1, "the approval");
    assert_eq!(progress_of(&joiner, &first.link), InviteProgress::Approved);
    assert_eq!(
        carry(&mut joiner, &mut admin),
        1,
        "the joiner's key material"
    );
    order(&mut coordinator, &mut admin);
    let drop = pending_item(&admin, proto::OutboundKind::GroupWelcomeDrop).expect("a drop");
    let welcome = proto::GroupWelcomeDrop::decode(drop.payload.as_slice())
        .unwrap()
        .welcome;
    admin.group_item_delivered(&drop.item_id).unwrap();
    assert_eq!(carry(&mut admin, &mut joiner), 1, "the Welcome notice");
    let fetch = pending_item(&joiner, proto::OutboundKind::GroupWelcomeFetch).expect("a fetch");
    assert!(matches!(
        joiner.settle_welcome_fetch(&fetch.item_id, Some(welcome)),
        crate::group_relay::Settled::Joined
    ));
    assert_eq!(joiner.group(&group_id).unwrap().members.len(), 2);
    assert_eq!(progress_of(&joiner, &first.link), InviteProgress::Joined);
    assert!(joiner.contacts().is_empty() && admin.contacts().is_empty());

    let late = request_on(&admin, &second.link);
    admin
        .decide_request(&second.link, &late.request_id, true)
        .unwrap();
    assert_eq!(carry(&mut admin, &mut joiner), 1);
    assert_eq!(progress_of(&joiner, &second.link), InviteProgress::Full);
    assert_eq!(
        request_on(&admin, &second.link).progress,
        InviteProgress::Full
    );
}

#[test]
fn an_envelope_the_core_already_applied_is_consumed_again() {
    let (a_dir, j_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut admin = client(a_dir.path(), "Admin", "wss://a.relay.example/ws");
    let mut joiner = client(j_dir.path(), "Joiner", "wss://j.relay.example/ws");
    let mut coordinator = Coordinator {
        key: SigningKeypair::from_seed(&[0x61; 32]),
        coordination_id: [0; 32],
        sequence: 0,
        head: [0; 32],
    };
    let group_id = solo_group(&mut admin, &mut coordinator);
    let invite = admin
        .create_invite(&group_id, InviteMode::Private, now_ms() + DAY_MS)
        .unwrap();
    joiner.join(&invite.link).unwrap();
    let publish = joiner.invite_work().unwrap().publishes.remove(0);
    let inbox = admin.invite_work().unwrap().inboxes.remove(0);
    let ciphertext = base64::engine::general_purpose::STANDARD
        .decode(&publish.ciphertext)
        .unwrap();
    for _ in 0..2 {
        assert_eq!(
            admin.apply_invite_envelope(&inbox.key, ciphertext.clone(), "invite-1"),
            Disposition::Consumed,
            "a relay that redelivers after a lost ack must not stall the inbox"
        );
    }
    assert_eq!(
        admin.apply_invite_envelope(&inbox.key, b"garbage".to_vec(), "invite-2"),
        Disposition::Consumed
    );
    assert_eq!(admin.invites().unwrap()[0].requests.len(), 1);
}

/// Carries a public link's request, approval, material, and Welcome until
/// `joiner` is in the group. Returns the coordinator entry that added them.
fn join_by_public_link(
    admin: &mut Client,
    joiner: &mut Client,
    coordinator: &mut Coordinator,
    link: &str,
) -> (Receipt, Vec<u8>) {
    joiner.join(link).unwrap();
    assert_eq!(carry(joiner, admin), 1, "the request");
    assert_eq!(carry(admin, joiner), 1, "the approval");
    assert_eq!(carry(joiner, admin), 1, "the key material");
    let added = ordered(coordinator, admin);
    let drop = pending_item(admin, proto::OutboundKind::GroupWelcomeDrop).expect("a drop");
    let welcome = proto::GroupWelcomeDrop::decode(drop.payload.as_slice())
        .unwrap()
        .welcome;
    admin.group_item_delivered(&drop.item_id).unwrap();
    assert_eq!(carry(admin, joiner), 1, "the Welcome notice");
    let fetch = pending_item(joiner, proto::OutboundKind::GroupWelcomeFetch).expect("a fetch");
    assert!(matches!(
        joiner.settle_welcome_fetch(&fetch.item_id, Some(welcome)),
        crate::group_relay::Settled::Joined
    ));
    added
}

/// Orders `admin`'s pending submission, applies it there, and returns it.
fn ordered(coordinator: &mut Coordinator, admin: &mut Client) -> (Receipt, Vec<u8>) {
    let (item, submitted) = submission(admin);
    let receipt = coordinator.order(&submitted);
    admin
        .apply_coordinator_candidate(&receipt, submitted.candidate.clone(), &item)
        .unwrap();
    admin.forget_outbound(&item).unwrap();
    (receipt, submitted.candidate)
}

#[test]
fn a_former_member_rejoins_by_link() {
    let (a_dir, j_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let mut admin = client(a_dir.path(), "Admin", "wss://a.relay.example/ws");
    let mut joiner = client(j_dir.path(), "Joiner", "wss://j.relay.example/ws");
    let mut coordinator = Coordinator {
        key: SigningKeypair::from_seed(&[0x61; 32]),
        coordination_id: [0; 32],
        sequence: 0,
        head: [0; 32],
    };
    let group_id = solo_group(&mut admin, &mut coordinator);
    let link = admin
        .create_invite(&group_id, InviteMode::Public, now_ms() + DAY_MS)
        .unwrap()
        .link;
    let added = join_by_public_link(&mut admin, &mut joiner, &mut coordinator, &link);
    assert_eq!(invite_error(joiner.join(&link)), InviteError::AlreadyMember);
    let control = pending_item(&admin, proto::OutboundKind::GroupRelayControl).unwrap();
    admin.group_item_delivered(&control.item_id).unwrap();
    admin
        .remove_group_member(&group_id, &hex::encode(joiner.member_id().as_bytes()))
        .unwrap();
    let removed = ordered(&mut coordinator, &mut admin);
    for (index, (receipt, candidate)) in [added, removed].into_iter().enumerate() {
        joiner
            .apply_coordinator_candidate(&receipt, candidate, &format!("log-{index}"))
            .unwrap();
    }

    join_by_public_link(&mut admin, &mut joiner, &mut coordinator, &link);

    let group = joiner.group(&group_id).unwrap();
    assert_eq!(group.members.len(), 2);
    assert_eq!(group.epoch, admin.group(&group_id).unwrap().epoch);
}
