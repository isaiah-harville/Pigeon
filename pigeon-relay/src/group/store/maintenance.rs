// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::collections::HashSet;

use super::{Config, Store, StoredGroup, CAPABILITY_ID_BYTES, GROUP_ID_BYTES};
use crate::durable::{fail_stop, DurableError, GroupRecord};

impl Store {
    pub fn reader_keys(
        &self,
        coordination_id: &[u8; GROUP_ID_BYTES],
    ) -> Vec<[u8; CAPABILITY_ID_BYTES]> {
        self.groups
            .get(coordination_id)
            .map(|group| {
                group
                    .capabilities
                    .iter()
                    .filter_map(|(key, capability)| capability.can_read.then_some(*key))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether a reader has entries past its cursor or a dissolution made
    /// since `since` to fetch, or `None` if it no longer reads the group.
    pub fn unread(
        &self,
        coordination_id: &[u8; GROUP_ID_BYTES],
        reader: &[u8; CAPABILITY_ID_BYTES],
        since: u64,
    ) -> Option<bool> {
        let group = self.groups.get(coordination_id)?;
        let reader = group
            .capabilities
            .get(reader)
            .filter(|reader| reader.can_read)?;
        let has_entries = group
            .entries
            .back()
            .is_some_and(|entry| entry.sequence > reader.cursor);
        Some(has_entries || group.revoked_at.is_some_and(|revoked| revoked >= since))
    }

    pub fn expire(&mut self, cutoff: u64) {
        let mut freed = 0;
        for group in self.groups.values_mut() {
            while group
                .entries
                .front()
                .is_some_and(|entry| entry.timestamp < cutoff)
            {
                if let Some(entry) = group.entries.pop_front() {
                    freed += entry.ciphertext.len();
                }
            }
        }
        self.total_bytes = self.total_bytes.saturating_sub(freed);
    }

    pub fn expire_at(&mut self, now: u64) {
        let cutoff = now.saturating_sub(self.config.ttl_secs);
        if let Err(error) = self.journal.expire(cutoff) {
            fail_stop(error);
        }
        self.expire(cutoff);
        let expired = self
            .groups
            .iter()
            .filter_map(|(id, group)| {
                group
                    .revoked_at
                    .is_some_and(|at| at < cutoff)
                    .then_some(*id)
            })
            .collect::<Vec<_>>();
        for id in expired {
            self.groups.remove(&id);
        }
        let pruned = self
            .groups
            .iter_mut()
            .filter_map(|(id, group)| group.prune_replaced(now, &self.config).then_some(*id))
            .collect::<Vec<_>>();
        for id in pruned {
            self.persist_authorization(id);
        }
        let inactive = self
            .groups
            .iter()
            .filter_map(|(id, group)| {
                (group.revoked_at.is_none()
                    && now.saturating_sub(group.last_activity_at) > self.config.lease_secs)
                    .then_some(*id)
            })
            .collect::<Vec<_>>();
        for id in inactive {
            self.journal
                .mark_inactive(&id)
                .unwrap_or_else(|error| fail_stop(error));
            self.groups.remove(&id);
        }
        let active_bytes = self
            .groups
            .values()
            .map(StoredGroup::ciphertext_bytes)
            .sum::<usize>();
        self.total_bytes = active_bytes.saturating_add(
            self.journal
                .inactive_ciphertext_bytes()
                .unwrap_or_else(|error| fail_stop(error)),
        );
    }

    #[cfg(test)]
    pub fn entry_count(&self, coordination_id: &[u8; GROUP_ID_BYTES]) -> usize {
        self.groups
            .get(coordination_id)
            .map_or(0, |group| group.entries.len())
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }
}

pub(super) fn validate_record(
    record: &GroupRecord,
    config: &Config,
    existing_bytes: usize,
) -> Result<(), DurableError> {
    if record.capabilities.is_empty()
        || record.capabilities.len() > config.max_capabilities_per_group
        || record.entries.len() > config.max_entries_per_group
        || record.next_sequence == 0
    {
        return Err(DurableError::Corrupt("invalid group bounds"));
    }
    let unique_ids = record
        .capabilities
        .iter()
        .map(|capability| capability.capability_id)
        .collect::<HashSet<_>>();
    let unique_keys = record
        .capabilities
        .iter()
        .map(|capability| capability.public_key)
        .collect::<HashSet<_>>();
    let last_sequence = record.next_sequence.saturating_sub(1);
    if unique_ids.len() != record.capabilities.len()
        || unique_keys.len() != record.capabilities.len()
        || !record.capabilities.iter().any(|capability| {
            capability.can_control
                && capability.public_key == record.permanent_controller_public_key
        })
        || record.capabilities.iter().any(|capability| {
            (!capability.can_append && !capability.can_read && !capability.can_control)
                || capability.cursor > last_sequence
        })
    {
        return Err(DurableError::Corrupt("invalid group capabilities"));
    }
    if record.replaced.len() > config.max_capabilities_per_group
        || record
            .replaced
            .iter()
            .any(|replaced| unique_ids.contains(&replaced.capability_id))
    {
        return Err(DurableError::Corrupt("invalid replaced capabilities"));
    }
    let mut prior = 0;
    let mut bytes = existing_bytes;
    for entry in &record.entries {
        if entry.sequence == 0
            || entry.sequence <= prior
            || entry.sequence >= record.next_sequence
            || entry.ciphertext.is_empty()
            || entry.ciphertext.len() > config.max_entry_bytes
        {
            return Err(DurableError::Corrupt("invalid group entry"));
        }
        prior = entry.sequence;
        bytes = bytes.saturating_add(entry.ciphertext.len());
        if bytes > config.max_total_bytes {
            return Err(DurableError::Corrupt("group bytes exceed configured limit"));
        }
    }
    Ok(())
}
