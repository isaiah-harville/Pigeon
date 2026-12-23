// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Which of a person's devices are older, and which of those listed count.
//! 1:1 chats and groups both ask here, so they give the same answer.

use std::collections::{BTreeMap, BTreeSet};

use super::DeviceList;
use crate::Error;
use crate::identity::MemberId;
use crate::wire::proto;

/// Devices of one account whose first sighting is kept, listed or not. A
/// directory that lists new keys without end cannot grow a person past it.
pub(crate) const MAX_REMEMBERED_DEVICES: usize = 32;

/// Before every list version, which start at 1.
const BEFORE_ANY_LIST: u64 = 0;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seniority {
    /// Per device, the list version it was first seen in, or
    /// [`BEFORE_ANY_LIST`]. Lower is older.
    pub(crate) first_seen: BTreeMap<MemberId, u64>,
    /// Added to a list's versions to compare them with `first_seen`. It rises
    /// when the directory starts its versions over under a new key.
    pub(crate) offset: u64,
    /// Who rejected each device.
    pub(crate) rejections: BTreeMap<MemberId, BTreeSet<MemberId>>,
}

impl Seniority {
    /// With nothing earlier to go by, the directory's word decides which device
    /// is older, except that the members in `known` are older than all.
    pub(crate) fn first(list: &DeviceList, known: impl IntoIterator<Item = MemberId>) -> Self {
        let mut first_seen: BTreeMap<_, _> = list
            .devices()
            .iter()
            .map(|device| (device.member_id(), device.added_version))
            .collect();
        first_seen.extend(known.into_iter().map(|member| (member, BEFORE_ANY_LIST)));
        Self {
            first_seen,
            ..Self::default()
        }
    }

    /// Takes `next`, which replaces a list of version `held`.
    pub(crate) fn take(&mut self, next: &DeviceList, held: u64) {
        for device in next.devices() {
            // A new device said to be older than the list already held was
            // missing from that list, so it counts as the newest.
            let first_seen = if device.added_version > held {
                device.added_version
            } else {
                next.version()
            };
            self.first_seen
                .entry(device.member_id())
                .or_insert(first_seen.saturating_add(self.offset));
        }
        self.forget_departed(next);
    }

    /// Takes the first list under a new key. Known devices keep their order,
    /// and every other device is newer than all of them.
    pub(crate) fn start_versions_over(&mut self, next: &DeviceList) {
        let ages: BTreeSet<_> = self.first_seen.values().copied().collect();
        for first_seen in self.first_seen.values_mut() {
            *first_seen = ages.range(..*first_seen).count() as u64;
        }
        self.offset = ages.len() as u64;
        for device in next.devices() {
            self.first_seen
                .entry(device.member_id())
                .or_insert(self.offset.saturating_add(device.added_version));
        }
        self.forget_departed(next);
    }

    /// Of the `listed` devices, oldest first, those that no older one of them
    /// rejected.
    pub(crate) fn effective(&self, listed: impl IntoIterator<Item = MemberId>) -> Vec<MemberId> {
        let mut listed: Vec<_> = listed.into_iter().collect();
        listed.sort_by_key(|device| (self.first_seen.get(device), *device));
        let mut effective: Vec<MemberId> = Vec::with_capacity(listed.len());
        for device in listed {
            let rejected = self.rejections.get(&device).is_some_and(|rejecters| {
                effective
                    .iter()
                    .any(|by| rejecters.contains(by) && self.is_older(by, &device))
            });
            if !rejected {
                effective.push(device);
            }
        }
        effective
    }

    pub(crate) fn is_older(&self, device: &MemberId, than: &MemberId) -> bool {
        match (self.first_seen.get(device), self.first_seen.get(than)) {
            (Some(device), Some(than)) => device < than,
            _ => false,
        }
    }

    pub(crate) fn reject(&mut self, device: MemberId, by: MemberId) {
        self.rejections.entry(device).or_default().insert(by);
    }

    pub(crate) fn seen_to_proto(&self) -> Vec<proto::SeenDevice> {
        self.first_seen
            .iter()
            .map(|(device, first_seen)| proto::SeenDevice {
                member_id: device.as_bytes().to_vec(),
                first_seen: *first_seen,
            })
            .collect()
    }

    pub(crate) fn rejections_to_proto(&self) -> Vec<proto::DeviceRejection> {
        self.rejections
            .iter()
            .flat_map(|(device, rejecters)| {
                rejecters.iter().map(|by| proto::DeviceRejection {
                    member_id: device.as_bytes().to_vec(),
                    rejected_by: by.as_bytes().to_vec(),
                })
            })
            .collect()
    }

    pub(crate) fn from_proto(
        seen: &[proto::SeenDevice],
        rejected: &[proto::DeviceRejection],
        offset: u64,
    ) -> Result<Self, Error> {
        let first_seen = seen
            .iter()
            .map(|seen| Ok((MemberId::from_bytes(&seen.member_id)?, seen.first_seen)))
            .collect::<Result<_, Error>>()?;
        let mut rejections: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for rejection in rejected {
            rejections
                .entry(MemberId::from_bytes(&rejection.member_id)?)
                .or_default()
                .insert(MemberId::from_bytes(&rejection.rejected_by)?);
        }
        Ok(Self {
            first_seen,
            offset,
            rejections,
        })
    }

    /// Forgets the newest devices that left once there are too many, so a
    /// device that comes back is still as old as it was.
    fn forget_departed(&mut self, list: &DeviceList) {
        let listed: BTreeSet<_> = list
            .devices()
            .iter()
            .map(|device| device.member_id())
            .collect();
        let mut departed: Vec<_> = self
            .first_seen
            .iter()
            .filter(|(device, _)| !listed.contains(device))
            .map(|(device, first_seen)| (*first_seen, *device))
            .collect();
        departed.sort_unstable();
        while self.first_seen.len() > MAX_REMEMBERED_DEVICES {
            let Some((_, device)) = departed.pop() else {
                return;
            };
            self.first_seen.remove(&device);
            self.rejections.remove(&device);
            self.rejections.retain(|_, rejecters| {
                rejecters.remove(&device);
                !rejecters.is_empty()
            });
        }
    }
}
