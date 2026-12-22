// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! A mailbox's readers, shared by pairwise and invite mailboxes. Stored mail
//! reaches a reader only through its own `deliver` task, which takes one
//! envelope at a time from the store, so a backlog of any length and mail that
//! arrives while it drains go out in order without being queued in memory.

use tokio::sync::watch;

use super::protocol::ServerMsg;
use crate::socket::outbound::Outbox;

const MAX_SUBSCRIBERS_PER_MAILBOX: usize = 2;

pub struct Subscriber {
    pub conn_id: u64,
    pub outbox: Outbox,
    /// The session negotiated protocol 6, so it reads `signal` frames.
    pub signals: bool,
    /// Tells the reader's `deliver` task about new mail, and ends it when the
    /// subscriber is dropped.
    mail: watch::Sender<()>,
}

/// What a reader's `deliver` task waits on.
pub struct NewMail(watch::Receiver<()>);

/// Adds a reader in place of this connection's earlier subscription. When the
/// mailbox already has its most readers, the oldest is disconnected: it may be
/// a socket whose client is gone, and if it is not, its client learns that it
/// has to reconnect.
pub fn admit(
    subscribers: &mut Vec<Subscriber>,
    conn_id: u64,
    outbox: Outbox,
    signals: bool,
) -> NewMail {
    subscribers.retain(|reader| reader.conn_id != conn_id && !reader.outbox.is_closed());
    while subscribers.len() >= MAX_SUBSCRIBERS_PER_MAILBOX {
        subscribers.remove(0).outbox.close();
    }
    let (mail, new_mail) = watch::channel(());
    subscribers.push(Subscriber {
        conn_id,
        outbox,
        signals,
        mail,
    });
    NewMail(new_mail)
}

/// Tells every reader about new mail and drops those that disconnected.
pub fn notify(subscribers: &mut Vec<Subscriber>) {
    subscribers.retain(|reader| {
        reader.mail.send_replace(());
        !reader.outbox.is_closed()
    });
}

/// Sends what `next` yields, waiting for new mail whenever it yields nothing,
/// until the subscription or its socket ends.
pub async fn deliver(
    outbox: Outbox,
    mut new_mail: NewMail,
    mut next: impl FnMut() -> Option<ServerMsg>,
) {
    while new_mail.0.has_changed().is_ok() {
        if let Some(envelope) = next() {
            if outbox.send(&envelope).await.is_err() {
                return;
            }
            continue;
        }
        tokio::select! {
            changed = new_mail.0.changed() => if changed.is_err() { return },
            () = outbox.closed() => return,
        }
    }
}
