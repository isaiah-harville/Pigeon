// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::ClientCommand;
use crate::Error;
use crate::identity::MemberId;
use crate::wire::proto;

impl ClientCommand {
    /// States that this device belongs to `account` of the pinned directory.
    pub fn set_own_account(
        command_id: impl Into<String>,
        account: impl Into<String>,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::SetOwnAccount(proto::SetOwnAccount {
                account: account.into(),
            }),
        )
    }

    /// Applies an encoded `SignedDeviceList`. `vouched` is the member the host
    /// vouched for under the account before it had a list, if any. `now_ms` is
    /// when the host fetched it.
    pub fn apply_device_list(
        command_id: impl Into<String>,
        signed_list: Vec<u8>,
        vouched: Option<MemberId>,
        now_ms: i64,
    ) -> Result<Self, Error> {
        Self::from_body(
            command_id.into(),
            proto::client_command::Body::ApplyDeviceList(proto::ApplyDeviceList {
                signed_list,
                vouched_member_id: vouched
                    .map_or_else(Vec::new, |member| member.as_bytes().to_vec()),
                now_ms,
            }),
        )
    }
}
