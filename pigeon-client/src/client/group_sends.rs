// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Group texts sent under an id the host chose. The core makes a group
//! message's own id, so the client keeps which one each chosen id got, and a
//! host that crashed before recording it can ask again.

use pigeon_core::wire_proto as proto;
use prost::Message;

use super::send::{message_id, retry_key};
use super::{Client, ClientError};
use crate::directory::GroupSend;

/// Sends remembered. A host asks again right after a crash, so only the
/// newest matter.
const MAX_SENDS: usize = 256;
const COMMAND: &str = "send-group-text:";

pub(super) fn group_send_command(id: &str) -> String {
    format!("{COMMAND}{}", retry_key(id))
}

impl Client {
    /// The message id of the group text already sent under `id`, if any. A
    /// crash may have come before the directory noted it; the core still has
    /// it then.
    pub(super) fn group_send(&self, id: &str) -> Result<Option<String>, ClientError> {
        let id = retry_key(&message_id(Some(id))?);
        let noted = self
            .directory
            .group_sends
            .iter()
            .find(|send| send.id == id)
            .map(|send| send.message_id.clone());
        if noted.is_some() {
            return Ok(noted);
        }
        Ok(self
            .pending_group_sends()?
            .into_iter()
            .find(|send| send.id == id)
            .map(|send| send.message_id))
    }

    pub(super) fn note_group_send(
        &mut self,
        id: &str,
        message_id: &str,
    ) -> Result<(), ClientError> {
        self.push_group_send(GroupSend {
            id: retry_key(id),
            message_id: message_id.to_owned(),
        });
        self.save()
    }

    /// Notes the sends a crash kept from the directory, before the host
    /// acknowledges their `Sent` events and the core forgets them.
    pub(super) fn note_group_sends(&mut self) -> Result<(), ClientError> {
        let missed: Vec<_> = self
            .pending_group_sends()?
            .into_iter()
            .filter(|send| !self.directory.group_sends.contains(send))
            .collect();
        if missed.is_empty() {
            return Ok(());
        }
        for send in missed {
            self.push_group_send(send);
        }
        self.save()
    }

    fn push_group_send(&mut self, send: GroupSend) {
        let sends = &mut self.directory.group_sends;
        if sends.len() >= MAX_SENDS {
            sends.remove(0);
        }
        sends.push(send);
    }

    fn pending_group_sends(&self) -> Result<Vec<GroupSend>, ClientError> {
        Ok(self
            .snapshot()?
            .pending_outbound
            .into_iter()
            .filter(|item| item.kind == proto::OutboundKind::GroupMessage as i32)
            .filter_map(|item| {
                let id = item.item_id.strip_prefix(COMMAND)?.to_owned();
                let sent =
                    proto::GroupApplicationCiphertext::decode(item.payload.as_slice()).ok()?;
                Some(GroupSend {
                    id,
                    message_id: hex::encode(sent.message_id),
                })
            })
            .collect())
    }
}
