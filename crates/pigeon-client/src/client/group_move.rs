// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Changing which relay serves a group: a move to another address of the same
//! relay, and a recovery to another relay when the old one stops ordering the
//! group's changes.

use pigeon_core::{Error as CoreError, SigningPublicKey, wire_proto as proto};

use super::{Client, ClientError, GroupError, new_uuid};
use crate::group_relay::plan::tls_endpoint;

impl Client {
    /// Moves a group to `relay_url`, another address of the relay that serves
    /// it now, whose coordinator key the host read there with
    /// [`crate::group_relay::coordinator_key`]. Only the owner can. A relay
    /// with another coordinator key cannot continue the group's order, so
    /// moving there takes [`Client::recover_group`].
    pub fn move_group(
        &mut self,
        group_id: &str,
        relay_url: &str,
        coordinator: SigningPublicKey,
    ) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        if state.owner_identity != self.public_identity().as_slice() {
            return Err(GroupError::NotPermitted.into());
        }
        check_group_relay(relay_url)?;
        if state.coordinator_public_key != coordinator.as_slice() {
            return Err(GroupError::OtherCoordinator.into());
        }
        self.change_group(
            state,
            proto::GroupPolicyChangeKind::RelayChanged,
            Vec::new(),
            relay_url.to_owned(),
        )
    }

    /// Moves a group to a different relay at `relay_url`, whose coordinator
    /// key the host read there, when the old one no longer orders its changes.
    /// Any admin can start it. More than half of the admins other than the
    /// owner must agree, which their devices do on their own. All of this
    /// travels as messages in the group, so it waits while the old relay
    /// cannot be reached at all.
    pub fn recover_group(
        &mut self,
        group_id: &str,
        relay_url: &str,
        coordinator: SigningPublicKey,
    ) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        check_group_relay(relay_url)?;
        let mut coordination_id = [0u8; 32];
        getrandom::getrandom(&mut coordination_id).expect("OS entropy source failed");
        let started = self.execute_proto(
            format!("recover-group:{}", new_uuid()),
            proto::client_command::Body::BeginGroupRecovery(proto::BeginGroupRecovery {
                group_id: state.group_id,
                replacement_relay_url: relay_url.to_owned(),
                replacement_coordination_id: coordination_id.to_vec(),
                replacement_coordinator_public_key: coordinator.to_vec(),
            }),
        );
        match started {
            Err(ClientError::Core(CoreError::InvalidSignature)) => {
                Err(GroupError::NotPermitted.into())
            }
            other => other,
        }
    }
}

fn check_group_relay(relay_url: &str) -> Result<(), ClientError> {
    match tls_endpoint(relay_url, "") {
        Some(_) => Ok(()),
        None => Err(GroupError::InvalidRelay.into()),
    }
}
