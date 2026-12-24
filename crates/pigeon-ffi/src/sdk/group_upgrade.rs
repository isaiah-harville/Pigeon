// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Upgrading a group of devices to a new group in which each person is one member
//! with all of their linked devices.

use pigeon_client::client;

use super::groups::coordinator_key;
use super::{MessagingClient, MessagingError};

/// Where a group stands with its upgrade.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupUpgradeStep {
    /// The group holds people already.
    NotNeeded,
    /// Only the owner can upgrade it, on a device of theirs that is in the group
    /// and reads linked devices.
    NotAllowed,
    /// This device can start.
    Ready,
    /// The owner agreed. It happens by itself once every member's app has answered.
    /// Tell the user, because another group is about to take this one's place.
    Started,
    /// Another group took this one's place, and nobody can write here any more.
    Upgraded,
}

/// See `group_upgrade`.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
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
    /// This device started it, so `cancel_group_upgrade` stops it.
    pub can_cancel: bool,
}

#[uniffi::export]
impl MessagingClient {
    /// Whether a group can be upgraded to one that holds people with all of their
    /// linked devices, and how far that is. No event announces a change: read it
    /// after you have read the events.
    pub fn group_upgrade(&self, group_id: String) -> Result<GroupUpgrade, MessagingError> {
        let upgrade = self.read(|client| client.group_upgrade(&group_id))?;
        Ok(GroupUpgrade {
            step: match upgrade.step {
                client::GroupUpgradeStep::NotNeeded => GroupUpgradeStep::NotNeeded,
                client::GroupUpgradeStep::NotAllowed => GroupUpgradeStep::NotAllowed,
                client::GroupUpgradeStep::Ready => GroupUpgradeStep::Ready,
                client::GroupUpgradeStep::Started => GroupUpgradeStep::Started,
                client::GroupUpgradeStep::Upgraded => GroupUpgradeStep::Upgraded,
            },
            waiting_for: upgrade.waiting_for,
            other_group: upgrade.other_group,
            only_here: upgrade.only_here,
            can_cancel: upgrade.can_cancel,
        })
    }

    /// The owner agrees to replace a group of devices with a new one that has the
    /// same name, people, and admins, and holds everyone's linked devices. Ask the
    /// user first: old messages stay in the old group, and nobody can write
    /// there afterwards. It happens once every member's app can follow and has
    /// answered, however long that takes. Calling it again changes nothing.
    pub async fn upgrade_group(&self, group_id: String) -> Result<(), MessagingError> {
        let relay_url = self.read(|client| client.group(&group_id))?.relay_url;
        let coordinator = coordinator_key(relay_url, self.tls.clone()).await?;
        self.change(|client| client.upgrade_group(&group_id, coordinator))
    }

    /// Stops an upgrade that this device started, if the new group is not made yet.
    pub fn cancel_group_upgrade(&self, group_id: String) -> Result<(), MessagingError> {
        self.change(|client| client.cancel_group_upgrade(&group_id))
    }
}
