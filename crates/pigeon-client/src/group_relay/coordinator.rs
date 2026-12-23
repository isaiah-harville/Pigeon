// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The relay coordinator, which puts each group's commit candidates in one
//! order: its key, read before a group is created; a submission's receipt;
//! and fetched candidates. Ported from the app's `GroupRelayCoordinatorKey`
//! and `GroupRelayTransport`. The relay is not trusted here: every receipt
//! goes to the core, which checks its signature against the coordinator key
//! bound into the group's policy and its place in the receipt chain.

use std::sync::Arc;

use pigeon_core::SigningPublicKey;
use rustls::ClientConfig;

use super::Shared;
use super::connection::Connection;
use super::plan::{Effect, EffectAction, endpoint};
use super::session::{confirm_authorization, delivered, handshake_frame, hello, send, unexpected};
use super::wire::{self, Candidate, ClientFrame, Receipt, ServerFrame};
use crate::client::{ClientError, GroupError, NextCandidate};
use crate::relay::open;

/// The relay coordinator's ML-DSA-65 public key, asked for anonymously. A
/// group created on `relay_url` binds it into its policy, so the core
/// accepts only receipts that key signed.
pub async fn coordinator_key(
    relay_url: &str,
    tls: &Arc<ClientConfig>,
) -> Result<SigningPublicKey, String> {
    let endpoint = endpoint(relay_url)
        .ok_or_else(|| format!("{relay_url} is not an https:// or wss:// relay URL"))?;
    let mut socket = open(&endpoint, tls, wire::MAX_FRAME_BYTES).await?;
    hello(&mut socket).await?;
    send(&mut socket, &ClientFrame::CoordinatorKey).await?;
    match handshake_frame(&mut socket).await? {
        ServerFrame::CoordinatorKey { public_key } => SigningPublicKey::from_bytes(&public_key)
            .map_err(|_| "the relay's coordinator key is not an ML-DSA-65 public key".into()),
        other => Err(unexpected("coordinator_key", &other)),
    }
}

/// The coordinator ordered this connection's submission. The core takes the
/// receipt with the candidate as submitted, the relay accepted the
/// capability, and only then does the core forget the submission.
///
/// When another admin's candidate was ordered first, the receipt does not
/// follow the core's last one and the core refuses it. The relay has stored
/// the submission, so the core forgets it, and the connection fetches every
/// candidate after the core's last receipt, this one included, next.
pub(super) fn ordered(
    connection: &mut Connection,
    shared: &Shared,
    effect: &Effect,
    receipt: &Receipt,
) -> Result<(), String> {
    let EffectAction::Submit { candidate, .. } = &effect.action else {
        unreachable!("a receipt answers a submission only");
    };
    if has_moved(connection, shared)? {
        return delivered(shared, effect);
    }
    let applied = apply(
        shared,
        receipt,
        candidate.clone(),
        &format!("{}:receipt", effect.id),
    );
    if let Err(error) = applied {
        let last = shared
            .client
            .lock()
            .unwrap()
            .coordinator_sequence(connection.target.group_id)
            .map_err(|error| format!("cannot read the group's coordinator sequence: {error}"))?;
        if receipt.sequence <= last.saturating_add(1) {
            return Err(error);
        }
        delivered(shared, effect)?;
        connection.candidates_applied(Some(last));
        return Ok(());
    }
    confirm_authorization(connection, shared)?;
    delivered(shared, effect)
}

/// Whether the group left this connection's mailbox. No order in it counts then.
fn has_moved(connection: &Connection, shared: &Shared) -> Result<bool, String> {
    shared
        .client
        .lock()
        .unwrap()
        .has_left_mailbox(&connection.target.coordination_id)
        .map_err(|error| format!("cannot read the group's mailbox: {error}"))
}

/// Applies a page of ordered candidates that follow `after`, oldest first, then
/// acknowledges the core's fetch item if it asked for one, and reads the next
/// page. It stops at a change that moves the group to another mailbox. If the core
/// joined the group again since it asked, the page is for its earlier membership,
/// and the next one starts where the core is.
pub(super) fn apply_page(
    connection: &mut Connection,
    shared: &Shared,
    after: u64,
    candidates: &[Candidate],
    fetch: Option<&Effect>,
) -> Result<(), String> {
    let mut place = after;
    let mut restarted_at = None;
    for candidate in candidates {
        if has_moved(connection, shared)? {
            break;
        }
        let request_id = format!(
            "relay-coordinator-{}-{}",
            hex::encode(candidate.receipt.coordination_id),
            candidate.receipt.sequence
        );
        let applied = shared
            .client
            .lock()
            .unwrap()
            .apply_next_coordinator_candidate(
                place,
                &candidate.receipt,
                candidate.candidate.clone(),
                &request_id,
            );
        if let NextCandidate::OrderRestarted { at } = settled(shared, applied)? {
            restarted_at = Some(at);
            break;
        }
        place = candidate.receipt.sequence;
    }
    if let Some(effect) = fetch {
        delivered(shared, effect)?;
    }
    let last = restarted_at.or(candidates.last().map(|_| place));
    connection.candidates_applied(last);
    if last.is_some() {
        shared.core_changed();
    }
    Ok(())
}

fn apply(
    shared: &Shared,
    receipt: &Receipt,
    candidate: Vec<u8>,
    request_id: &str,
) -> Result<(), String> {
    let applied = shared
        .client
        .lock()
        .unwrap()
        .apply_coordinator_candidate(receipt, candidate, request_id);
    settled(shared, applied)
}

fn settled<T>(shared: &Shared, applied: Result<T, ClientError>) -> Result<T, String> {
    if matches!(applied, Ok(_) | Err(ClientError::Group(GroupError::Held))) {
        shared.core_changed();
    }
    applied.map_err(|error| format!("the core refused a coordinator receipt: {error}"))
}
