// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Several devices for one user in an app that has no accounts. One device shows
//! a QR code, the other scans it, and the two agree with a code that the user
//! types.

use pigeon_client::client;
use pigeon_core::MemberId;

use super::{MessagingClient, MessagingError};

/// What a device shows as a QR code.
#[derive(uniffi::Record, Clone, PartialEq, Eq)]
pub struct LinkOffer {
    /// Whoever sees it can try to link with this device, so show it on the screen
    /// only, and never log, copy, or send it.
    pub text: String,
    pub expires_at_ms: i64,
}

/// Where linking stands on this device.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct PendingLink {
    /// The other device's member id, or absent while nobody scanned this one's
    /// code.
    pub device: Option<String>,
    /// What the other device says it is called. Anyone can choose it, so say
    /// that it is a claim.
    pub name: String,
    pub step: LinkStep,
    /// When the link ends unless it is done.
    pub expires_at_ms: i64,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum LinkStep {
    /// The other device has not answered yet.
    Connecting,
    /// On the device that scanned: show this code, and ask the user to type it
    /// on the other one.
    ShowCode { code: String },
    /// On the device that showed the QR code: ask for the code, for
    /// `enter_link_code`.
    EnterCode,
    /// On the device the user had: ask whether to link the other one, for
    /// `confirm_link`.
    Confirm,
    /// On the new device: the other one asks its user to confirm. On the device
    /// the user had: the new one is linked, and no relay has the notice that tells
    /// it so yet. Ask the user to keep the app open until then.
    Finishing,
}

/// One of this user's devices.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct LinkedDevice {
    /// Its member id.
    pub device: String,
    /// The display name the device was given.
    pub name: String,
    /// The device that linked it, or absent for the first one. That one may
    /// have been removed since.
    pub linked_by: Option<String>,
    pub is_this_device: bool,
}

/// What removing a device did, and what it could not do.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct Unlinked {
    /// The devices that were removed, the one asked for included.
    pub devices: Vec<String>,
    /// Groups that one of them stays in and reads for now, because no device of
    /// the user's can take it out. If it owns a group of devices, nobody can. Offer
    /// `upgrade_group`, which leaves it behind, if `group_upgrade` is `Ready`, and
    /// a new group if it is not. In any other group an admin can. The app of an
    /// admin who reads linked devices does it by itself once it hears, so tell the
    /// user to ask the others. A group of linked people is here if this user is no
    /// admin of it, or if the device is still a person of its own there.
    pub still_in_groups: Vec<String>,
    /// Contacts, by member id, whose app never said that it reads linked
    /// devices, because it is older or has not written since. It may go on
    /// writing to a removed device, so name them to the user.
    pub not_told: Vec<String>,
}

#[uniffi::export]
impl MessagingClient {
    /// Shows people who linked their devices as one person, and allows linking
    /// here. Call it only if your app shows `DevicesChanged`: a contact can add
    /// a device at any time, and the user must see it. Without it a contact's
    /// new device is a contact of its own. It stays on from then, so that this
    /// client goes on hearing which devices were removed. Calling it again does
    /// nothing.
    pub fn read_linked_devices(&self) -> Result<(), MessagingError> {
        self.change(client::Client::read_linked_devices)
    }

    /// Starts linking this new device to one the user already has. Show the
    /// text as a QR code. It works once, for five minutes, and calling this
    /// again replaces it. Refused for a device that has an account, is linked
    /// already, or was removed.
    pub fn offer_link(&self) -> Result<LinkOffer, MessagingError> {
        self.change(|client| {
            let offer = client.offer_link()?;
            Ok(LinkOffer {
                text: offer.text,
                expires_at_ms: offer.expires_at_ms,
            })
        })
    }

    /// Starts linking the new device whose QR code says `scanned`. Call it on a
    /// device the user already has. Nothing is linked before `confirm_link`. It
    /// ends a link that was under way.
    pub fn scan_link(&self, scanned: String) -> Result<(), MessagingError> {
        self.change(|client| client.scan_link(&scanned))
    }

    /// Starts linking a new device to this one, which the user already has, when
    /// this one cannot scan. Show the text as a QR code, for
    /// `scan_link_as_new` on the new device. It works once, for five minutes,
    /// and calling this again replaces it. Nothing is linked before
    /// `confirm_link`.
    pub fn offer_link_as_existing(&self) -> Result<LinkOffer, MessagingError> {
        self.change(|client| {
            let offer = client.offer_link_as_existing()?;
            Ok(LinkOffer {
                text: offer.text,
                expires_at_ms: offer.expires_at_ms,
            })
        })
    }

    /// Links this new device to the one whose QR code says `scanned`. The user
    /// types the code that this device shows on that one, and this one then joins
    /// that person and never another. Nothing is asked here, so call it only
    /// where the user sets up a new device. It ends a link that was under way.
    ///
    /// Refused for a device that has contacts, groups, or blocked people, has an account, is
    /// linked already, or was removed. A device in use links with `scan_link` or
    /// `offer_link`.
    pub fn scan_link_as_new(&self, scanned: String) -> Result<(), MessagingError> {
        self.change(|client| client.scan_link_as_new(&scanned))
    }

    /// Where linking stands, or absent when no device is being linked here. Ask
    /// again each time you have read the events. Once it is absent,
    /// `linked_devices` says whether the link worked.
    pub fn pending_link(&self) -> Result<Option<PendingLink>, MessagingError> {
        self.change(|client| Ok(client.pending_link()?.map(Into::into)))
    }

    /// Takes the code that the other device shows, on the one whose QR code was
    /// scanned. After three wrong ones the link is over. With the right one a
    /// new device agrees to be one of that person's, and never joins another
    /// person after that.
    pub fn enter_link_code(&self, code: String) -> Result<(), MessagingError> {
        self.change(|client| client.enter_link_code(&code))
    }

    /// The user confirmed that `device`, which `pending_link` named, is theirs.
    /// It becomes one of their devices, and every contact is told. Ask for the
    /// passcode or biometrics first. Refused before the code was typed.
    pub fn confirm_link(&self, device: String) -> Result<(), MessagingError> {
        let device = member(&device)?;
        self.change(|client| client.confirm_link(&device))
    }

    /// Ends the link that is under way, on either device, and tells the other
    /// one. Does nothing when there is none.
    pub fn cancel_link(&self) -> Result<(), MessagingError> {
        self.change(client::Client::cancel_link)
    }

    /// This user's devices, oldest first. Empty when this device is linked to
    /// no other, also after it was removed.
    pub fn linked_devices(&self) -> Result<Vec<LinkedDevice>, MessagingError> {
        self.read(|client| {
            let devices = client.linked_devices()?.into_iter();
            Ok(devices.map(Into::into).collect())
        })
    }

    /// Removes `device` from this user's devices for good, for a lost phone or
    /// one the user gives away. It can be this device. What `device` linked, and
    /// what those linked, goes with it, except for `keep`: a thief may have
    /// linked one, so ask which of them are still the user's. Contacts stop
    /// writing to a removed device once they hear.
    pub fn unlink_device(
        &self,
        device: String,
        keep: Vec<String>,
    ) -> Result<Unlinked, MessagingError> {
        let device = member(&device)?;
        let keep = keep
            .iter()
            .map(|id| member(id))
            .collect::<Result<Vec<_>, _>>()?;
        self.change(|client| Ok(client.unlink_device(&device, &keep)?.into()))
    }
}

pub(super) fn member(id: &str) -> Result<MemberId, MessagingError> {
    hex::decode(id)
        .ok()
        .and_then(|bytes| MemberId::from_bytes(&bytes).ok())
        .ok_or_else(|| MessagingError::Invalid {
            message: "a device is named by its member id, 96 hex digits".into(),
        })
}

pub(super) fn hex_id(id: &MemberId) -> String {
    hex::encode(id.as_bytes())
}

impl From<client::PendingLink> for PendingLink {
    fn from(pending: client::PendingLink) -> Self {
        Self {
            device: pending.device.as_ref().map(hex_id),
            name: pending.name,
            step: match pending.step {
                client::LinkStep::Connecting => LinkStep::Connecting,
                client::LinkStep::ShowCode(code) => LinkStep::ShowCode { code },
                client::LinkStep::EnterCode => LinkStep::EnterCode,
                client::LinkStep::Confirm => LinkStep::Confirm,
                client::LinkStep::Finishing => LinkStep::Finishing,
            },
            expires_at_ms: pending.expires_at_ms,
        }
    }
}

impl From<client::LinkedDevice> for LinkedDevice {
    fn from(device: client::LinkedDevice) -> Self {
        Self {
            device: hex_id(&device.device),
            name: device.name,
            linked_by: device.linked_by.as_ref().map(hex_id),
            is_this_device: device.is_this_device,
        }
    }
}

impl From<client::Unlinked> for Unlinked {
    fn from(unlinked: client::Unlinked) -> Self {
        Self {
            devices: unlinked.devices.iter().map(hex_id).collect(),
            still_in_groups: unlinked.still_in_groups,
            not_told: unlinked.not_told.iter().map(hex_id).collect(),
        }
    }
}
