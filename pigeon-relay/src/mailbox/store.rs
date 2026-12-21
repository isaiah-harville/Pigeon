// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::collections::{HashMap, VecDeque};

use super::protocol::ServerMsg;
use super::subscriber::Subscriber;
use crate::durable::{fail_stop, MailboxEnvelopeRecord, MailboxJournal};

/// A mailbox address (see `mailbox_address`).
pub const ADDRESS_BYTES: usize = 32;
pub const MAX_CIPHERTEXT_LEN: usize = 256 * 1024;

#[derive(Clone, Debug)]
pub struct Config {
    pub ttl_secs: u64,
    pub max_queue: usize,
    pub max_mailboxes: usize,
    pub max_total_bytes: usize,
}

#[derive(Clone)]
pub struct StoredEnvelope {
    pub id: String,
    pub ciphertext: String,
    pub ts: u64,
    /// Deposit order within this process. Ids are only unique.
    seq: u64,
}

#[derive(Default)]
pub struct Mailbox {
    pub queue: VecDeque<StoredEnvelope>,
    pub subscribers: Vec<Subscriber>,
    bytes: usize,
}

impl Mailbox {
    fn bytes(&self) -> usize {
        self.bytes
    }

    fn push(&mut self, envelope: StoredEnvelope) {
        self.bytes += envelope.ciphertext.len();
        self.queue.push_back(envelope);
    }

    fn pop_front(&mut self) -> Option<StoredEnvelope> {
        let envelope = self.queue.pop_front()?;
        self.bytes -= envelope.ciphertext.len();
        Some(envelope)
    }

    fn retain(&mut self, mut keep: impl FnMut(&StoredEnvelope) -> bool) -> usize {
        let before = self.bytes;
        let mut kept = 0;
        self.queue.retain(|envelope| {
            let retained = keep(envelope);
            if retained {
                kept += envelope.ciphertext.len();
            }
            retained
        });
        self.bytes = kept;
        before - kept
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Deposit {
    Stored,
    AtCapacity,
}

pub struct Store {
    mailboxes: HashMap<String, Mailbox>,
    total_bytes: usize,
    last_seq: u64,
    journal: MailboxJournal,
}

impl Store {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.mailboxes.len()
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn get(&self, mailbox: &str) -> Option<&Mailbox> {
        self.mailboxes.get(mailbox)
    }

    pub fn subscribers_mut(&mut self, mailbox: &str) -> &mut Vec<Subscriber> {
        &mut self
            .mailboxes
            .entry(mailbox.to_string())
            .or_default()
            .subscribers
    }

    /// The first envelope deposited after `cursor`, which then moves past it.
    pub fn next_after(&self, mailbox: &str, cursor: &mut u64) -> Option<ServerMsg> {
        let queue = &self.mailboxes.get(mailbox)?.queue;
        let index = queue.partition_point(|envelope| envelope.seq <= *cursor);
        let envelope = queue.get(index)?;
        *cursor = envelope.seq;
        Some(ServerMsg::Envelope {
            id: envelope.id.clone(),
            ciphertext: envelope.ciphertext.clone(),
            ts: envelope.ts,
        })
    }

    /// Hands a `signal` to the mailbox's protocol 6 readers. An address no one
    /// reads gets no mailbox entry.
    pub fn signal(&mut self, mailbox: &str, signal: &ServerMsg) {
        let Some(entry) = self.mailboxes.get_mut(mailbox) else {
            return;
        };
        entry
            .subscribers
            .retain(|subscriber| !subscriber.signals || subscriber.outbox.offer(signal));
    }

    pub fn deposit(&mut self, record: &MailboxEnvelopeRecord, config: &Config) -> Deposit {
        if !self.mailboxes.contains_key(&record.mailbox)
            && self.mailboxes.len() >= config.max_mailboxes
        {
            return Deposit::AtCapacity;
        }
        let evicted = self.insert(record, config);
        // Durable before the caller replies `published`; a failed write stops
        // the relay rather than acknowledge a deposit a restart would lose.
        if let Err(error) = self.journal.deposit(record, &evicted) {
            fail_stop(error);
        }
        Deposit::Stored
    }

    fn insert(&mut self, record: &MailboxEnvelopeRecord, config: &Config) -> Vec<(String, String)> {
        self.last_seq += 1;
        let size = record.ciphertext.len();
        let entry = self.mailboxes.entry(record.mailbox.clone()).or_default();
        entry.push(StoredEnvelope {
            id: record.id.clone(),
            ciphertext: record.ciphertext.clone(),
            ts: record.timestamp,
            seq: self.last_seq,
        });
        self.total_bytes += size;

        let mut evicted = Vec::new();
        let mut dropped = 0;
        while entry.queue.len() > config.max_queue {
            if let Some(old) = entry.pop_front() {
                dropped += old.ciphertext.len();
                evicted.push((record.mailbox.clone(), old.id));
            }
        }
        self.total_bytes -= dropped;

        while self.total_bytes > config.max_total_bytes {
            match self.evict_from_largest() {
                Some(dropped) => evicted.push(dropped),
                None => break,
            }
        }
        evicted
    }

    fn evict_from_largest(&mut self) -> Option<(String, String)> {
        let address = self
            .mailboxes
            .iter()
            .filter(|(_, mailbox)| !mailbox.queue.is_empty())
            .max_by_key(|(_, mailbox)| mailbox.bytes())
            .map(|(address, _)| address.clone())?;
        let mailbox = self.mailboxes.get_mut(&address)?;
        let old = mailbox.pop_front()?;
        self.total_bytes -= old.ciphertext.len();
        if mailbox.queue.is_empty() && mailbox.subscribers.is_empty() {
            self.mailboxes.remove(&address);
        }
        Some((address, old.id))
    }

    pub fn restore(
        journal: MailboxJournal,
        records: Vec<MailboxEnvelopeRecord>,
        config: &Config,
    ) -> (Self, u64) {
        let mut store = Self {
            mailboxes: HashMap::new(),
            total_bytes: 0,
            last_seq: 0,
            journal,
        };
        let mut max_id = 0;
        let mut evicted = Vec::new();
        for record in records {
            if !is_valid_address(&record.mailbox) {
                continue;
            }
            max_id = max_id.max(u64::from_str_radix(&record.id, 16).unwrap_or(0));
            if !store.mailboxes.contains_key(&record.mailbox)
                && store.mailboxes.len() >= config.max_mailboxes
            {
                evicted.push((record.mailbox, record.id));
                continue;
            }
            evicted.extend(store.insert(&record, config));
        }
        for (mailbox, id) in &evicted {
            if let Err(error) = store.journal.ack(mailbox, id) {
                fail_stop(error);
            }
        }
        (store, max_id)
    }

    pub fn remove_subscriber(&mut self, mailbox: &str, conn_id: u64) {
        let Some(entry) = self.mailboxes.get_mut(mailbox) else {
            return;
        };
        entry
            .subscribers
            .retain(|subscriber| subscriber.conn_id != conn_id);
        if entry.queue.is_empty() && entry.subscribers.is_empty() {
            self.mailboxes.remove(mailbox);
        }
    }

    pub fn ack(&mut self, mailbox: &str, id: &str) {
        if let Some(entry) = self.mailboxes.get_mut(mailbox) {
            self.total_bytes -= entry.retain(|envelope| envelope.id != id);
        }
        if let Err(error) = self.journal.ack(mailbox, id) {
            fail_stop(error);
        }
    }

    pub fn expire(&mut self, cutoff: u64) {
        let mut freed = 0;
        self.mailboxes.retain(|_, mailbox| {
            freed += mailbox.retain(|envelope| envelope.ts >= cutoff);
            !(mailbox.queue.is_empty() && mailbox.subscribers.is_empty())
        });
        self.total_bytes -= freed;
        if let Err(error) = self.journal.expire(cutoff) {
            fail_stop(error);
        }
    }
}

pub fn parse_address(value: &str) -> Option<[u8; ADDRESS_BYTES]> {
    hex::decode(value).ok()?.try_into().ok()
}

pub fn is_valid_address(value: &str) -> bool {
    parse_address(value).is_some()
}
