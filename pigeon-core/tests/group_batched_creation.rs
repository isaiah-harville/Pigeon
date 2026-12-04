//! Creating a group in batches: one commit and one Welcome per batch, as
//! many invitees per batch as the pending effect budget allows.
//!
//! Only the 3-invitee test runs by default. The others build large groups or
//! fill the effect budget, which takes minutes in debug, so
//! `scripts/check.sh` runs them once in release:
//! `cargo test --release -p pigeon-core --test group_batched_creation --
//! --ignored --nocapture`.

mod common;

use common::flock::{Flock, OVER_BUDGET, invitee_identity};
use common::{TestStore, checkpoint, outbound, snapshot};
use pigeon_core::{ClientCommand, GroupId, MAX_GROUP_MEMBERS, SealedCheckpoint, wire_proto};
use prost::Message;
use sha2::{Digest, Sha256};

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn relaunching_mid_deposit_stores_one_drop_and_welcomes_each_member_once() {
    let mut flock = Flock::create(40);
    let created = flock.queue.pop_front().unwrap();
    for item in &created {
        if item.kind == wire_proto::OutboundKind::GroupWelcomeDrop as i32 {
            let drop = wire_proto::GroupWelcomeDrop::decode(item.payload.as_slice()).unwrap();
            flock.drops.insert(drop.locator, drop.welcome);
        }
    }

    flock.relaunch();
    flock.deliver_all();

    flock.assert_everyone_joined();
    assert_eq!(flock.sequence, 1);
    assert_eq!(
        flock.drops.len(),
        1,
        "the resent deposit names the same drop"
    );
    assert!(checkpoint(&flock.owner).pending_group_welcomes.is_empty());
}

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn thirteen_members_join_without_a_welcome_in_any_chat() {
    let mut flock = Flock::create(13);

    flock.deliver_all();

    flock.assert_everyone_joined();
    assert_eq!(flock.deposits, 1);
    assert!(
        flock.largest_pairwise_item < 64 * 1024,
        "{}",
        flock.largest_pairwise_item
    );
}

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn a_batch_that_loses_its_epoch_to_another_admins_commit_is_added_again() {
    let mut flock = Flock::create_with_backlog(OVER_BUDGET);
    flock.deliver_until(|flock| {
        flock.sequence == 1 && checkpoint(&flock.owner).pending_group_mutations.is_empty()
    });
    let group_id = flock.group_id();
    let rival_index = 0;
    flock.owner_executes("owner-promotes", |id| {
        ClientCommand::promote_group_admin(id, group_id, invitee_identity(rival_index)).unwrap()
    });
    flock.deliver_until(|flock| {
        flock.sequence == 2
            && flock.has_joined(rival_index)
            && !checkpoint(&flock.owner).pending_group_invitations[0]
                .in_flight
                .is_empty()
    });
    assert_eq!(checkpoint(&flock.owner).pending_group_mutations.len(), 1);
    for (index, candidate) in flock.candidates.clone().into_iter().enumerate() {
        flock.invitees[rival_index]
            .execute(
                ClientCommand::apply_group_coordinator_candidate(
                    format!("rival-catches-up-{index}"),
                    candidate,
                )
                .unwrap(),
            )
            .unwrap();
    }
    let renamed = flock.invitees[rival_index]
        .execute(
            ClientCommand::promote_group_admin("rival-promotes", group_id, invitee_identity(1))
                .unwrap(),
        )
        .unwrap();
    let rival_commit = outbound(&renamed)
        .into_iter()
        .find(|item| item.kind == wire_proto::OutboundKind::GroupCoordinator as i32)
        .unwrap();

    let candidate = flock.sequence(&rival_commit);
    flock.owner_executes("owner-loses-epoch", |id| {
        ClientCommand::apply_group_coordinator_candidate(id, candidate).unwrap()
    });
    flock.deliver_all();

    assert!(flock.not_added.is_empty());
    flock.assert_everyone_joined();
}

#[test]
fn small_groups_add_every_invitee_in_the_creation_commit() {
    let mut flock = Flock::create(3);

    flock.deliver_all();

    flock.assert_everyone_joined();
    assert_eq!(flock.sequence, 1);
}

#[test]
#[ignore = "builds a 128-member group; scripts/check.sh runs it in release"]
fn creating_a_full_group_adds_every_invitee_in_one_commit() {
    let started = std::time::Instant::now();
    let mut flock = Flock::create(MAX_GROUP_MEMBERS - 1);
    let contacts_and_command = started.elapsed();

    flock.deliver_all();

    flock.assert_everyone_joined();
    assert_eq!(flock.sequence, 1);
    assert_eq!(flock.deposits, 1);
    assert!(flock.largest_pairwise_item < 64 * 1024);
    println!(
        "128-member creation: contacts and CreateGroup {contacts_and_command:?}; total {:?}; \
         {} owner outbound bytes; largest owner effect {} bytes; largest chat item {} bytes; \
         {} coordinator commits",
        started.elapsed(),
        flock.owner_outbound_bytes,
        flock.largest_owner_effect,
        flock.largest_pairwise_item,
        flock.sequence
    );
}

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn a_backlog_splits_creation_into_batches_that_each_add_several_invitees() {
    let mut flock = Flock::create_with_backlog(OVER_BUDGET);
    let pending = flock.deliver_until_pending_invitees();

    flock.deliver_all();

    flock.assert_everyone_joined();
    let first_batch = OVER_BUDGET - pending;
    assert!(first_batch > 1, "{first_batch}");
    assert!(
        (flock.sequence as usize) < 1 + pending,
        "{}",
        flock.sequence
    );
}

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn a_relaunched_creator_adds_every_remaining_invitee_in_one_batch() {
    let mut flock = Flock::create_with_backlog(OVER_BUDGET);
    flock.deliver_until_pending_invitees();

    flock.relaunch();
    flock.deliver_all();

    flock.assert_everyone_joined();
    assert_eq!(flock.sequence, 2);
}

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn relaunching_at_every_stage_of_a_batch_repeats_no_add_and_no_welcome() {
    let mut flock = Flock::create_with_backlog(OVER_BUDGET);
    flock.deliver_until(|flock| {
        snapshot(&flock.owner).pending_outbound.iter().any(|item| {
            item.item_id.starts_with("owner-receives") && item.item_id.contains(":welcome:")
        })
    });
    flock.relaunch();
    flock.deliver_until(|flock| checkpoint(&flock.owner).pending_group_mutations.len() == 1);
    flock.relaunch();
    flock.deliver_until(|flock| {
        snapshot(&flock.owner).pending_outbound.iter().any(|item| {
            item.item_id.starts_with("owner-sequenced") && item.item_id.contains(":welcome:")
        })
    });
    assert!(checkpoint(&flock.owner).pending_group_mutations.is_empty());
    flock.relaunch();
    flock.deliver_all();

    flock.assert_everyone_joined();
    assert_eq!(flock.sequence, 2);
    assert!(checkpoint(&flock.owner).pending_group_welcomes.is_empty());
}

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn an_invitee_that_cannot_be_added_is_dropped_with_an_event() {
    let mut flock = Flock::create_with_backlog(OVER_BUDGET);
    flock.deliver_until_pending_invitees();
    let mut state = checkpoint(&flock.owner);
    let rejected = state.pending_group_invitations[0].invitees[0]
        .identity
        .clone();
    state.pending_group_invitations[0].invitees[0].join_material = vec![0xff; 8];
    let bytes = state.encode_to_vec();
    flock.owner_store = TestStore::from_checkpoint(SealedCheckpoint {
        generation: state.generation,
        sha256: Sha256::digest(&bytes).into(),
        bytes,
    });
    flock.relaunch();

    flock.deliver_all();

    assert_eq!(flock.not_added.len(), 1);
    assert_eq!(flock.not_added[0].invitee_identity, rejected);
    assert!(!flock.not_added[0].reason.is_empty());
    assert_eq!(flock.sequence, 2);
    let group = flock.owner_group();
    assert_eq!(group.member_identities.len(), OVER_BUDGET);
    assert!(group.pending_invitee_identities.is_empty());
    let index = (0..OVER_BUDGET)
        .find(|index| invitee_identity(*index).to_vec() == rejected)
        .unwrap();
    assert!(!flock.is_member(index) && !flock.has_joined(index));
}

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn removing_a_pending_invitee_stops_its_addition() {
    let mut flock = Flock::create_with_backlog(OVER_BUDGET);
    flock.deliver_until_pending_invitees();
    let removed = OVER_BUDGET - 1;
    let group_id = flock.group_id();

    flock.owner_executes("owner-removes-pending", |id| {
        ClientCommand::remove_group_member(id, group_id, invitee_identity(removed)).unwrap()
    });
    flock.deliver_all();

    let group = flock.owner_group();
    assert_eq!(group.member_identities.len(), OVER_BUDGET);
    assert!(group.pending_invitee_identities.is_empty());
    assert!(!flock.is_member(removed) && !flock.has_joined(removed));
    assert!((0..removed).all(|index| flock.is_member(index) && flock.has_joined(index)));
}

#[test]
#[ignore = "slow in debug; scripts/check.sh runs it in release"]
fn dissolving_the_group_stops_adding_pending_invitees() {
    let mut flock = Flock::create_with_backlog(OVER_BUDGET);
    let pending = flock.deliver_until_pending_invitees();
    let group_id = flock.group_id();

    flock.owner_executes("owner-dissolves", |id| dissolve(id, group_id));
    flock.deliver_all();

    let group = flock.owner_group();
    assert!(group.dissolved);
    assert!(group.pending_invitee_identities.is_empty());
    assert_eq!(group.member_identities.len(), OVER_BUDGET + 1 - pending);
    assert!((OVER_BUDGET - pending..OVER_BUDGET).all(|index| !flock.has_joined(index)));
}

fn dissolve(command_id: String, group_id: GroupId) -> ClientCommand {
    let rename = ClientCommand::rename_group(command_id, group_id, "unused").unwrap();
    let mut command = wire_proto::ClientCommand::decode(rename.encode().as_slice()).unwrap();
    let Some(wire_proto::client_command::Body::ChangeGroupPolicy(change)) = &mut command.body
    else {
        panic!("expected a policy change");
    };
    change.kind = wire_proto::GroupPolicyChangeKind::Dissolved as i32;
    change.string_value.clear();
    ClientCommand::decode(&command.encode_to_vec()).unwrap()
}
