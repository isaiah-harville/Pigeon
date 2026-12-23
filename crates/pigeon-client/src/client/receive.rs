// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::wire_proto as proto;

use super::{Client, ClientError, Disposition, Received, now_ms};
use crate::route;
use crate::spool::Spool;
use crate::vault::VaultError;

/// What [`Client::receive_spool`] did with the spool's entries.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SpoolApplied {
    /// Entries the core consumed and the spool deleted.
    pub applied: u32,
    /// Entries the core could not take now; they stay for the next call.
    pub kept: u32,
}

impl Client {
    /// Applies one relay envelope (the base64-decoded `ciphertext` field).
    /// What it carried reaches the host through [`Client::next_event`];
    /// [`Received::disposition`] says whether the relay may delete its copy.
    pub fn receive(&mut self, frame: &[u8]) -> Received {
        let Ok(inbound) = route::inbound(frame, &self.mailbox_address()) else {
            return Received::Unusable;
        };
        let request_id = inbound.request_id;
        let applied = self.execute_proto(
            format!("pairwise-message:{request_id}"),
            proto::client_command::Body::ApplyInbound(proto::ApplyInbound {
                kind: proto::OutboundKind::Pairwise as i32,
                payload: inbound.payload,
                request_id,
                now_ms: now_ms(),
                former_mailbox: Vec::new(),
            }),
        );
        match applied {
            Ok(()) => {
                self.hasten_group_syncs();
                Received::Applied
            }
            Err(error) => {
                self.refused_for_keys |= error.needs_keys();
                Received::Refused(error)
            }
        }
    }

    /// Applies every spooled envelope, oldest first, through [`Client::receive`],
    /// and deletes each one the core consumed. Call it before the hub starts,
    /// so an entry applied before a crash replays inside the core's window of
    /// recent commands and yields no second event.
    pub fn receive_spool(&mut self, spool: &Spool) -> Result<SpoolApplied, ClientError> {
        let mut outcome = SpoolApplied::default();
        for entry in spool.entries().map_err(VaultError::from)? {
            match self.receive(&entry.envelope).disposition() {
                Disposition::Consumed => {
                    spool.remove(entry).map_err(VaultError::from)?;
                    outcome.applied += 1;
                }
                Disposition::Retry => outcome.kept += 1,
            }
        }
        Ok(outcome)
    }
}
