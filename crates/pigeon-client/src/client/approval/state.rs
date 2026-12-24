// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What this device remembers about giving old messages and getting them. It is
//! sealed with the contact directory.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::client::device_code::Nonce;
use crate::event::{HistoryDirection, HistoryTransfer};
use crate::history::handover::Cursor;

/// Names one approval's transfer, whose bundles count from 1.
pub(super) type TransferId = [u8; 16];

/// Per device, by member id in hex.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Approvals {
    /// What this device says it is. Set once the host asks for old messages.
    pub(super) label: Option<Label>,
    /// Older devices this one asked.
    #[serde(default)]
    pub(super) asked: BTreeMap<String, Asked>,
    /// Newer devices that asked this one.
    #[serde(default)]
    pub(super) requests: BTreeMap<String, Request>,
    /// Prompts to take away, by event id.
    #[serde(default)]
    pub(super) closed: Vec<(String, String)>,
    /// Notes to take back, by the device they are for.
    #[serde(default)]
    pub(super) to_withdraw: Vec<(String, Vec<String>)>,
}

impl Approvals {
    pub(super) fn is_empty(&self) -> bool {
        self.asked.is_empty() && self.requests.is_empty() && self.to_withdraw.is_empty()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Label {
    pub(super) name: String,
    pub(super) model: String,
}

/// A device's word on where a transfer stands, and whether the host has it.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Tally {
    pub(super) messages: u64,
    pub(super) is_finished: bool,
    /// What the host acknowledged last.
    pub(super) reported: Option<(u64, bool)>,
}

impl Tally {
    pub(super) fn current(&self) -> (u64, bool) {
        (self.messages, self.is_finished)
    }

    pub(super) fn transfer(&self, device: String, direction: HistoryDirection) -> HistoryTransfer {
        HistoryTransfer {
            device,
            direction,
            messages: self.messages,
            is_finished: self.is_finished,
        }
    }
}

/// This device, as the new one, asked an older one.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Asked {
    /// The list version that added this device, for the older one's reason in
    /// [`Request::added_version`].
    pub(super) own_added_version: Option<u64>,
    pub(super) nonce: Nonce,
    /// The older device's nonce. This device reveals its own for the first one
    /// only.
    pub(super) challenge: Option<Nonce>,
    /// Challenges that made this device start over.
    pub(super) tries: Tries,
    /// When this device last asked, or heard from the older one.
    pub(super) asked_at_ms: i64,
    pub(super) is_code_reported: bool,
    /// The transfer that the rest is about.
    pub(super) transfer: TransferId,
    /// Transfers before it, oldest first.
    pub(super) ended: Vec<TransferId>,
    /// Bundles still to fetch, with no gap after `taken`.
    pub(super) waiting: BTreeMap<u64, Waiting>,
    /// The last bundle in history, and the last one the older device was told
    /// of.
    pub(super) taken: u64,
    pub(super) told_taken: u64,
    pub(super) tally: Tally,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Waiting {
    /// An encoded [`Attachment`](crate::attachment::Attachment).
    pub(super) entries: Vec<u8>,
    pub(super) key: Zeroizing<Vec<u8>>,
    pub(super) is_last: bool,
}

/// A newer device asked this one.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Request {
    pub(super) label: Label,
    /// The list version that added it. One added again has another.
    pub(super) added_version: u64,
    pub(super) commitment: [u8; 32],
    pub(super) tries: Tries,
    pub(super) challenge: Nonce,
    /// The new device's nonce, once it opened the commitment.
    pub(super) nonce: Option<Nonce>,
    pub(super) asked_at_ms: i64,
    pub(super) is_reported: bool,
    pub(super) answer: Answer,
}

/// How often another device made this one start over lately. Each is one chance
/// to show the code of another device, and the user may see nothing of it.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Tries {
    pub(super) since_ms: i64,
    pub(super) count: u32,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Answer {
    Waiting,
    NotNow,
    /// The user answered on another of their devices.
    Elsewhere,
    Approved(Box<Sending>),
}

/// The transfer to a device the user approved.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Sending {
    pub(super) id: TransferId,
    /// Made for this transfer. Emptied when it ends.
    pub(super) key: Zeroizing<Vec<u8>>,
    /// Rows after this one were written since the approval.
    pub(super) since: i64,
    pub(super) cursor: Cursor,
    /// Of the last bundle made.
    pub(super) sequence: u64,
    pub(super) is_last_made: bool,
    /// Bundles the new device does not have yet, oldest first.
    pub(super) unacknowledged: Vec<Sent>,
    pub(super) bytes: u64,
    /// Bundles made again since the new device last took one.
    pub(super) made_again: u32,
    pub(super) tally: Tally,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Sent {
    pub(super) sequence: u64,
    /// An encoded [`Attachment`](crate::attachment::Attachment).
    pub(super) entries: Vec<u8>,
    /// Where it started, to make it again when its relay lost it.
    pub(super) from: Cursor,
    pub(super) messages: u64,
    pub(super) is_last: bool,
    pub(super) told_at_ms: Option<i64>,
    /// The notes that told of it.
    pub(super) note_ids: Vec<String>,
}

#[cfg(test)]
impl crate::client::Client {
    /// As if this device had told of its bundles a day ago.
    pub(in crate::client) fn a_day_passes_for_bundles(&mut self) {
        for request in self.directory.approvals.requests.values_mut() {
            if let Answer::Approved(sending) = &mut request.answer {
                for sent in &mut sending.unacknowledged {
                    sent.told_at_ms = Some(0);
                }
            }
        }
    }
    pub(in crate::client) fn transfer_to_newer_device(&self) -> Vec<u8> {
        let requests = self.directory.approvals.requests.values();
        let mut sending = requests.filter_map(|request| match &request.answer {
            Answer::Approved(sending) => Some(sending.id.to_vec()),
            _ => None,
        });
        sending.next().expect("a transfer")
    }
}
