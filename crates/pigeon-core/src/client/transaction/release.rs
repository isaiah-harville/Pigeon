// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the host settles with the relay: effects it delivered, and events that
//! waited for one.

use super::PigeonClient;
use super::group_devices::submit_registered;
use super::snapshot::pending_active_capability_id;
use crate::Error;
use crate::client::ClientOutput;
use crate::group::{PigeonGroupPolicy, relay_capability_id};
use crate::identity::{IdentityPurpose, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::proto;

pub(super) fn stage_acknowledge_effects(
    acknowledgement: &proto::AcknowledgeEffects,
    candidate: &mut proto::ClientCheckpoint,
    output: &mut ClientOutput,
) -> Result<(), Error> {
    submit_registered(&acknowledgement.outbound_item_ids, candidate, output)?;
    let mut released_events = Vec::new();
    candidate.deferred_events.retain(|deferred| {
        if acknowledgement
            .outbound_item_ids
            .iter()
            .any(|id| id == &deferred.outbound_item_id)
        {
            if let Some(event) = deferred.event.clone() {
                released_events.push(event);
            }
            false
        } else {
            true
        }
    });
    candidate.pending_outbound.retain(|item| {
        !acknowledgement
            .outbound_item_ids
            .iter()
            .any(|id| id == &item.item_id)
    });
    candidate.pending_events.retain(|event| {
        !acknowledgement
            .event_ids
            .iter()
            .any(|id| id == &event.event_id)
    });
    output.events.extend(
        released_events
            .into_iter()
            .map(|inner| crate::client::AppEvent { inner }),
    );
    Ok(())
}

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Releases the events that waited for the group relay to accept this
    /// member's new capability. Returns whether there was anything to do.
    pub(super) fn stage_confirm_relay_authorization(
        &self,
        confirmation: &proto::ConfirmGroupRelayAuthorization,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let stored = candidate
            .groups
            .iter()
            .find(|stored| stored.group_id == confirmation.group_id)
            .ok_or(Error::InvalidKey)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        // An admin keeps its prior capability until its relay control lands, and
        // a former mailbox keeps its own. Confirming one releases nothing.
        let is_former =
            |former: &proto::FormerGroupMailbox| former.capability_id == confirmation.capability_id;
        if pending_active_capability_id(candidate, policy.group_id())
            == Some(confirmation.capability_id.as_slice())
            || stored.former_mailboxes.iter().any(is_former)
        {
            return Ok(false);
        }
        let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let capability_public_key = policy
            .member_capability_key(local_identity)
            .ok_or(Error::InvalidKey)?;
        let current_capability_id = relay_capability_id(
            *policy.group_id().as_bytes(),
            policy.coordination_id(),
            stored.epoch,
            policy.revision(),
            policy.roster_hash(),
            capability_public_key,
        );
        if confirmation.capability_id.as_slice() != current_capability_id {
            return Err(Error::InvalidSignature);
        }
        let mut released_events = Vec::new();
        candidate.deferred_events.retain(|deferred| {
            if deferred.group_id == confirmation.group_id
                && !deferred.release_capability_id.is_empty()
            {
                if let Some(event) = deferred.event.clone() {
                    released_events.push(event);
                }
                false
            } else {
                true
            }
        });
        output.events.extend(
            released_events
                .into_iter()
                .map(|inner| crate::client::AppEvent { inner }),
        );
        Ok(true)
    }
}
