// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The APNs device token the hub registers on this user's own relays, so a
//! relay that holds the host app's APNs key wakes the device on each deposit.

use std::collections::VecDeque;

use crate::client::ClientError;

use super::wire::ClientFrame;
use super::{send, Hub, Socket, Update};

/// An APNs device token in hex, as a relay accepts it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushToken(String);

impl PushToken {
    pub const MAX_CHARS: usize = 200;

    pub fn parse(hex: &str) -> Result<Self, ClientError> {
        let valid = !hex.is_empty()
            && hex.len() <= Self::MAX_CHARS
            && hex.bytes().all(|byte| byte.is_ascii_hexdigit());
        if valid {
            Ok(Self(hex.to_owned()))
        } else {
            Err(ClientError::NotAllowed(
                "a push token must be 1 to 200 hexadecimal characters",
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Hub {
    /// Brings the push tokens `url` holds up to date, once it authenticated a
    /// subscription. Returns the tokens it was asked to forget, oldest first;
    /// it answers each with an `ok`. Only a relay this user advertises gets the
    /// current token.
    pub(super) async fn sync_push(
        &self,
        socket: &mut Socket,
        url: &str,
    ) -> Result<VecDeque<String>, String> {
        let (removals, current) = {
            let client = self.client.lock().unwrap();
            let advertised = client.relays().iter().any(|own| own == url);
            let current = client.push_token().filter(|_| advertised);
            (client.push_removals(url), current)
        };
        for token in &removals {
            send(socket, &ClientFrame::UnregisterPush { token }).await?;
        }
        if let Some(token) = current {
            let token = token.as_str();
            send(socket, &ClientFrame::RegisterPush { token }).await?;
        }
        Ok(removals.into())
    }

    /// The relay forgot the oldest token it was asked to.
    pub(super) fn push_removed(
        &self,
        url: &str,
        asked: &mut VecDeque<String>,
    ) -> Result<(), String> {
        if let Some(token) = asked.pop_front() {
            self.client
                .lock()
                .unwrap()
                .push_removed(url, &token)
                .map_err(|error| error.to_string())?;
            self.updates.send(Update::ConnectionsChanged);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_token_is_bounded_hex() {
        assert_eq!(PushToken::parse("00aaBB").unwrap().as_str(), "00aaBB");
        for refused in [
            String::new(),
            "zz".into(),
            "a".repeat(PushToken::MAX_CHARS + 1),
        ] {
            assert!(PushToken::parse(&refused).is_err(), "accepted {refused:?}");
        }
    }
}
