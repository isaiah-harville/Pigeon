// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

pub(crate) mod connection;
pub(crate) mod protocol;
pub(crate) mod store;
pub(crate) mod subscriber;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};

use rand::RngCore;
use sha2::{Digest, Sha256};

use self::protocol::{Delivery, ServerMsg};
use self::store::{parse_address, Config, Deposit, Store, ADDRESS_BYTES, MAX_CIPHERTEXT_LEN};
use self::subscriber::NewMail;
use crate::clock::now;
use crate::durable::{DurableError, MailboxEnvelopeRecord, MailboxJournal};
use crate::push::{self, PushRegistry};
use crate::signing::{PublicKey, Signature};
use crate::socket::outbound::Outbox;
use crate::source::Source;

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
    ) -> Result<Self, DurableError> {
        let records = journal.load(now.saturating_sub(config.ttl_secs))?;
        Ok(Self {
            store: Arc::new(Mutex::new(Store::restore(journal, records))),
            config,
        })
    }

    pub fn expire(&self, cutoff: u64) {
        self.store.lock().unwrap().expire(cutoff);
    }

    /// Stores or hands on one publication and returns the reply to its sender.
    pub fn publish(
        &self,
        source: &Source,
        push_registry: &Arc<PushRegistry>,
        publication: Publication,
    ) -> ServerMsg {
        let Publication {
            recipient,
            ciphertext,
            request_id,
            delivery,
        } = publication;
        if !is_valid_request_id(request_id.as_deref()) {
            return error("invalid request id", None);
        }
        let Some(address) = parse_address(&recipient) else {
            return error("invalid recipient", request_id);
        };
        // Uppercase hex names the same mailbox.
        let recipient = hex::encode(address);
        if ciphertext.is_empty() || ciphertext.len() > MAX_CIPHERTEXT_LEN {
            return error("invalid ciphertext", request_id);
        }

        let id = envelope_id();
        let mut store = self.store.lock().unwrap();
        if delivery == Some(Delivery::Live) {
            store.signal(&recipient, &ServerMsg::Signal { ciphertext });
            return ServerMsg::Published { id, request_id };
        }
        let record = MailboxEnvelopeRecord {
            mailbox: recipient,
            id,
            ciphertext,
            timestamp: now(),
        };
        if !source.admit(&store.demands(&record, &self.config))
            || store.deposit(&record, &self.config) == Deposit::AtCapacity
        {
            return error("relay at capacity", request_id);
        }
        subscriber::notify(store.subscribers_mut(&record.mailbox));
        drop(store);

        if delivery.is_none() {
            let (service, mailbox) = (self.clone(), record.mailbox.clone());
            push::notify_deposit(push_registry.clone(), record.mailbox, move || {
                service.has_mail(&mailbox)
            });
        }
        ServerMsg::Published {
            id: record.id,
            request_id,
        }
    }

    pub fn subscribe(&self, mailbox: &str, conn_id: u64, outbox: Outbox, signals: bool) -> NewMail {
        let mut store = self.store.lock().unwrap();
        subscriber::admit(store.subscribers_mut(mailbox), conn_id, outbox, signals)
    }

    /// Sends the reader everything stored for `mailbox`, then what arrives.
    pub async fn deliver(&self, mailbox: &str, outbox: Outbox, new_mail: NewMail) {
        let mut cursor = 0;
        subscriber::deliver(outbox, new_mail, || {
            self.store.lock().unwrap().next_after(mailbox, &mut cursor)
        })
        .await;
    }

    fn has_mail(&self, mailbox: &str) -> bool {
        let store = self.store.lock().unwrap();
        store
            .get(mailbox)
            .is_some_and(|entry| !entry.queue.is_empty())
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

/// Random, so an id says nothing about how much mail the relay handles.
fn envelope_id() -> String {
    let mut id = [0_u8; 16];
    rand::thread_rng().fill_bytes(&mut id);
    hex::encode(id)
}

pub fn error(message: &str, request_id: Option<String>) -> ServerMsg {
    ServerMsg::Error {
        message: message.into(),
        request_id,
    }
}

pub fn is_valid_request_id(request_id: Option<&str>) -> bool {
    !request_id.is_some_and(|id| id.is_empty() || id.len() > MAX_REQUEST_ID_LEN || !id.is_ascii())
}

pub fn register_push(
    push_registry: &PushRegistry,
    authed_mailbox: Option<&str>,
    invite_mailbox: bool,
    token: String,
) -> ServerMsg {
    let Some(mailbox) = authed_mailbox else {
        return error("not authenticated", None);
    };
    if invite_mailbox {
        return error("invite push not supported", None);
    }
    if !push_registry.enabled() {
        return error("push not supported", None);
    }
    if !push::is_valid_token(&token) {
        return error("invalid token", None);
    }
    if !push_registry.register(mailbox, token) {
        return error("push registry full", None);
    }
    ServerMsg::Ok {
        detail: "push registered".into(),
    }
}

/// Answers every authenticated pairwise `unregister_push` with the same `ok`,
/// whether or not the token was registered and whether or not this relay has a
/// push gateway. Clients keep a removal pending until they read this reply.
pub fn unregister_push(
    push_registry: &PushRegistry,
    authed_mailbox: Option<&str>,
    invite_mailbox: bool,
    token: &str,
) -> ServerMsg {
    let Some(mailbox) = authed_mailbox else {
        return error("not authenticated", None);
    };
    if invite_mailbox {
        return error("invite push not supported", None);
    }
    push_registry.unregister(mailbox, token);
    ServerMsg::Ok {
        detail: PUSH_UNREGISTERED.into(),
    }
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
