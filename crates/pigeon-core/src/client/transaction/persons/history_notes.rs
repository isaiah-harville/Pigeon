// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What two devices of one person tell each other about old messages. The
//! client decides what to say; this only keeps it inside the person.

use super::copies::own_devices_id;
use super::lists::Notices;
use super::own_account;
use super::sending::{FanOut, device_note};
use crate::Error;
use crate::client::ClientOutput;
use crate::client::transaction::PigeonClient;
use crate::directory::DirectoryError;
use crate::identity::{MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::proto;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Refuses a device that is not one of this user's own now.
    pub(super) fn stage_tell_device_of_history(
        &self,
        tell: &proto::TellDeviceOfHistory,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
        notices: &mut Notices,
    ) -> Result<(), Error> {
        let device = MemberId::from_bytes(&tell.member_id)?;
        let own = own_account(candidate)?.ok_or(DirectoryError::NoList)?;
        if !self.own_devices(candidate)?.contains(&device) {
            return Err(DirectoryError::NotOwnDevice.into());
        }
        let note = tell.note.clone().ok_or(Error::MalformedBundle)?;
        let fan_out = FanOut {
            id: &own_devices_id(&tell.note_id),
            payload: device_note(&tell.note_id, proto::device_note::Body::History(note)),
            person: own.digest(),
            devices: vec![device],
            conversation_id: "",
            own_relay_urls: &tell.own_relay_urls,
            must_reach_one: false,
        };
        self.stage_fan_out(fan_out, candidate, output, notices)
    }
}
