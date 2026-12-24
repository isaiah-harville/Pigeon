// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a device signed about its person's devices, kept after the device is gone
//! and its links are forgotten. It proves that the device itself said that it
//! belongs to the person, and nothing about the person's other devices.

use super::{DeviceGraph, LinkError, SpokenDevices, spoken_transcript};
use crate::identity::{MemberId, SigningPublicKey};
use crate::wire::proto;

impl SpokenDevices {
    pub(crate) fn device_word(&self) -> proto::DeviceWord {
        let devices = self.devices.graph.shape();
        let (links, removed) = devices.to_proto();
        proto::DeviceWord {
            said_by: self.said_by.as_bytes().to_vec(),
            first_member_id: devices.first_device().as_bytes().to_vec(),
            links,
            removed,
            signature: self.signature.to_vec(),
        }
    }
}

/// The first device of the person whom the device with `key` said it belongs to.
pub(crate) fn person_named_by(
    word: &proto::DeviceWord,
    key: &SigningPublicKey,
) -> Result<MemberId, LinkError> {
    let device = MemberId::of(key);
    let devices = DeviceGraph::from_proto(&word.first_member_id, &word.links, &word.removed)?;
    if word.said_by != device.as_bytes() || !devices.current().contains(&device) {
        return Err(LinkError::NotCurrent);
    }
    let signature = super::spoken::read_signature(&word.signature)?;
    key.verify(&spoken_transcript(&device, &devices.digest()), &signature)
        .map_err(|_| LinkError::BadSignature)?;
    Ok(devices.first_device())
}
