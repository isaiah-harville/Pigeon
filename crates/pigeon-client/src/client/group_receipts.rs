// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Delivery receipts for group messages. The core queues one for each message
//! it applies, and this sends a group's queue as one batch, on the schedule
//! the app uses. As in a 1:1 chat, nothing is receipted before the host
//! acknowledged it. The queue is in the checkpoint, so a client that closes
//! first sends it after it opens again.

use std::time::{Duration, Instant};

use pigeon_core::{wire_proto as proto, SigningPublicKey};

use super::{new_uuid, Client, ClientError};

/// Every receipt goes to the whole group, so a larger group waits longer and
/// what its relay stores grows with time, not with messages times members.
fn interval(members: usize) -> Duration {
    Duration::from_millis(500 * members as u64).max(Duration::from_secs(2))
}

impl Client {
    /// Lets the receipts an earlier run left behind go out at once.
    pub(super) fn schedule_kept_group_receipts(&mut self) -> Result<(), ClientError> {
        let now = Instant::now();
        let groups = self.snapshot()?.groups;
        self.receipts_due
            .extend(groups.into_iter().map(|group| (group.group_id, now)));
        Ok(())
    }

    /// Schedules the receipt for `event`, which the host just acknowledged, if
    /// it is another member's group message.
    pub(super) fn schedule_group_receipt(
        &mut self,
        event: &proto::AppEvent,
        groups: &[proto::GroupState],
    ) {
        let Some(group_id) = received_in(event, &self.public_identity()) else {
            return;
        };
        let members = groups
            .iter()
            .find(|group| group.group_id == *group_id)
            .map_or(0, |group| group.member_identities.len());
        self.receipts_due
            .entry(group_id.to_vec())
            .or_insert_with(|| Instant::now() + interval(members));
    }

    /// When [`Client::send_due_group_receipts`] next has work.
    pub(crate) fn next_group_receipts(&self) -> Option<Instant> {
        self.receipts_due.values().min().copied()
    }

    /// Sends the queued receipts of every group whose time has come by `now`.
    /// A group with messages the host has yet to acknowledge waits for that,
    /// and while the host's keys are locked every group waits for
    /// [`Client::keys_available`], so a locked device is not woken for nothing.
    pub(crate) fn send_due_group_receipts(&mut self, now: Instant) -> Result<(), ClientError> {
        let due: Vec<_> = self
            .receipts_due
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(group_id, _)| group_id.clone())
            .collect();
        if due.is_empty() {
            return Ok(());
        }
        let me = self.public_identity();
        let pending = self.snapshot()?.pending_events;
        for group_id in due {
            self.receipts_due.remove(&group_id);
            if pending
                .iter()
                .any(|event| received_in(event, &me) == Some(&group_id))
            {
                continue;
            }
            let sent = self.execute_proto(
                format!("flush-group-acks:{}", new_uuid()),
                proto::client_command::Body::FlushGroupAcknowledgements(
                    proto::FlushGroupAcknowledgements {
                        group_id: group_id.clone(),
                    },
                ),
            );
            match sent {
                Err(error) if error.needs_keys() => {
                    self.receipts_due.clear();
                    self.receipts_need_keys = true;
                    return Ok(());
                }
                Err(error) => {
                    self.receipts_due.insert(group_id, now + interval(0));
                    return Err(error);
                }
                Ok(()) => {}
            }
        }
        Ok(())
    }
}

/// The group in which another member sent the message `event` hands over.
fn received_in<'a>(event: &'a proto::AppEvent, me: &SigningPublicKey) -> Option<&'a Vec<u8>> {
    match &event.body {
        Some(proto::app_event::Body::GroupMessageReceived(received))
            if received.sender_identity != me.as_slice() =>
        {
            Some(&received.group_id)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_larger_group_waits_longer_and_none_less_than_two_seconds() {
        assert_eq!(interval(2), Duration::from_secs(2));
        assert_eq!(interval(4), Duration::from_secs(2));
        assert_eq!(interval(40), Duration::from_secs(20));
    }
}
