// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Joining a group by invite link, as someone who is not a contact: the
//! request and the answers travel sealed through invite inboxes on the group
//! relay, and the joiner joins from the group's Welcome drop.
//!
//! The relay takes 12 invite deposits a minute from one address, and every
//! peer here connects from loopback, so each scenario stays under that: a
//! join by link is four deposits (request, answer, the joiner's key
//! material, and the Welcome notice), a declined request two.

use std::time::{Duration, Instant};

use pigeon_client::client::{Client, InviteError, InviteMode, InviteProgress};
use pigeon_client::event::{EventBody, GroupChange};
use pigeon_e2e::group::{self, is_text, GroupId};
use pigeon_e2e::scenario::{befriend, is_delivered, is_message};
use pigeon_e2e::{Peer, World, DEADLINE};

/// How long a client goes without a wake-up before it looks for work anyway, so
/// a step that nothing woke waits about this long.
const CLIENT_SWEEP: Duration = Duration::from_secs(10);
const WEEK_MS: i64 = 7 * 24 * 60 * 60 * 1000;

fn now_ms() -> i64 {
    pigeon_client::client::now_ms()
}

/// `owner` makes an invite link for `group`.
fn invite(owner: &Peer, group: &str, mode: InviteMode) -> String {
    let link = owner
        .client()
        .create_invite(group, mode, now_ms() + WEEK_MS)
        .expect("create an invite")
        .link;
    owner.kick();
    link
}

/// `peer` asks to join by `link`.
fn join(peer: &Peer, link: &str) {
    peer.client().join(link).expect("ask to join");
    peer.kick();
}

fn joined(peer: &mut Peer, group: &str) -> Duration {
    peer.expect(
        "it joined the group by link",
        |b| matches!(b, EventBody::GroupCreated { group_id, .. } if group_id == group),
    )
}

/// The progress of `peer`'s request to join with `link`.
fn join_progress(peer: &Peer, link: &str) -> Option<InviteProgress> {
    peer.client()
        .joins()
        .expect("joins")
        .into_iter()
        .find(|join| join.link == link)
        .map(|join| join.progress)
}

/// The request ids waiting on `owner`'s invite `link`, once there are `count`.
fn pending_requests(owner: &Peer, link: &str, count: usize) -> Vec<(String, String)> {
    let requests = |client: &Client| {
        client
            .invites()
            .expect("invites")
            .into_iter()
            .filter(|invite| invite.link == link)
            .flat_map(|invite| invite.requests)
            .filter(|request| request.progress == InviteProgress::Pending)
            .map(|request| (request.member_id, request.request_id))
            .collect::<Vec<_>>()
    };
    owner.wait_until("the requests to join arrive", |client| {
        requests(client).len() == count
    });
    requests(&owner.client())
}

/// `owner` alone in a group on the world's relay.
fn solo_group(world: &World, owner: &mut Peer) -> GroupId {
    group::create(owner, &mut [], &world.relay_url())
}

#[test]
#[ignore = "needs a built relay and uv; run scripts/e2e.sh"]
fn a_stranger_joins_by_public_link_and_messages_flow_both_ways() {
    let world = World::start();
    let mut owner = world.peer("Owner");
    let mut friend = world.peer("Friend");
    owner.add(&friend.card(), true);
    friend.add(&owner.card(), true);
    owner.go_online();
    friend.go_online();
    owner.send("Friend", "first");
    friend.expect("the owner's first message", |b| {
        is_message(b, "Owner", "first")
    });
    owner.expect("the friend's receipt", |b| is_delivered(b, "Friend"));

    let started = Instant::now();
    let group = group::create(&mut owner, &mut [&mut friend], &world.relay_url());
    let owner_id = owner.member_id();
    group::send(&owner, &group, "welcome, friend");
    friend.expect("the owner's group text", |b| {
        is_text(b, &owner_id, "welcome, friend")
    });
    let contact_join = started.elapsed();

    let link = invite(&owner, &group, InviteMode::Public);
    let mut stranger = world.peer("Stranger");
    stranger.go_online();
    let started = Instant::now();
    join(&stranger, &link);
    joined(&mut stranger, &group);
    group::send(&owner, &group, "welcome, stranger");
    stranger.expect("the owner's group text", |b| {
        is_text(b, &owner_id, "welcome, stranger")
    });
    let link_join = started.elapsed();
    eprintln!("join to first message: by link {link_join:?}, as a contact {contact_join:?}");

    let stranger_id = stranger.member_id();
    group::send(&stranger, &group, "thanks");
    owner.expect("the stranger's group text", |b| {
        is_text(b, &stranger_id, "thanks")
    });
    friend.expect("the stranger's group text", |b| {
        is_text(b, &stranger_id, "thanks")
    });

    assert!(owner
        .client()
        .contacts()
        .iter()
        .all(|c| c.name != "Stranger"));
    assert!(stranger.client().contacts().is_empty());
    assert_eq!(
        join_progress(&stranger, &link),
        Some(InviteProgress::Joined)
    );
    let requests = &owner.client().invites().unwrap()[0].requests;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        (requests[0].member_id.as_str(), requests[0].progress),
        (stranger_id.as_str(), InviteProgress::Joined)
    );
    assert_eq!(world.relay.invite_envelopes(), 0, "every envelope was read");
    assert!(
        link_join < CLIENT_SWEEP,
        "a join by link took {link_join:?}: a step waited for the client's periodic sweep"
    );
    for peer in [&mut owner, &mut stranger] {
        assert_eq!(peer.troubles(), [""; 0], "{} had to retry", peer.name());
    }
}

#[test]
#[ignore = "needs a built relay and uv; run scripts/e2e.sh"]
fn a_private_link_waits_for_the_admin_who_approves_one_request_and_declines_another() {
    let world = World::start();
    let mut owner = world.peer("Owner");
    owner.go_online();
    let group = solo_group(&world, &mut owner);
    let link = invite(&owner, &group, InviteMode::Private);
    let mut ada = world.peer("Ada");
    let mut bea = world.peer("Bea");
    ada.go_online();
    bea.go_online();
    join(&ada, &link);
    join(&bea, &link);

    let requests = pending_requests(&owner, &link, 2);
    let request_of = |peer: &Peer| {
        let member = peer.member_id();
        requests
            .iter()
            .find(|(requester, _)| *requester == member)
            .map(|(_, id)| id.clone())
            .expect("a request from the peer")
    };
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(join_progress(&ada, &link), Some(InviteProgress::Pending));
    assert!(
        ada.client().groups().unwrap().is_empty(),
        "nobody joins unasked"
    );

    owner
        .client()
        .decide_request(&link, &request_of(&bea), false)
        .expect("decline Bea");
    owner
        .client()
        .decide_request(&link, &request_of(&ada), true)
        .expect("approve Ada");
    owner.kick();
    assert_eq!(
        owner
            .client()
            .decide_request(&link, &request_of(&bea), true)
            .unwrap_err()
            .to_string(),
        InviteError::AlreadyDecided.to_string()
    );

    joined(&mut ada, &group);
    let owner_id = owner.member_id();
    group::send(&owner, &group, "hello ada");
    ada.expect("the owner's group text", |b| {
        is_text(b, &owner_id, "hello ada")
    });
    let ada_id = ada.member_id();
    group::send(&ada, &group, "hello owner");
    owner.expect("Ada's group text", |b| is_text(b, &ada_id, "hello owner"));

    bea.wait_until("Bea learns she was declined", |client| {
        client
            .joins()
            .unwrap()
            .iter()
            .any(|join| join.progress == InviteProgress::Declined)
    });
    assert!(bea.client().groups().unwrap().is_empty());
    let state = group::state(&owner, &group).expect("the owner's group");
    assert!(state.members.contains(&ada_id));
    assert!(!state.members.contains(&bea.member_id()));
}

#[test]
#[ignore = "needs a built relay and uv; run scripts/e2e.sh"]
fn a_revoked_links_request_never_reaches_the_admin() {
    let world = World::start();
    let mut owner = world.peer("Owner");
    owner.go_online();
    let group = solo_group(&world, &mut owner);
    // A public link, so a request that did reach the admin would join.
    let revoked = invite(&owner, &group, InviteMode::Public);
    owner.expect_status("its invite inbox subscription", |status| {
        status.starts_with("reading an invite inbox")
    });
    owner.client().revoke_invite(&revoked).expect("revoke");
    owner.kick();
    assert_eq!(
        owner
            .client()
            .revoke_invite(&revoked)
            .unwrap_err()
            .to_string(),
        InviteError::UnknownInvite.to_string()
    );

    let mut stranger = world.peer("Stranger");
    stranger.go_online();
    join(&stranger, &revoked);
    let started = Instant::now();
    while world.relay.invite_envelopes() != 1 {
        assert!(started.elapsed() < DEADLINE, "the request was never stored");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(world.relay.invite_envelopes(), 1, "nobody read the request");
    assert!(owner.client().invites().unwrap().is_empty());
    assert_eq!(
        join_progress(&stranger, &revoked),
        Some(InviteProgress::Pending)
    );
    let state = group::state(&owner, &group).expect("the owner's group");
    assert_eq!(state.members, vec![owner.member_id()]);

    // The same stranger joins with a live link, so the wait above was long
    // enough for a request that could arrive.
    let live = invite(&owner, &group, InviteMode::Public);
    join(&stranger, &live);
    joined(&mut stranger, &group);
}

#[test]
#[ignore = "needs a built relay and uv; run scripts/e2e.sh"]
fn a_stranger_who_joined_by_link_leaves_through_the_group() {
    let world = World::start();
    let mut owner = world.peer("Owner");
    owner.go_online();
    let group = solo_group(&world, &mut owner);
    let link = invite(&owner, &group, InviteMode::Public);
    let mut stranger = world.peer("Stranger");
    stranger.go_online();
    join(&stranger, &link);
    joined(&mut stranger, &group);
    assert!(
        stranger.client().contacts().is_empty(),
        "no chat with the admin"
    );

    stranger
        .client()
        .leave_group(&group)
        .expect("the stranger leaves");
    stranger.kick();
    assert!(group::state(&stranger, &group).expect("its group").leaving);
    let stranger_id = stranger.member_id();
    let left = |b: &EventBody| {
        matches!(b, EventBody::GroupChanged { by, change: GroupChange::MemberLeft { member }, .. }
            if *by == stranger_id && *member == stranger_id)
    };
    owner.expect("the stranger left", left);
    stranger.expect("its own departure", left);

    let state = group::settled(&[&owner], &group, "the departure", |state| {
        state.members.len() == 1
    });
    assert_eq!(state.members, vec![owner.member_id()]);
    assert!(!group::state(&stranger, &group).expect("its group").leaving);
}

/// A blocked admin's Welcome is refused (ADR 0015): Bob asks to join
/// Mallory's group, blocks her, and her approval never makes him a member.
#[test]
#[ignore = "needs a built relay and uv; run scripts/e2e.sh"]
fn a_welcome_from_an_admin_bob_blocked_is_refused() {
    let world = World::start();
    let mut mallory = world.peer("Mallory");
    let mut bob = world.peer("Bob");
    mallory.add(&bob.card(), true);
    bob.add(&mallory.card(), true);
    mallory.go_online();
    bob.go_online();
    let group = solo_group(&world, &mut mallory);
    let link = invite(&mallory, &group, InviteMode::Private);
    join(&bob, &link);
    let requests = pending_requests(&mallory, &link, 1);

    bob.block("Mallory");
    mallory
        .client()
        .decide_request(&link, &requests[0].1, true)
        .expect("approve Bob");
    mallory.kick();

    let bob_id = bob.member_id();
    group::settled(&[&mallory], &group, "Mallory's commit adds Bob", |state| {
        state.members.contains(&bob_id)
    });
    bob.wait_until("Bob refuses the Welcome", |client| {
        client
            .joins()
            .unwrap()
            .iter()
            .any(|join| join.link == link && join.progress == InviteProgress::Declined)
    });
    assert!(
        bob.client().groups().unwrap().is_empty(),
        "Bob did not join"
    );
    assert!(
        !bob.recorded()
            .iter()
            .any(|event| matches!(event.body, EventBody::GroupCreated { .. })),
        "no event for the refused Welcome"
    );
}

#[test]
#[ignore = "needs a built relay and uv; run scripts/e2e.sh"]
fn a_member_who_joined_by_link_is_removed_and_added_again_from_contacts() {
    let world = World::start();
    let mut owner = world.peer("Owner");
    let mut friend = world.peer("Friend");
    owner.go_online();
    befriend(&mut owner, &mut friend);
    let group = solo_group(&world, &mut owner);
    let link = invite(&owner, &group, InviteMode::Public);
    join(&friend, &link);
    joined(&mut friend, &group);

    owner
        .client()
        .remove_group_member(&group, &friend.member_id())
        .expect("remove the friend");
    owner.kick();
    group::settled(&[&owner], &group, "the friend is out", |state| {
        state.members.len() == 1
    });
    let contact = owner.contact("Friend");
    owner
        .client()
        .add_group_member(&group, &contact)
        .expect("add the friend again");
    owner.kick();
    group::settled(&[&owner, &friend], &group, "the friend is back", |state| {
        state.members.len() == 2
    });

    let (owner_id, friend_id) = (owner.member_id(), friend.member_id());
    group::send(&owner, &group, "welcome back");
    friend.expect("the owner's group text", |b| {
        is_text(b, &owner_id, "welcome back")
    });
    group::send(&friend, &group, "thanks");
    owner.expect("the friend's group text", |b| {
        is_text(b, &friend_id, "thanks")
    });
}
