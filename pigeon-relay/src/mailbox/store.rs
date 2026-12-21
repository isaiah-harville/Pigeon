// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::collections::{HashMap, VecDeque};

use super::protocol::ServerMsg;
use super::subscriber::Subscriber;
use crate::durable::{fail_stop, MailboxEnvelopeRecord, MailboxJournal};
use crate::quota::{Budget, Demand};

/// A mailbox address (see `mailbox_address`).
pub const ADDRESS_BYTES: usize = 32;
pub const MAX_CIPHERTEXT_LEN: usize = 256 * 1024;

#[derive(Clone, Debug)]
pub struct Config {
    pub ttl_secs: u64,
    pub max_queue: usize,
    /// Ciphertext one mailbox may hold.
    pub max_mailbox_bytes: usize,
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
    fn push(&mut self, envelope: StoredEnvelope) {
        self.bytes += envelope.ciphertext.len();
        self.queue.push_back(envelope);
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
    /// Mailboxes with something queued. `mailboxes` also has an entry for each
    /// one that only has readers.
    holding_mail: usize,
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

    /// What storing `record` takes from the relay's budgets and from its
    /// mailbox's own.
    pub fn demands(&self, record: &MailboxEnvelopeRecord, config: &Config) -> [Demand; 4] {
        let entry = self.mailboxes.get(&record.mailbox);
        let (queued, bytes) = entry.map_or((0, 0), |entry| (entry.queue.len(), entry.bytes));
        let size = record.ciphertext.len();
        let opens_mailbox = usize::from(queued == 0);
        let limits = config;
        [
            (
                Budget::Mailboxes,
                self.holding_mail,
                limits.max_mailboxes,
                opens_mailbox,
            ),
            (Budget::MailboxQueue, queued, limits.max_queue, 1),
            (
                Budget::OneMailboxBytes,
                bytes,
                limits.max_mailbox_bytes,
                size,
            ),
            (
                Budget::MailboxBytes,
                self.total_bytes,
                limits.max_total_bytes,
                size,
            ),
        ]
        .map(|(budget, used, limit, amount)| Demand::new(budget, used, limit, amount))
    }

    /// Stores the envelope, or refuses it when there is no room. Mail already
    /// accepted is never dropped to make some: its sender has let go of it.
    pub fn deposit(&mut self, record: &MailboxEnvelopeRecord, config: &Config) -> Deposit {
        if !self.demands(record, config).iter().all(Demand::fits) {
            return Deposit::AtCapacity;
        }
        self.insert(record);
        // Durable before the caller replies `published`; a failed write stops
        // the relay rather than acknowledge a deposit a restart would lose.
        if let Err(error) = self.journal.deposit(record) {
            fail_stop(error);
        }
        Deposit::Stored
    }

    fn insert(&mut self, record: &MailboxEnvelopeRecord) {
        self.last_seq += 1;
        self.total_bytes += record.ciphertext.len();
        let entry = self.mailboxes.entry(record.mailbox.clone()).or_default();
        self.holding_mail += usize::from(entry.queue.is_empty());
        entry.push(StoredEnvelope {
            id: record.id.clone(),
            ciphertext: record.ciphertext.clone(),
            ts: record.timestamp,
            seq: self.last_seq,
        });
    }

    /// Loads every stored envelope, whatever the limits say now: they decide
    /// what the relay accepts next, not what it already promised to deliver.
    pub fn restore(journal: MailboxJournal, records: Vec<MailboxEnvelopeRecord>) -> Self {
        let mut store = Self {
            mailboxes: HashMap::new(),
            total_bytes: 0,
            holding_mail: 0,
            last_seq: 0,
            journal,
        };
        for record in &records {
            store.insert(record);
        }
        store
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
            let held = !entry.queue.is_empty();
            self.total_bytes -= entry.retain(|envelope| envelope.id != id);
            self.holding_mail -= usize::from(held && entry.queue.is_empty());
        }
        if let Err(error) = self.journal.ack(mailbox, id) {
            fail_stop(error);
        }
    }

    pub fn expire(&mut self, cutoff: u64) {
        let mut freed = 0;
        let mut holding_mail = 0;
        self.mailboxes.retain(|_, mailbox| {
            freed += mailbox.retain(|envelope| envelope.ts >= cutoff);
            holding_mail += usize::from(!mailbox.queue.is_empty());
            !(mailbox.queue.is_empty() && mailbox.subscribers.is_empty())
        });
        self.total_bytes -= freed;
        self.holding_mail = holding_mail;
        if let Err(error) = self.journal.expire(cutoff) {
            fail_stop(error);
        }
    }
}

pub fn parse_address(value: &str) -> Option<[u8; ADDRESS_BYTES]> {
    hex::decode(value).ok()?.try_into().ok()
}
