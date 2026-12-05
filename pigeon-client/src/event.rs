// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What the client hands its host.
//!
//! Delivery is at least once. [`Client::next_event`](crate::client::Client::next_event)
//! returns the oldest event the host has not acknowledged, and returns it again
//! until [`Client::ack`](crate::client::Client::ack) is called with its id. The
//! client acknowledges the event to the core, and sends any delivery receipt,
//! only after that. A host that crashes between recording an event and
//! acknowledging it gets the same event, with the same id, after it reopens,
//! so a host records an event durably and deduplicates by `id`.

use serde::{Deserialize, Serialize};

/// The contact an event is about, as the directory knew it when the event was
/// read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactRef {
    /// Hex of the contact's member id; the key a host files history under.
    pub member_id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Stable across redelivery. Pass it to `ack` once the event is recorded.
    pub id: String,
    pub body: EventBody,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventBody {
    /// A text. `request` is true when the sender is not a contact yet and the
    /// text is their message request.
    Message {
        from: ContactRef,
        message_id: String,
        text: String,
        request: bool,
    },
    /// A relay stored an outbound item. For a message, `message_id` is the id
    /// `send_text` returned; other items (receipts, key material) have ids no
    /// host has seen and can be acknowledged without recording anything.
    Sent { message_id: String },
    /// The recipient's client recorded the message.
    Delivered { to: ContactRef, message_id: String },
    /// The contact accepted this user's message request.
    Accepted {
        by: ContactRef,
        acceptance_id: String,
    },
    /// A text in a group. `from` is the sender's member id, hex. Group
    /// membership has no names yet, so a host shows the id or its own label.
    GroupMessage {
        group_id: String,
        from: String,
        message_id: String,
        text: String,
    },
    /// A reaction, a screenshot notice, or a shared relay, as one line of text.
    Activity {
        from: ContactRef,
        activity_id: String,
        text: String,
    },
    /// The host's key directory `directory` now maps `account` to a different
    /// member id. `current` is a new, separate contact, vouched by the
    /// directory and nothing more; `previous` and its chat are unchanged. A
    /// host shows this prominently: it is what a server swapping in its own
    /// key looks like, as well as a reinstall.
    DirectoryKeyChanged {
        directory: String,
        account: String,
        previous: ContactRef,
        current: ContactRef,
    },
}
