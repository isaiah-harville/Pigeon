// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Raw core access for the end-to-end harness, behind the `harness` feature.
//! Nothing a host ships may depend on it.

use pigeon_core::{wire_proto as proto, ClientCommand, ClientOutput};

use super::{Client, ClientError};

impl Client {
    /// The core's read-only projection.
    pub fn core_snapshot(&self) -> Result<proto::ClientSnapshot, ClientError> {
        self.snapshot()
    }

    /// Runs one core command, as a host with direct core access would.
    pub fn execute_core(&mut self, command: ClientCommand) -> Result<ClientOutput, ClientError> {
        Ok(self.core.execute(command)?)
    }
}
