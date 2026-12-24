// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Upgrading a group of devices to a new group in which each person is one member
//! with all of their linked devices (ADR 0024).

use pigeon_core::{ClientCommand, GroupId, SigningPublicKey, wire_proto as proto};
use proto::GroupUpgradeStep as Step;

use super::group::members_hex;
use super::{Client, ClientError, GroupError, new_uuid};

/// Where a group stands with its upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupUpgradeStep {
    /// The group holds people already.
    NotNeeded,
    /// Only the owner can upgrade it, on a device of theirs that is in the group
    /// and reads linked devices.
    NotAllowed,
    /// This device can start.
    Ready,
    /// The owner agreed. It happens by itself once every member's app has answered.
    Started,
    /// Another group took this one's place, and nobody can write here any more.
    Upgraded,
}

/// See [`Client::group_upgrade`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupUpgrade {
    pub step: GroupUpgradeStep,
    /// On a device that can start or has started: the member ids of those whose app
    /// has not shown yet that it can follow, or has not answered. An app shows it
    /// with any message or receipt in the group.
    pub waiting_for: Vec<String>,
    /// The new group's id, or in the new group the old one's.
    pub other_group: Option<String>,
    /// Member ids in this group and not in the other one, while this device is in
    /// both.
    pub only_here: Vec<String>,
    /// This device started it, so [`Client::cancel_group_upgrade`] stops it.
    pub can_cancel: bool,
}

impl Client {
    /// Whether a group can be upgraded to one that holds people with all of their
    /// linked devices, and how far that is. The user reads
    /// [`GroupUpgradeStep::Started`] as something to know about, because the group
    /// is about to be replaced.
    pub fn group_upgrade(&self, group_id: &str) -> Result<GroupUpgrade, ClientError> {
        let groups = self.snapshot()?.groups;
        let find = |id: &[u8]| groups.iter().find(|state| state.group_id == id);
        let state = hex::decode(group_id)
            .ok()
            .and_then(|id| find(&id))
            .ok_or_else(|| GroupError::UnknownGroup(group_id.to_owned()))?;
        let upgrade = state.upgrade.clone().unwrap_or_default();
        let step = match upgrade.step() {
            Step::NotNeeded => GroupUpgradeStep::NotNeeded,
            Step::Unspecified | Step::NotAllowed => GroupUpgradeStep::NotAllowed,
            Step::Ready => GroupUpgradeStep::Ready,
            Step::Started => GroupUpgradeStep::Started,
            Step::Upgraded => GroupUpgradeStep::Upgraded,
        };
        let only_here = find(&upgrade.other_group_id).map(|other| {
            let members = state.member_identities.iter();
            let left: Vec<_> = members
                .filter(|member| !other.member_identities.contains(member))
                .cloned()
                .collect();
            members_hex(&left)
        });
        Ok(GroupUpgrade {
            step,
            waiting_for: members_hex(&upgrade.waiting_identities),
            other_group: Some(upgrade.other_group_id)
                .filter(|id| !id.is_empty())
                .map(hex::encode),
            only_here: only_here.unwrap_or_default(),
            can_cancel: upgrade.is_own,
        })
    }

    /// The owner agrees to replace a group of devices with a new one that has the
    /// same name, people, and admins, and holds everyone's linked devices. Ask the
    /// user first: old messages stay in the old group, and nobody can write
    /// there afterwards.
    ///
    /// It happens once every member's app can follow and has answered, however long
    /// that takes. `coordinator` is the key of the group's relay, read with
    /// [`crate::group_relay::coordinator_key`]. Calling it again changes nothing.
    pub fn upgrade_group(
        &mut self,
        group_id: &str,
        coordinator: SigningPublicKey,
    ) -> Result<(), ClientError> {
        let id = self.id_of_active_group(group_id)?;
        if self.group_upgrade(group_id)?.step == GroupUpgradeStep::NotNeeded {
            return Err(ClientError::NotAllowed(
                "this group already keeps everyone's linked devices",
            ));
        }
        self.execute(ClientCommand::upgrade_group(
            format!("upgrade-group:{}", new_uuid()),
            id,
            coordinator,
        )?)
    }

    /// Stops an upgrade that this device started, if the new group is not made yet.
    pub fn cancel_group_upgrade(&mut self, group_id: &str) -> Result<(), ClientError> {
        let id = self.id_of_active_group(group_id)?;
        self.execute(ClientCommand::cancel_group_upgrade(
            format!("cancel-group-upgrade:{}", new_uuid()),
            id,
        )?)
    }

    fn id_of_active_group(&self, group_id: &str) -> Result<GroupId, ClientError> {
        let id = self.active_group(group_id)?.group_id;
        let id = <[u8; 32]>::try_from(id).map_err(|_| pigeon_core::Error::InvalidKey)?;
        Ok(GroupId::from_bytes(id))
    }

    /// Goes on with upgrades that a locked key stopped. Every transaction does, and
    /// this one does nothing else.
    pub(super) fn resume_group_upgrades(&mut self) -> Result<(), ClientError> {
        let groups = self.snapshot()?.groups;
        let is_started = |state: &proto::GroupState| {
            let upgrade = state.upgrade.as_ref();
            upgrade.is_some_and(|upgrade| upgrade.step() == Step::Started)
        };
        if !groups.iter().any(is_started) {
            return Ok(());
        }
        self.execute(ClientCommand::acknowledge_effects(
            format!("resume-group-upgrades:{}", new_uuid()),
            Vec::new(),
            Vec::new(),
        )?)
    }
}

pub(super) fn is_upgraded(state: &proto::GroupState) -> bool {
    let upgrade = state.upgrade.as_ref();
    upgrade.is_some_and(|upgrade| upgrade.step() == Step::Upgraded)
}
