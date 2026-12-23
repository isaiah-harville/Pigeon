// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Old messages for a new device, once the user approves it on an older one.

use pigeon_client::client;
use pigeon_core::MemberId;

use crate::sdk::{HistoryTransfer, MessagingClient, MessagingError};

/// A newer device of this user's that asked for old messages.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct DeviceApproval {
    /// Its member id.
    pub device: String,
    /// What the new device says it is called. Anyone who can sign in can choose
    /// it, so say that it is a claim.
    pub name: String,
    pub model: String,
    /// When it asked, by this device's clock.
    pub asked_at_ms: i64,
    /// The same code is on the new device's screen when the two talk to each
    /// other. Absent until the new device answered: offer no way to approve
    /// before that.
    pub code: Option<String>,
    pub status: ApprovalStatus,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalStatus {
    /// The user has not answered. It never turns into an approval.
    Waiting,
    /// The user said not now. They can still approve it.
    NotNow,
    /// The user answered on another of their devices.
    AnsweredElsewhere,
}

/// The code this device shows for an older one it asked for old messages.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct HistoryCode {
    /// The older device's member id.
    pub device: String,
    /// The older device's name on the device list.
    pub name: String,
    /// Absent until the older device was open and answered.
    pub code: Option<String>,
}

#[uniffi::export]
impl MessagingClient {
    /// Asks this user's older devices for old messages, as a device called
    /// `name` of the kind `model`. Call it on a device where the user signed in,
    /// after you turned history on, and at each launch if you like. Each older
    /// device then asks the user, and sends nothing unless they approve.
    pub fn ask_for_old_messages(&self, name: String, model: String) -> Result<(), MessagingError> {
        self.change(|client| client.ask_for_old_messages(&name, &model))
    }

    /// The codes to show on this device while it waits for old messages, one for
    /// each older device it asked, oldest first. Empty when it waits for none.
    pub fn history_codes(&self) -> Result<Vec<HistoryCode>, MessagingError> {
        self.read(|client| {
            Ok(client
                .history_codes()?
                .into_iter()
                .map(Into::into)
                .collect())
        })
    }

    /// Newer devices that want old messages and were not approved here, also
    /// those the user said "not now" to.
    pub fn pending_approvals(&self) -> Result<Vec<DeviceApproval>, MessagingError> {
        self.read(|client| {
            let approvals = client.pending_approvals()?.into_iter();
            Ok(approvals.map(Into::into).collect())
        })
    }

    /// The user compared the codes and says that `device` is theirs: sends it
    /// the messages this device holds. `code` is the one your prompt showed, so
    /// an approval is never for a device the user did not see. Fails with
    /// `DeviceListTooOld` unless you applied this user's own device list in the
    /// last ten minutes: fetch it, apply it, and approve again.
    pub fn approve_history(&self, device: String, code: String) -> Result<(), MessagingError> {
        let device = member(&device)?;
        self.change(|client| client.approve_history(&device, &code))
    }

    /// "Not now", also for a device that was approved: sends it nothing, or
    /// nothing more. For a device that is not the user's, call `reject_device`.
    pub fn decline_history(&self, device: String) -> Result<(), MessagingError> {
        let device = member(&device)?;
        self.change(|client| client.decline_history(&device))
    }

    /// How far old messages have come, to and from each device.
    pub fn history_transfers(&self) -> Result<Vec<HistoryTransfer>, MessagingError> {
        self.read(|client| {
            let transfers = client.history_transfers()?.into_iter();
            Ok(transfers.map(Into::into).collect())
        })
    }
}

fn member(id: &str) -> Result<MemberId, MessagingError> {
    hex::decode(id)
        .ok()
        .and_then(|bytes| MemberId::from_bytes(&bytes).ok())
        .ok_or_else(|| MessagingError::Invalid {
            message: "a device is named by its member id, 96 hex digits".into(),
        })
}

fn hex_id(id: &MemberId) -> String {
    hex::encode(id.as_bytes())
}

impl From<client::DeviceApproval> for DeviceApproval {
    fn from(approval: client::DeviceApproval) -> Self {
        Self {
            device: hex_id(&approval.device),
            name: approval.name,
            model: approval.model,
            asked_at_ms: approval.asked_at_ms,
            code: approval.code,
            status: match approval.status {
                client::ApprovalStatus::Waiting => ApprovalStatus::Waiting,
                client::ApprovalStatus::NotNow => ApprovalStatus::NotNow,
                client::ApprovalStatus::AnsweredElsewhere => ApprovalStatus::AnsweredElsewhere,
            },
        }
    }
}

impl From<client::HistoryCode> for HistoryCode {
    fn from(code: client::HistoryCode) -> Self {
        Self {
            device: hex_id(&code.device),
            name: code.name,
            code: code.code,
        }
    }
}
