// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use std::sync::Arc;

use pigeon_client::relay::Listener;

use super::ClientUpdate;

/// One reader of a client's updates, from `MessagingClient.listen`. It does
/// not keep the client alive.
#[derive(uniffi::Object)]
pub struct UpdateListener(Listener);

impl UpdateListener {
    pub(super) fn of(listener: Listener) -> Arc<Self> {
        Arc::new(Self(listener))
    }
}

#[uniffi::export]
impl UpdateListener {
    /// Waits for the next update. Returns nothing once this listener is
    /// cancelled or the client is closed.
    pub async fn next_update(&self) -> Option<ClientUpdate> {
        self.0.next().await.map(Into::into)
    }

    /// Ends this listener, and a `next_update` that is waiting.
    pub fn cancel(&self) {
        self.0.close();
    }
}
