// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_core::wire_proto as proto;

use super::{now_ms, Client, Received};
use crate::route;

impl Client {
    /// Applies one relay envelope (the base64-decoded `ciphertext` field).
    /// What it carried reaches the host through [`Client::next_event`];
    /// [`Received::disposition`] says whether the relay may delete its copy.
    pub fn receive(&mut self, frame: &[u8]) -> Received {
        let Ok(inbound) = route::inbound(frame, &self.mailbox_address()) else {
            return Received::Unusable;
        };
        let request_id = inbound.request_id;
        let applied = self.execute_proto(
            format!("pairwise-message:{request_id}"),
            proto::client_command::Body::ApplyInbound(proto::ApplyInbound {
                kind: proto::OutboundKind::Pairwise as i32,
                payload: inbound.payload,
                request_id,
                now_ms: now_ms(),
            }),
        );
        match applied {
            Ok(()) => Received::Applied,
            Err(error) => Received::Refused(error),
        }
    }
}
