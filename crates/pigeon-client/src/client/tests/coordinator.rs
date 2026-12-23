// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Coordinator receipts through the client into the core, with this test as
//! the relay coordinator: it signs each submission in the order it chooses.

use pigeon_core::{SigningKeypair, coordinator_receipt_transcript};

use super::*;
use crate::group_relay::wire::Receipt;

pub(super) const GROUP_RELAY: &str = "wss://groups.relay.example/ws";

/// The relay coordinator: its key and the head of the receipt chain it has
/// signed so far.
pub(crate) struct Coordinator {
    pub(crate) key: SigningKeypair,
    pub(crate) coordination_id: [u8; 32],
    pub(crate) sequence: u64,
    pub(crate) head: [u8; 32],
}

impl Coordinator {
    /// Orders `submission` next and returns its receipt.
    pub(super) fn order(&mut self, submission: &proto::GroupCoordinatorSubmission) -> Receipt {
        let receipt = sign(
            &self.key,
            self.coordination_id,
            self.sequence + 1,
            self.head,
            submission,
        );
        self.sequence = receipt.sequence;
        self.head = receipt_hash(&receipt);
        receipt
    }
}

fn sign(
    key: &SigningKeypair,
    coordination_id: [u8; 32],
    sequence: u64,
    prior_receipt_hash: [u8; 32],
    submission: &proto::GroupCoordinatorSubmission,
) -> Receipt {
    let entry_hash: [u8; 32] = Sha256::digest(&submission.candidate).into();
    let transcript = coordinator_receipt_transcript(
        coordination_id,
        sequence,
        prior_receipt_hash,
        submission.claimed_base_epoch,
        entry_hash,
    );
    Receipt {
        coordination_id,
        sequence,
        prior_receipt_hash,
        claimed_base_epoch: submission.claimed_base_epoch,
        entry_hash,
        signature: key.sign(&transcript).as_bytes().to_vec(),
    }
}

fn receipt_hash(receipt: &Receipt) -> [u8; 32] {
    let encoded = proto::CoordinatorCandidate {
        receipt: Some(proto::CoordinatorReceipt {
            version: pigeon_core::PROTOCOL_VERSION,
            coordination_id: receipt.coordination_id.to_vec(),
            sequence: receipt.sequence,
            prior_receipt_hash: receipt.prior_receipt_hash.to_vec(),
            claimed_base_epoch: receipt.claimed_base_epoch,
            entry_hash: receipt.entry_hash.to_vec(),
            signature: receipt.signature.clone(),
        }),
        candidate: vec![1],
    }
    .encode_to_vec();
    pigeon_core::CoordinatorReceipt::decode_candidate(&encoded)
        .unwrap()
        .0
        .receipt_hash()
}

/// The core's pending coordinator submission, taken out of the snapshot.
pub(super) fn submission(client: &Client) -> (String, proto::GroupCoordinatorSubmission) {
    let item = client
        .snapshot()
        .unwrap()
        .pending_outbound
        .into_iter()
        .find(|item| item.kind == proto::OutboundKind::GroupCoordinator as i32)
        .expect("a pending coordinator submission");
    let submission = proto::GroupCoordinatorSubmission::decode(item.payload.as_slice()).unwrap();
    (item.item_id, submission)
}

pub(crate) fn group(client: &Client) -> proto::GroupState {
    client.snapshot().unwrap().groups.remove(0)
}

/// Orders `peers[submitter]`'s pending submission next and applies it on
/// every peer, as the relay coordinator and each peer's connection would.
pub(crate) fn order(
    coordinator: &mut Coordinator,
    peers: &mut [&mut Client],
    submitter: usize,
    label: &str,
) {
    let (item, submitted) = submission(peers[submitter]);
    let receipt = coordinator.order(&submitted);
    for peer in peers.iter_mut() {
        peer.apply_coordinator_candidate(&receipt, submitted.candidate.clone(), label)
            .unwrap();
    }
    peers[submitter].forget_outbound(&item).unwrap();
}

pub(super) fn pending_item(
    client: &Client,
    kind: proto::OutboundKind,
) -> Option<proto::OutboundItem> {
    client
        .snapshot()
        .unwrap()
        .pending_outbound
        .into_iter()
        .find(|item| item.kind == kind as i32)
}

/// Carries `from`'s 1:1 deposits for `to`, as their relays would, and lets
/// both hosts drain their events. Returns whether any moved.
fn carry(from: &mut Client, to: &mut Client) -> bool {
    let mut moved = false;
    for deposit in from.pending_deposits().unwrap() {
        if deposit.recipient == to.mailbox_address() {
            to.receive(&decode(&deposit));
            from.deposit_confirmed(&deposit.item_id);
            moved = true;
        }
    }
    drain(from);
    drain(to);
    moved
}

/// Carries 1:1 deposits between `owner` and each member until none is left.
fn exchange(owner: &mut Client, members: &mut [&mut Client]) {
    for _ in 0..8 {
        let mut moved = false;
        for member in members.iter_mut() {
            moved |= carry(owner, member);
            moved |= carry(member, owner);
        }
        if !moved {
            return;
        }
    }
    panic!("deliveries did not settle");
}

/// `owner` creates a group of itself and `members`, each a paired contact,
/// with `coordinator` as its relay coordinator, and carries the Welcome drop
/// to each member as the relay would. Returns the group and coordination ids.
pub(crate) fn create_group(
    owner: &mut Client,
    members: &mut [&mut Client],
    coordinator: &SigningKeypair,
) -> ([u8; 32], [u8; 32]) {
    create_group_on(GROUP_RELAY, owner, members, coordinator)
}

pub(super) fn create_group_on(
    relay_url: &str,
    owner: &mut Client,
    members: &mut [&mut Client],
    coordinator: &SigningKeypair,
) -> ([u8; 32], [u8; 32]) {
    let contacts: Vec<_> = members
        .iter()
        .map(|member| owner.resolve(member.name()).unwrap())
        .collect();
    owner
        .create_group("Birds", &contacts, relay_url, coordinator.public_key())
        .unwrap();
    exchange(owner, members);
    let drop = pending_item(owner, proto::OutboundKind::GroupWelcomeDrop)
        .expect("a Welcome drop once every member's join material arrived");
    let welcome = proto::GroupWelcomeDrop::decode(drop.payload.as_slice())
        .unwrap()
        .welcome;
    owner.forget_outbound(&drop.item_id).unwrap();
    exchange(owner, members);
    for member in members.iter_mut() {
        member
            .execute(ClientCommand::apply_group_welcome_drop("fetched", welcome.clone()).unwrap())
            .unwrap();
        assert_eq!(group(member).group_id, group(owner).group_id);
    }
    let group = group(owner);
    (
        group.group_id.try_into().unwrap(),
        group.coordination_id.try_into().unwrap(),
    )
}

#[test]
fn a_receipt_signed_by_another_key_than_the_groups_coordinator_is_refused() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let coordinator = SigningKeypair::from_seed(&[0x61; 32]);
    let (_, coordination_id) = create_group(&mut alice, &mut [&mut bob], &coordinator);
    let (_, created) = submission(&alice);
    let before = group(&alice);

    let impostor = SigningKeypair::from_seed(&[0x62; 32]);
    let forged = sign(&impostor, coordination_id, 1, [0; 32], &created);
    let refused = alice.apply_coordinator_candidate(&forged, created.candidate.clone(), "forged");
    assert!(refused.is_err(), "a forged receipt was accepted");
    assert_eq!(group(&alice), before, "a refused receipt changed the group");

    let genuine = sign(&coordinator, coordination_id, 1, [0; 32], &created);
    alice
        .apply_coordinator_candidate(&genuine, created.candidate, "genuine")
        .unwrap();
    assert_eq!(group(&alice).coordinator_sequence, 1);
}

/// Alice and Bob, and Alice and Carol, swapped cards in person.
pub(super) fn trio(dirs: &[tempfile::TempDir; 3]) -> (Client, Client, Client) {
    let (mut alice, bob) = paired(dirs[0].path(), dirs[1].path());
    let mut carol = client(dirs[2].path(), "Carol", "wss://c.relay.example/ws");
    alice
        .add_contact(&card::qr_payload(&carol.card().unwrap()), true)
        .unwrap();
    carol
        .add_contact(&card::qr_payload(&alice.card().unwrap()), true)
        .unwrap();
    settle(&mut alice, &mut carol);
    (alice, bob, carol)
}

#[test]
fn two_admins_competing_candidates_resolve_to_the_first_ordered_on_every_peer() {
    let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
    let (mut alice, mut bob, mut carol) = trio(&dirs);
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, coordination_id) = create_group(&mut alice, &mut [&mut bob, &mut carol], &key);
    let mut coordinator = Coordinator {
        key,
        coordination_id,
        sequence: 0,
        head: [0; 32],
    };
    let group_id = hex::encode(group_id);
    let mut peers = [&mut alice, &mut bob, &mut carol];
    order(&mut coordinator, &mut peers, 0, "created");
    let bob_id = hex::encode(peers[1].member_id().as_bytes());
    peers[0].promote_group_admin(&group_id, &bob_id).unwrap();
    order(&mut coordinator, &mut peers, 0, "promote-bob");

    let carol_identity = peers[2].public_identity();
    let carol_id = hex::encode(peers[2].member_id().as_bytes());
    peers[0].rename_group(&group_id, "Swifts").unwrap();
    peers[1].promote_group_admin(&group_id, &carol_id).unwrap();
    let base = |peer: &Client| submission(peer).1.claimed_base_epoch;
    assert_eq!(base(peers[0]), base(peers[1]), "both commit on one epoch");
    let (_, already_sent) = submission(peers[0]);
    order(&mut coordinator, &mut peers, 1, "bob-first");
    assert!(
        pending_item(peers[0], proto::OutboundKind::GroupCoordinator).is_none(),
        "a commit that lost its epoch is not sent"
    );
    let second = coordinator.order(&already_sent);
    for peer in peers.iter_mut() {
        peer.apply_coordinator_candidate(&second, already_sent.candidate.clone(), "alice-second")
            .unwrap();
    }

    let states = peers.each_ref().map(|peer| group(peer));
    for state in &states {
        assert_eq!(
            state.name, "Birds",
            "the later candidate on the same epoch lost"
        );
        assert!(state.admin_identities.contains(&carol_identity.to_vec()));
        assert_eq!(state.epoch, states[0].epoch);
        assert_eq!(state.policy_revision, states[0].policy_revision);
        assert_eq!(state.coordinator_sequence, 4);
    }

    peers[0].rename_group(&group_id, "Swifts").unwrap();
    order(&mut coordinator, &mut peers, 0, "alice-retries");
    let states = peers.each_ref().map(|peer| group(peer));
    for state in &states {
        assert_eq!(state.name, "Swifts", "the retried change landed");
        assert_eq!(state.epoch, states[0].epoch);
        assert_eq!(state.policy_revision, states[0].policy_revision);
    }
}

#[test]
fn a_member_whose_relay_lost_the_changes_since_they_joined_hears_why_and_stays_put() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, coordination_id) = create_group(&mut alice, &mut [&mut bob], &key);
    let mut coordinator = Coordinator {
        key,
        coordination_id,
        sequence: 0,
        head: [0; 32],
    };
    order(&mut coordinator, &mut [&mut alice], 0, "created");
    alice
        .rename_group(&hex::encode(group_id), "Swifts")
        .unwrap();
    let (_, renamed) = submission(&alice);
    let receipt = coordinator.order(&renamed);
    let joined = group(&bob);

    let stale = bob
        .apply_next_coordinator_candidate(1, &receipt, renamed.candidate.clone(), "stale")
        .unwrap();
    assert_eq!(stale, NextCandidate::OrderRestarted { at: 0 });
    assert!(
        drain(&mut bob)
            .iter()
            .all(|event| !matches!(event, EventBody::GroupSecurityWarning { .. }))
    );

    for attempt in 0..2 {
        let refused = bob
            .apply_coordinator_candidate(&receipt, renamed.candidate.clone(), "renamed")
            .unwrap_err();
        assert!(refused.to_string().contains("add you again"), "{refused}");
        let warnings: Vec<_> = drain(&mut bob)
            .into_iter()
            .filter(|event| matches!(event, EventBody::GroupSecurityWarning { code: 3, .. }))
            .collect();
        assert_eq!(warnings.len(), usize::from(attempt == 0));
        assert_eq!(group(&bob).epoch, joined.epoch);
    }
}

/// The core skips an entry that isn't its next one and has a name it handled
/// before.
#[test]
fn an_entry_that_leaves_the_order_where_it_was_is_not_taken_as_progress() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (_, coordination_id) = create_group(&mut alice, &mut [&mut bob], &key);
    let mut coordinator = Coordinator {
        key,
        coordination_id,
        sequence: 0,
        head: [0; 32],
    };
    let (_, created) = submission(&alice);
    let first = coordinator.order(&created);
    bob.apply_next_coordinator_candidate(0, &first, created.candidate.clone(), "read")
        .unwrap();
    coordinator.order(&created);
    let third = coordinator.order(&created);

    let skipped = bob.apply_next_coordinator_candidate(1, &third, created.candidate, "read");

    assert!(skipped.unwrap_err().to_string().contains("left out"));
}
