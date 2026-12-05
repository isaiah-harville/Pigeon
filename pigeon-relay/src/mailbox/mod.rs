// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

pub(crate) mod connection;
pub(crate) mod protocol;
pub(crate) mod store;

#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

use self::protocol::{Delivery, ServerMsg};
use self::store::{
    has_room_for, is_valid_address, Config, Deposit, Store, StoredEnvelope, Subscriber,
    ADDRESS_BYTES, MAX_CIPHERTEXT_LEN,
};
use crate::clock::now;
use crate::durable::{DurableError, MailboxJournal};
use crate::push::{self, PushRegistry};
use crate::signing::{PublicKey, Signature};

const MAX_REQUEST_ID_LEN: usize = 128;

/// One `publish` request: whom it is for, the opaque ciphertext, the client's
/// request id, and what the relay may do with it.
pub struct Publication {
    pub recipient: String,
    pub ciphertext: String,
    pub request_id: Option<String>,
    pub delivery: Option<Delivery>,
}

#[derive(Clone)]
pub struct Service {
    pub(crate) store: Arc<Mutex<Store>>,
    pub(crate) config: Config,
}

impl Service {
    pub fn durable(
        config: Config,
        journal: MailboxJournal,
        now: u64,
    ) -> Result<(Self, u64), DurableError> {
        let records = journal.load(now.saturating_sub(config.ttl_secs))?;
        let (store, max_id) = Store::restore(journal, records, &config);
        Ok((
            Self {
                store: Arc::new(Mutex::new(store)),
                config,
            },
            max_id.saturating_add(1),
        ))
    }

    pub fn expire(&self, cutoff: u64) {
        self.store.lock().unwrap().expire(cutoff);
    }

    pub fn publish(
        &self,
        message_ids: &AtomicU64,
        push_registry: &Arc<PushRegistry>,
        tx: &mpsc::Sender<ServerMsg>,
        publication: Publication,
    ) {
        let Publication {
            recipient,
            ciphertext,
            request_id,
            delivery,
        } = publication;
        if !is_valid_request_id(request_id.as_deref()) {
            send_error(tx, "invalid request id", None);
            return;
        }
        if !is_valid_address(&recipient) {
            send_error(tx, "invalid recipient", request_id);
            return;
        }
        if ciphertext.is_empty() || ciphertext.len() > MAX_CIPHERTEXT_LEN {
            send_error(tx, "invalid ciphertext", request_id);
            return;
        }

        let id = format!("{:016x}", message_ids.fetch_add(1, Ordering::Relaxed));
        if delivery == Some(Delivery::Live) {
            self.store
                .lock()
                .unwrap()
                .signal(&recipient, &ServerMsg::Signal { ciphertext });
            let _ = tx.try_send(ServerMsg::Published { id, request_id });
            return;
        }

        let envelope = StoredEnvelope {
            id: id.clone(),
            ciphertext,
            ts: now(),
        };

        let live = ServerMsg::Envelope {
            id: envelope.id.clone(),
            ciphertext: envelope.ciphertext.clone(),
            ts: envelope.ts,
        };

        let mut store = self.store.lock().unwrap();
        if store.deposit(&recipient, envelope, &self.config) == Deposit::AtCapacity {
            drop(store);
            send_error(tx, "relay at capacity", request_id);
            return;
        }
        // A full channel skips this live send but keeps the subscription: the
        // envelope stays queued and the socket may still be healthy. Only a closed
        // channel drops it. The relay never buffers past the channel bound.
        store.subscribers_mut(&recipient).retain(|s| {
            !matches!(
                s.tx.try_send(live.clone()),
                Err(mpsc::error::TrySendError::Closed(_))
            )
        });
        drop(store);

        if delivery.is_none() {
            push::notify_deposit(push_registry.clone(), recipient);
        }

        let _ = tx.try_send(ServerMsg::Published { id, request_id });
    }

    pub fn switch_subscription(
        &self,
        previous: Option<&str>,
        mailbox: &str,
        conn_id: u64,
        tx: mpsc::Sender<ServerMsg>,
        signals: bool,
    ) -> bool {
        if !self.register_subscriber(mailbox, conn_id, tx, signals) {
            return false;
        }
        if let Some(previous) = previous {
            if previous != mailbox {
                self.remove_subscriber(previous, conn_id);
            }
        }
        true
    }

    pub fn register_subscriber(
        &self,
        mailbox: &str,
        conn_id: u64,
        tx: mpsc::Sender<ServerMsg>,
        signals: bool,
    ) -> bool {
        let mut store = self.store.lock().unwrap();
        let subscribers = store.subscribers_mut(mailbox);
        if !has_room_for(subscribers, conn_id) {
            return false;
        }
        subscribers.push(Subscriber {
            conn_id,
            tx,
            signals,
        });
        true
    }

    /// Waits for channel capacity rather than dropping, so a device back from being
    /// locked or offline receives a backlog larger than the channel bound.
    pub async fn flush_queue(&self, mailbox: &str, tx: &mpsc::Sender<ServerMsg>) {
        let backlog: Vec<ServerMsg> = {
            let store = self.store.lock().unwrap();
            store.get(mailbox).map_or_else(Vec::new, |entry| {
                entry
                    .queue
                    .iter()
                    .map(|envelope| ServerMsg::Envelope {
                        id: envelope.id.clone(),
                        ciphertext: envelope.ciphertext.clone(),
                        ts: envelope.ts,
                    })
                    .collect()
            })
        };
        for envelope in backlog {
            if tx.send(envelope).await.is_err() {
                break;
            }
        }
    }

    pub fn ack(&self, mailbox: &str, id: &str) {
        self.store.lock().unwrap().ack(mailbox, id);
    }

    pub fn remove_subscriber(&self, mailbox: &str, conn_id: u64) {
        self.store
            .lock()
            .unwrap()
            .remove_subscriber(mailbox, conn_id);
    }
}

pub fn send_error(tx: &mpsc::Sender<ServerMsg>, message: &str, request_id: Option<String>) {
    let _ = tx.try_send(ServerMsg::Error {
        message: message.into(),
        request_id,
    });
}

pub fn is_valid_request_id(request_id: Option<&str>) -> bool {
    !request_id.is_some_and(|id| id.is_empty() || id.len() > MAX_REQUEST_ID_LEN || !id.is_ascii())
}

pub fn register_push(
    push_registry: &PushRegistry,
    tx: &mpsc::Sender<ServerMsg>,
    authed_mailbox: Option<&str>,
    invite_mailbox: bool,
    token: String,
) {
    let Some(mailbox) = authed_mailbox else {
        send_error(tx, "not authenticated", None);
        return;
    };
    if invite_mailbox {
        send_error(tx, "invite push not supported", None);
        return;
    }
    if !push_registry.enabled() {
        send_error(tx, "push not supported", None);
        return;
    }
    if !push::is_valid_token(&token) {
        send_error(tx, "invalid token", None);
        return;
    }
    if !push_registry.register(mailbox, token) {
        send_error(tx, "push registry full", None);
        return;
    }
    let _ = tx.try_send(ServerMsg::Ok {
        detail: "push registered".into(),
    });
}

/// Answers every authenticated pairwise `unregister_push` with the same `ok`,
/// whether or not the token was registered and whether or not this relay has a
/// push gateway. Clients keep a removal pending until they read this reply.
pub fn unregister_push(
    push_registry: &PushRegistry,
    tx: &mpsc::Sender<ServerMsg>,
    authed_mailbox: Option<&str>,
    invite_mailbox: bool,
    token: &str,
) {
    let Some(mailbox) = authed_mailbox else {
        send_error(tx, "not authenticated", None);
        return;
    };
    if invite_mailbox {
        send_error(tx, "invite push not supported", None);
        return;
    }
    push_registry.unregister(mailbox, token);
    let _ = tx.try_send(ServerMsg::Ok {
        detail: PUSH_UNREGISTERED.into(),
    });
}

pub const PUSH_UNREGISTERED: &str = "push unregistered";

pub const MAILBOX_ADDRESS_DOMAIN: &[u8] = b"pigeon/mailbox-address/v1";

/// A mailbox address: SHA-256 over the domain and the owner's ML-DSA-65 public
/// key, so addresses stay 32 bytes while keys are 1,952.
pub fn mailbox_address(public_key: &PublicKey) -> [u8; ADDRESS_BYTES] {
    let mut hash = Sha256::new();
    hash.update(MAILBOX_ADDRESS_DOMAIN);
    hash.update(public_key.as_bytes());
    hash.finalize().into()
}

pub const MAILBOX_CHALLENGE_DOMAIN: &[u8] = b"pigeon/mailbox-challenge/v1";

/// What the mailbox key signs: the domain string, then the relay's nonce. It
/// must equal pigeon-core's `mailbox_challenge_transcript` byte for byte.
pub fn challenge_transcript(nonce: &[u8; 32]) -> Vec<u8> {
    [MAILBOX_CHALLENGE_DOMAIN, nonce].concat()
}

/// Ownership of `address`: the presented key must hash to the address, and
/// only then is its signature over the challenge transcript checked.
pub fn verify_ownership(
    address: &[u8; ADDRESS_BYTES],
    public_key_hex: &str,
    nonce: &[u8; 32],
    signature_b64: &str,
) -> bool {
    let Some(public_key) = PublicKey::from_hex(public_key_hex) else {
        return false;
    };
    if mailbox_address(&public_key) != *address {
        return false;
    }
    Signature::from_base64(signature_b64)
        .is_some_and(|signature| public_key.verify(&challenge_transcript(nonce), &signature))
}
