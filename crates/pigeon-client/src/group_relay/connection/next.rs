// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a connection asks the relay next.

use super::{Connection, Operation};

impl Connection {
    /// The next request to send, which becomes the one in flight, or `None`
    /// while one is in flight or before authentication. With nothing queued,
    /// a message fetch and a coordinator fetch follow a new session or a
    /// `wake`.
    pub fn next(&mut self) -> Option<Operation> {
        if !self.ready || self.awaiting.is_some() {
            return None;
        }
        if self.target.is_former {
            return self.next_message_fetch();
        }
        let is_order_only = self.catching_up() || self.target.is_held;
        if !self.quiet_and_live || is_order_only {
            self.retire_live();
        }
        if is_order_only {
            return self.next_in_order();
        }
        if self.queue.is_empty() {
            let after_connect = !self.fetched_after_connect;
            self.fetched_after_connect = true;
            if after_connect || std::mem::take(&mut self.needs_message_fetch) {
                self.queue.push_back(Operation::FetchMessages);
            }
            if after_connect || std::mem::take(&mut self.needs_coordinator_fetch) {
                self.queue.push_back(Operation::FetchCoordinator(
                    self.target.coordinator_sequence,
                ));
            }
        }
        let operation = self.queue.pop_front()?;
        if let Operation::Effect(effect) = &operation {
            if effect.is_live() {
                self.spent.insert(effect.id.clone());
            }
        }
        self.awaiting = Some(operation.clone());
        Some(operation)
    }

    /// The next request of a session on a mailbox the group left. It reads the
    /// messages in it, and nothing else: its order is over for this member. The
    /// relay gives them to a current capability only.
    fn next_message_fetch(&mut self) -> Option<Operation> {
        self.retire_live();
        self.queue.retain(|operation| {
            matches!(operation, Operation::FetchMessages | Operation::Advance(_))
        });
        if self.catching_up() {
            return None;
        }
        let after_connect = !std::mem::replace(&mut self.fetched_after_connect, true);
        let is_due = std::mem::take(&mut self.needs_message_fetch) || after_connect;
        if self.queue.is_empty() && is_due {
            self.queue.push_back(Operation::FetchMessages);
        }
        let operation = self.queue.pop_front()?;
        self.awaiting = Some(operation.clone());
        Some(operation)
    }

    /// The next coordinator fetch of a session that only catches up, or whose
    /// group is held. Queued effects wait for the group's current capability, or
    /// for the end of the hold.
    fn next_in_order(&mut self) -> Option<Operation> {
        let operation = if std::mem::replace(&mut self.fetched_after_connect, true) {
            let index = self
                .queue
                .iter()
                .position(|operation| matches!(operation, Operation::FetchCoordinator(_)))?;
            self.queue.remove(index)?
        } else {
            Operation::FetchCoordinator(self.target.coordinator_sequence)
        };
        self.awaiting = Some(operation.clone());
        Some(operation)
    }
}
