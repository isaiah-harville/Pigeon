// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What this device remembers about linking. It is sealed with the contact
//! directory.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::notice::Notices;
use crate::client::device_code::Nonce;

pub(super) type Secret = [u8; 32];

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Linking {
    /// Whether the host shows people with linked devices. Never turned off.
    #[serde(default)]
    pub(in crate::client) is_on: bool,
    pub(super) attempt: Option<Attempt>,
    /// What devices linked here still have to be told, by member id.
    pub(super) owed: BTreeMap<String, Vec<Owed>>,
    pub(super) groups: BTreeMap<String, GroupLeaves>,
    #[serde(default)]
    pub(super) notices: Notices,
}

/// Someone the user knows, to tell a newly linked device of.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Owed {
    /// By member id.
    Contact(String),
    /// By conversation id.
    Blocked(String),
}

/// What this device still does, or did once, about linked devices in a group.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct GroupLeaves {
    /// The user's own devices that were an admin here once. What an admin
    /// changes about them later stands.
    pub(super) settled: BTreeSet<String>,
    /// The user's own devices this one invited.
    pub(super) invited: BTreeSet<String>,
    /// Devices that are not their person's any more, and those of someone whom
    /// the user took out with another device.
    pub(super) to_remove: BTreeSet<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Attempt {
    pub(super) id: String,
    pub(super) expires_at_ms: i64,
    pub(super) side: Side,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Side {
    New(Box<Offer>),
    /// This device is one the user already has, and shows a QR code. No new
    /// device scanned it yet.
    Waiting(Secret),
    Existing(Box<Scan>),
}

/// This device is the new one. It shows a QR code, or it scanned one.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Offer {
    pub(super) secret: Secret,
    /// The device whose QR code this one scanned. Only that one is answered.
    pub(super) scanned: Option<Scanned>,
    /// The first device that had the secret. No other one is answered.
    pub(super) linker: Option<Linker>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Scanned {
    pub(super) device: String,
    pub(super) name: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Linker {
    pub(super) device: String,
    pub(super) name: String,
    /// The first device of the person to join.
    pub(super) first: String,
    pub(super) commitment: [u8; 32],
    pub(super) challenge: Nonce,
    /// The nonce the other device committed to, once it opened that.
    pub(super) revealed: Option<Nonce>,
    pub(super) wrong_codes: u32,
    pub(super) agreed: bool,
}

/// This device links a new one, which it met through a QR code of either.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Scan {
    pub(super) device: String,
    pub(super) name: String,
    pub(super) card: Vec<u8>,
    pub(super) first: String,
    pub(super) nonce: Nonce,
    /// The new device's nonce. This device opens its commitment for one only.
    pub(super) challenge: Option<Nonce>,
    /// The new device's signature, once the user typed the code.
    pub(super) consent: Option<Vec<u8>>,
    /// Set if this device showed the QR code, so the code is typed here.
    pub(super) typing: Option<Typing>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Typing {
    pub(super) secret: Secret,
    pub(super) wrong_codes: u32,
    pub(super) is_right: bool,
}

impl Attempt {
    /// The other device, once there is one.
    pub(super) fn other(&self) -> Option<&str> {
        match &self.side {
            Side::New(offer) => offer
                .linker
                .as_ref()
                .map(|linker| &linker.device)
                .or(offer.scanned.as_ref().map(|scanned| &scanned.device))
                .map(String::as_str),
            Side::Waiting(_) => None,
            Side::Existing(scan) => Some(&scan.device),
        }
    }

    /// Whether only the other device can still end this one, by saying so.
    pub(super) fn waits_for_other(&self) -> bool {
        match &self.side {
            Side::New(offer) => offer.linker.as_ref().is_some_and(|linker| linker.agreed),
            Side::Waiting(_) | Side::Existing(_) => false,
        }
    }
}

#[cfg(test)]
impl crate::client::Client {
    pub(in crate::client) fn link_time_is_up(&mut self) {
        if let Some(attempt) = &mut self.directory.linking.attempt {
            attempt.expires_at_ms = 0;
        }
    }
}
