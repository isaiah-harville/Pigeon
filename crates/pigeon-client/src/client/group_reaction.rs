// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::{ClientCommand, GroupId};

use super::{new_uuid, Client, ClientError};

impl Client {
    /// Sets this user's reaction to the group message `message_id`, or
    /// removes it when `reaction` is `None`. Other members receive it as a
    /// `GroupActivity` event; the host records its own reaction itself.
    pub fn send_group_reaction(
        &mut self,
        group_id: &str,
        message_id: &str,
        reaction: Option<&str>,
    ) -> Result<(), ClientError> {
        let state = self.active_group(group_id)?;
        let group_id = GroupId::from_bytes(
            state
                .group_id
                .try_into()
                .map_err(|_| ClientError::Core(pigeon_core::Error::Serialization))?,
        );
        self.execute(ClientCommand::send_group_reaction(
            format!("send-group-reaction:{}", new_uuid()),
            group_id,
            message_id,
            reaction,
        )?)
    }
}
