// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::collections::{HashMap, HashSet, VecDeque};

use super::maintenance::validate_record;
use super::{
    CapabilityRegistration, CapabilityState, Config, GroupRegistration, RegisteredGroup, Store,
    StoreError, StoredGroup, GROUP_ID_BYTES,
};
use crate::durable::{
    fail_stop, CapabilityRecord, DurableError, GroupAuthorization, GroupJournal, ReplacedAt,
};

use crate::quota::{Budget, Demand};

impl Store {
    pub fn durable(
        config: Config,
        mut journal: GroupJournal,
        now: u64,
    ) -> Result<Self, DurableError> {
        let cutoff = now.saturating_sub(config.ttl_secs);
        journal.expire(cutoff)?;
        let ids = journal.active_groups(cutoff)?;
        let mut store = Self {
            config,
            groups: HashMap::new(),
            total_bytes: 0,
            journal,
        };
        if ids.len() > store.config.max_groups {
            return Err(DurableError::Corrupt(
                "group count exceeds configured limit",
            ));
        }
        for coordination_id in ids {
            let record = store.journal.load_group(&coordination_id, cutoff)?;
            validate_record(&record, &store.config, store.total_bytes)?;
            let group = StoredGroup::from_record(record);
            store.total_bytes += group.ciphertext_bytes();
            store.groups.insert(coordination_id, group);
        }
        let freed = store
            .groups
            .values_mut()
            .map(StoredGroup::collect_garbage)
            .sum::<usize>();
        store.total_bytes = store.total_bytes.saturating_sub(freed);
        store.total_bytes = store
            .total_bytes
            .saturating_add(store.journal.inactive_ciphertext_bytes()?);
        if store.total_bytes > store.config.max_total_bytes {
            return Err(DurableError::Corrupt(
                "group ciphertext bytes exceed configured limit",
            ));
        }
        store.expire_at(now);
        Ok(store)
    }

    /// Writes a group's authorization state and cursors through to the journal
    /// before the caller releases the store lock.
    pub(super) fn persist_authorization(&mut self, coordination_id: [u8; GROUP_ID_BYTES]) {
        self.persist(coordination_id, None);
    }

    /// Like `persist_authorization`, after a new capability set replaced the
    /// group's.
    pub(super) fn persist_capabilities(
        &mut self,
        coordination_id: [u8; GROUP_ID_BYTES],
        capabilities: &[CapabilityRegistration],
    ) {
        self.persist(coordination_id, Some(capabilities));
    }

    fn persist(
        &mut self,
        coordination_id: [u8; GROUP_ID_BYTES],
        capabilities: Option<&[CapabilityRegistration]>,
    ) {
        let Some(group) = self.groups.get(&coordination_id) else {
            return;
        };
        let authorization = group.authorization();
        let capabilities = capabilities.map(|capabilities| group.records(capabilities));
        if let Err(error) = self.journal.sync_authorization(
            &coordination_id,
            &authorization,
            capabilities.as_deref(),
        ) {
            fail_stop(error);
        }
    }

    pub fn group_demand(&self) -> Demand {
        let limit = self.config.max_groups;
        Demand::new(Budget::Groups, self.groups.len(), limit, 1)
    }

    pub fn register_at(
        &mut self,
        registration: GroupRegistration,
        now: u64,
    ) -> Result<RegisteredGroup, StoreError> {
        self.expire_at(now);
        if registration.capabilities.is_empty()
            || registration.capabilities.len() > self.config.max_capabilities_per_group
        {
            return Err(StoreError::CapabilityLimit);
        }
        let unique_ids: HashSet<_> = registration
            .capabilities
            .iter()
            .map(|capability| capability.capability_id)
            .collect();
        let unique_keys: HashSet<_> = registration
            .capabilities
            .iter()
            .map(|capability| capability.public_key)
            .collect();
        if unique_ids.len() != registration.capabilities.len()
            || unique_keys.len() != registration.capabilities.len()
            || !registration
                .capabilities
                .iter()
                .any(|capability| capability.can_append)
            || !registration
                .capabilities
                .iter()
                .any(|capability| capability.can_read)
            || !registration
                .capabilities
                .iter()
                .any(|capability| capability.can_control)
            || registration.capabilities.iter().any(|capability| {
                !capability.can_append && !capability.can_read && !capability.can_control
            })
        {
            return Err(StoreError::InvalidRegistration);
        }
        let has_permanent_controller = registration.capabilities.iter().any(|capability| {
            capability.can_control
                && capability.public_key == registration.permanent_controller_public_key
        });
        if !has_permanent_controller {
            return Err(StoreError::InvalidRegistration);
        }
        if let Some(existing) = self.groups.get(&registration.coordination_id) {
            if existing.matches_registration(
                &registration.capabilities,
                registration.permanent_controller_public_key,
                registration.authorization_generation,
            ) {
                return Ok(RegisteredGroup {
                    coordination_id: registration.coordination_id,
                    capabilities: registration.capabilities,
                });
            }
            return Err(StoreError::AlreadyRegistered);
        }
        if self.contains_group(&registration.coordination_id) {
            let inactive = self
                .journal
                .inactive_group(&registration.coordination_id)
                .unwrap_or_else(|error| fail_stop(error));
            if inactive.is_some_and(|record| {
                record.revoked_at.is_none()
                    && StoredGroup::from_record(record).matches_registration(
                        &registration.capabilities,
                        registration.permanent_controller_public_key,
                        registration.authorization_generation,
                    )
            }) {
                return Ok(RegisteredGroup {
                    coordination_id: registration.coordination_id,
                    capabilities: registration.capabilities,
                });
            }
            return Err(StoreError::AlreadyRegistered);
        }
        let retired_controller = self
            .journal
            .retired_controller(&registration.coordination_id)
            .unwrap_or_else(|error| fail_stop(error));
        if retired_controller.is_some_and(|(key, terminal)| {
            terminal || key != registration.permanent_controller_public_key
        }) {
            return Err(StoreError::AlreadyRegistered);
        }
        if self.groups.len() >= self.config.max_groups {
            return Err(StoreError::AtCapacity);
        }
        let capabilities = registration
            .capabilities
            .iter()
            .map(|capability| {
                (
                    capability.capability_id,
                    CapabilityState {
                        key: capability.public_key.digest(),
                        can_append: capability.can_append,
                        can_read: capability.can_read,
                        can_control: capability.can_control,
                        cursor: 0,
                    },
                )
            })
            .collect();
        let group = StoredGroup {
            capabilities,
            replaced: HashMap::new(),
            permanent_controller: registration.permanent_controller_public_key.digest(),
            authorization_generation: registration.authorization_generation,
            entries: VecDeque::new(),
            next_sequence: 1,
            revoked_at: None,
            registered_at: now,
            last_activity_at: now,
            coordinator_active: false,
        };
        if let Err(error) = self.journal.register(
            &registration.coordination_id,
            &registration.permanent_controller_public_key,
            &group.authorization(),
            &group.records(&registration.capabilities),
        ) {
            fail_stop(error);
        }
        self.groups.insert(registration.coordination_id, group);
        Ok(RegisteredGroup {
            coordination_id: registration.coordination_id,
            capabilities: registration.capabilities,
        })
    }
}

impl StoredGroup {
    fn authorization(&self) -> GroupAuthorization {
        GroupAuthorization {
            authorization_generation: self.authorization_generation,
            next_sequence: self.next_sequence,
            revoked_at: self.revoked_at,
            registered_at: self.registered_at,
            last_activity_at: self.last_activity_at,
            coordinator_active: self.coordinator_active,
            cursors: self
                .capabilities
                .iter()
                .map(|(capability_id, state)| (*capability_id, state.cursor))
                .collect(),
            replaced: self
                .replaced
                .iter()
                .map(|(capability_id, replaced)| ReplacedAt {
                    capability_id: *capability_id,
                    replaced_at: replaced.replaced_at,
                    replaced_generation: replaced.replaced_generation,
                })
                .collect(),
            first_live_sequence: self
                .entries
                .front()
                .map_or(self.next_sequence, |entry| entry.sequence),
        }
    }

    fn records(&self, capabilities: &[CapabilityRegistration]) -> Vec<CapabilityRecord> {
        capabilities
            .iter()
            .map(|capability| CapabilityRecord {
                capability_id: capability.capability_id,
                public_key: capability.public_key,
                can_append: capability.can_append,
                can_read: capability.can_read,
                can_control: capability.can_control,
                cursor: self
                    .capabilities
                    .get(&capability.capability_id)
                    .map_or(0, |state| state.cursor),
            })
            .collect()
    }
}
