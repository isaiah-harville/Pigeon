//! One Welcome per commit, sent to each member the commit adds. The core
//! keeps the Welcome once and queues a copy per member as the pending effect
//! budget allows: each copy is encrypted in that member's own chat, so the
//! copies cannot share bytes once queued.

use super::execution::pending_effect_bytes;
use crate::client::{ClientOutput, OutboundItem};
use crate::wire::{MAX_PENDING_EFFECT_BYTES, proto};

/// Bounds the bytes the pairwise envelope adds around one Welcome. The
/// envelope carries the Welcome as its ciphertext plus fixed headers, which
/// are far smaller than this.
const PAIRWISE_WRAP_ALLOWANCE_BYTES: usize = 8 * 1024;

/// The pending effect bytes one queued copy of a `welcome_bytes` Welcome
/// takes once it is encrypted for its member.
pub(super) fn welcome_copy_bytes(welcome_bytes: usize) -> usize {
    welcome_bytes + PAIRWISE_WRAP_ALLOWANCE_BYTES
}

/// Keeps `welcome` until a copy is queued for each of `destinations`, and
/// returns the item ids the copies will carry.
pub(super) fn keep_group_welcome(
    candidate: &mut proto::ClientCheckpoint,
    group_id: &[u8],
    relay_url: &str,
    welcome: Vec<u8>,
    destinations: &[Vec<u8>],
    item_prefix: &str,
) -> Vec<String> {
    let copies: Vec<_> = destinations
        .iter()
        .enumerate()
        .map(|(index, destination)| proto::PendingWelcomeCopy {
            item_id: format!("{item_prefix}:{index}"),
            destination: destination.clone(),
        })
        .collect();
    let item_ids = copies.iter().map(|copy| copy.item_id.clone()).collect();
    if !copies.is_empty() {
        candidate
            .pending_group_welcomes
            .push(proto::PendingGroupWelcome {
                group_id: group_id.to_vec(),
                relay_url: relay_url.to_owned(),
                welcome,
                copies,
            });
    }
    item_ids
}

/// Queues every kept Welcome copy that fits the pending effect budget, in
/// order. Runs at the end of every transaction, so the copies go out as the
/// host acknowledges earlier ones.
pub(super) fn stage_send_group_welcomes(
    candidate: &mut proto::ClientCheckpoint,
    output: &mut ClientOutput,
) {
    let mut queued = pending_effect_bytes(candidate, output);
    for kept in &mut candidate.pending_group_welcomes {
        let copy_bytes = welcome_copy_bytes(kept.welcome.len());
        let fitting = kept
            .copies
            .len()
            .min(MAX_PENDING_EFFECT_BYTES.saturating_sub(queued) / copy_bytes);
        queued += fitting * copy_bytes;
        output
            .outbound
            .extend(kept.copies.drain(..fitting).map(|copy| OutboundItem {
                inner: proto::OutboundItem {
                    item_id: copy.item_id,
                    kind: proto::OutboundKind::GroupWelcome as i32,
                    relay_url: kept.relay_url.clone(),
                    destination: copy.destination,
                    payload: kept.welcome.clone(),
                    local_only: false,
                },
            }));
    }
    candidate
        .pending_group_welcomes
        .retain(|kept| !kept.copies.is_empty());
}

pub(super) fn keeps_welcome_for(candidate: &proto::ClientCheckpoint, group_id: &[u8]) -> bool {
    candidate
        .pending_group_welcomes
        .iter()
        .any(|kept| kept.group_id == group_id)
}
