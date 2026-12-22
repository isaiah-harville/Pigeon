// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The APNs device token the hub registers on this user's own relays, so a
//! relay that holds the host app's APNs key wakes the device on each deposit.

use crate::client::ClientError;

use super::wire::ClientFrame;
use super::{send, Hub, Socket};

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
    /// The token each mailbox subscription registers once the relay has
    /// authenticated it, on the relays this user advertises only. `None`
    /// registers nothing. It takes effect at the next subscription.
    pub fn set_push_token(&self, token: Option<PushToken>) {
        *self.push_token.lock().unwrap() = token;
    }

    pub(super) async fn register_push(&self, socket: &mut Socket, url: &str) -> Result<(), String> {
        let token = self.push_token.lock().unwrap().clone();
        let Some(token) = token else {
            return Ok(());
        };
        if !self
            .client
            .lock()
            .unwrap()
            .relays()
            .iter()
            .any(|own| own == url)
        {
            return Ok(());
        }
        send(
            socket,
            &ClientFrame::RegisterPush {
                token: token.as_str(),
            },
        )
        .await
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
