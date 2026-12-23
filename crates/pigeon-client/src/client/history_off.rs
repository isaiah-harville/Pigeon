// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The client built without the `history` feature: it records nothing.

use pigeon_core::{MessageChange, PersonId, wire_proto as proto};

use super::{Client, ClientError};

/// Nothing is kept of any event.
pub(super) struct Observed;

impl Client {
    pub(super) fn observe(&self, _: &proto::AppEvent) -> Observed {
        Observed
    }

    pub(super) fn record(&mut self, _: Observed) -> Result<(), ClientError> {
        Ok(())
    }

    pub(super) fn execute_recorded(
        &mut self,
        command_id: String,
        body: proto::client_command::Body,
    ) -> Result<(), ClientError> {
        self.execute_proto(command_id, body)
    }

    pub(super) fn check_own_direct_change(
        &self,
        _: &PersonId,
        _: &str,
        _: MessageChange,
    ) -> Result<(), ClientError> {
        Ok(())
    }

    pub(super) fn check_own_group_change(
        &self,
        _: &[u8],
        _: &str,
        _: MessageChange,
    ) -> Result<(), ClientError> {
        Ok(())
    }

    pub(super) fn note_direct_read(
        &mut self,
        _: &PersonId,
        _: &[String],
    ) -> Result<(), ClientError> {
        Ok(())
    }

    pub(super) fn note_group_read(
        &mut self,
        _: &[u8],
        _: &[(String, String)],
    ) -> Result<(), ClientError> {
        Ok(())
    }

    pub(super) fn note_joined_contacts(&mut self) -> Result<(), ClientError> {
        Ok(())
    }

    pub(super) fn finish_sends(&mut self) -> Result<(), ClientError> {
        Ok(())
    }
}
