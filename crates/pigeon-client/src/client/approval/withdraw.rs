// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Taking back what a device was told of, once its approval ended. The list of
//! notes is saved with the end of the approval, so a crash forgets none.

use pigeon_core::{ClientCommand, MemberId};

use super::state::{Answer, Approvals, Request, Sent};
use super::{key, member};
use crate::client::{new_uuid, Client, ClientError};

impl Approvals {
    /// Notes that the approval in `request`, if any, ended.
    pub(super) fn end(&mut self, device: &str, request: &Request) {
        let Answer::Approved(sending) = &request.answer else {
            return;
        };
        self.take_back(device, &sending.unacknowledged);
    }

    pub(super) fn take_back(&mut self, device: &str, bundles: &[Sent]) {
        let notes: Vec<_> = bundles
            .iter()
            .flat_map(|sent| sent.note_ids.clone())
            .collect();
        if !notes.is_empty() {
            self.to_withdraw.push((device.to_owned(), notes));
        }
    }
}

impl Client {
    /// Takes back what no relay has yet. It asks the core itself, because it
    /// runs around every other command.
    pub(super) fn withdraw_notes(&mut self) -> Result<(), ClientError> {
        while let Some((device, notes)) = self.directory.approvals.to_withdraw.first().cloned() {
            let id = format!("history-withdraw:{}", new_uuid());
            let command = ClientCommand::withdraw_history_notes(id, member(&device)?, notes)?;
            self.core.execute(command)?;
            self.directory.approvals.to_withdraw.remove(0);
            self.save()?;
        }
        Ok(())
    }

    /// Ends the approval of `device`, which stays in the user's list of prompts.
    pub(super) fn end_approval(&mut self, device: &MemberId) {
        let approvals = &mut self.directory.approvals;
        if let Some(request) = approvals.requests.get(&key(device)).cloned() {
            approvals.end(&key(device), &request);
        }
    }
}
