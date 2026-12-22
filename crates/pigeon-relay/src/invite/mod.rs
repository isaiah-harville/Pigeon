use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};

use crate::durable::{self, fail_stop, DurableError};
use crate::mailbox::protocol::ServerMsg;
use crate::mailbox::subscriber::{self, NewMail, Subscriber};
use crate::quota::{Budget, Demand};
use crate::socket::outbound::Outbox;
use crate::source::Source;

#[cfg(test)]
mod tests;

pub(crate) const INVITE_DATABASE: &str = "invites.sqlite3";
/// Version 2 is the post-quantum cutover (see `durable::cutover`).
pub(crate) const INVITE_SCHEMA_VERSION: i64 = 2;
pub(crate) const SCHEMA: &str = "
    CREATE TABLE envelopes (
        id BLOB PRIMARY KEY NOT NULL,
        mailbox BLOB NOT NULL,
        ciphertext TEXT NOT NULL,
        timestamp INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    ) WITHOUT ROWID;
    CREATE INDEX envelopes_by_mailbox ON envelopes(mailbox, timestamp);
    CREATE INDEX envelopes_by_expiry ON envelopes(expires_at);
    CREATE TABLE rate_windows (
        scope BLOB PRIMARY KEY NOT NULL,
        window_start INTEGER NOT NULL,
        deposits INTEGER NOT NULL
    ) WITHOUT ROWID;
";

#[derive(Clone, Debug)]
pub struct Config {
    pub ttl_secs: u64,
    pub max_mailboxes: usize,
    pub max_entries_per_mailbox: usize,
    pub max_entry_bytes: usize,
    pub max_total_bytes: usize,
    pub max_deposits_per_minute: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoreError {
    AtCapacity,
    InvalidCiphertext,
}

pub struct Store {
    connection: Connection,
    config: Config,
    subscribers: HashMap<[u8; 32], Vec<Subscriber>>,
}

#[derive(Clone)]
pub struct Service(pub Arc<Mutex<Store>>);

impl Service {
    pub fn open(dir: &Path, config: Config, now: u64) -> Result<Self, DurableError> {
        Ok(Self(Arc::new(Mutex::new(Store::open(dir, config, now)?))))
    }

    pub fn expire(&self, now: u64) {
        if let Err(error) = self.0.lock().unwrap().expire(now) {
            fail_stop(error);
        }
    }

    /// Commits the deposit before it tells live readers or returns a receipt.
    pub fn deposit(
        &self,
        source: &Source,
        mailbox: [u8; 32],
        ciphertext: String,
        now: u64,
    ) -> Result<String, StoreError> {
        let mut store = self.0.lock().unwrap();
        if !source.admit(&[store.demand(ciphertext.len())]) {
            return Err(StoreError::AtCapacity);
        }
        let id = store.deposit(mailbox, ciphertext, now)?;
        if let Some(subscribers) = store.subscribers.get_mut(&mailbox) {
            subscriber::notify(subscribers);
        }
        Ok(id)
    }

    pub fn subscribe(&self, mailbox: [u8; 32], connection_id: u64, outbox: Outbox) -> NewMail {
        let mut store = self.0.lock().unwrap();
        let subscribers = store.subscribers.entry(mailbox).or_default();
        subscriber::admit(subscribers, connection_id, outbox, false)
    }

    /// Sends the reader everything stored for `mailbox`, then what arrives.
    pub async fn deliver(&self, mailbox: [u8; 32], outbox: Outbox, new_mail: NewMail) {
        let mut sent = HashSet::new();
        subscriber::deliver(outbox, new_mail, || {
            self.0.lock().unwrap().next_unsent(mailbox, &mut sent)
        })
        .await;
    }

    pub fn unsubscribe(&self, mailbox: [u8; 32], connection_id: u64) {
        let mut store = self.0.lock().unwrap();
        if let Some(subscribers) = store.subscribers.get_mut(&mailbox) {
            subscribers.retain(|subscriber| subscriber.conn_id != connection_id);
            if subscribers.is_empty() {
                store.subscribers.remove(&mailbox);
            }
        }
    }

    pub fn ack(&self, mailbox: [u8; 32], id: &str) {
        self.0.lock().unwrap().ack(mailbox, id);
    }
}

impl Store {
    fn demand(&self, size: usize) -> Demand {
        let used = stored_bytes(&self.connection);
        Demand::new(Budget::InviteBytes, used, self.config.max_total_bytes, size)
    }

    pub fn open(dir: &Path, config: Config, now: u64) -> Result<Self, DurableError> {
        let mut connection = durable::open(&dir.join(INVITE_DATABASE))?;
        durable::migrate(&mut connection, SCHEMA, INVITE_SCHEMA_VERSION)?;
        let mut store = Self {
            connection,
            config,
            subscribers: HashMap::new(),
        };
        store.expire(now)?;
        Ok(store)
    }

    pub fn deposit(
        &mut self,
        mailbox: [u8; 32],
        ciphertext: String,
        now: u64,
    ) -> Result<String, StoreError> {
        if ciphertext.is_empty() || ciphertext.len() > self.config.max_entry_bytes {
            return Err(StoreError::InvalidCiphertext);
        }
        if let Err(error) = self.expire(now) {
            fail_stop(error);
        }
        let transaction = self
            .connection
            .transaction()
            .unwrap_or_else(|error| fail_stop(error.into()));
        let count: i64 = transaction
            .query_row(
                "SELECT COUNT(*) FROM envelopes WHERE mailbox = ?1",
                params![mailbox.as_slice()],
                |row| row.get(0),
            )
            .unwrap_or_else(|error| fail_stop(error.into()));
        let mailboxes: i64 = transaction
            .query_row("SELECT COUNT(DISTINCT mailbox) FROM envelopes", [], |row| {
                row.get(0)
            })
            .unwrap_or_else(|error| fail_stop(error.into()));
        let bytes = stored_bytes(&transaction);
        if count as usize >= self.config.max_entries_per_mailbox
            || (count == 0 && mailboxes as usize >= self.config.max_mailboxes)
            || bytes.saturating_add(ciphertext.len()) > self.config.max_total_bytes
            || !admit_rate(&transaction, &[], self.config.max_deposits_per_minute, now)
            || !admit_rate(
                &transaction,
                &mailbox,
                self.config.max_deposits_per_minute,
                now,
            )
        {
            return Err(StoreError::AtCapacity);
        }
        let mut id = [0_u8; 16];
        rand::thread_rng().fill_bytes(&mut id);
        transaction
            .execute(
                "INSERT INTO envelopes (id, mailbox, ciphertext, timestamp, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    id.as_slice(),
                    mailbox.as_slice(),
                    ciphertext,
                    now as i64,
                    now.saturating_add(self.config.ttl_secs) as i64
                ],
            )
            .unwrap_or_else(|error| fail_stop(error.into()));
        transaction
            .commit()
            .unwrap_or_else(|error| fail_stop(error.into()));
        Ok(hex::encode(id))
    }

    /// The oldest stored envelope that is not in `sent`, which then holds it
    /// too. Ids are random, so only the set of them says what a reader has.
    fn next_unsent(&self, mailbox: [u8; 32], sent: &mut HashSet<Vec<u8>>) -> Option<ServerMsg> {
        let ids = self.ids(mailbox);
        sent.retain(|id| ids.contains(id));
        let id = ids.into_iter().find(|id| !sent.contains(id))?;
        let (ciphertext, ts) = self
            .connection
            .query_row(
                "SELECT ciphertext, timestamp FROM envelopes WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as u64)),
            )
            .unwrap_or_else(|error| fail_stop(error.into()));
        let envelope = ServerMsg::Envelope {
            id: hex::encode(&id),
            ciphertext,
            ts,
        };
        sent.insert(id);
        Some(envelope)
    }

    fn ids(&self, mailbox: [u8; 32]) -> Vec<Vec<u8>> {
        let mut statement = self
            .connection
            .prepare("SELECT id FROM envelopes WHERE mailbox = ?1 ORDER BY timestamp, id")
            .unwrap_or_else(|error| fail_stop(error.into()));
        let rows = statement
            .query_map(params![mailbox.as_slice()], |row| row.get(0))
            .unwrap_or_else(|error| fail_stop(error.into()));
        rows.map(|row| row.unwrap_or_else(|error| fail_stop(error.into())))
            .collect()
    }

    pub fn ack(&mut self, mailbox: [u8; 32], id: &str) {
        let Some(id) = hex::decode(id).ok().filter(|id| id.len() == 16) else {
            return;
        };
        self.connection
            .execute(
                "DELETE FROM envelopes WHERE mailbox = ?1 AND id = ?2",
                params![mailbox.as_slice(), id],
            )
            .unwrap_or_else(|error| fail_stop(error.into()));
    }

    pub fn expire(&mut self, now: u64) -> Result<(), DurableError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "DELETE FROM envelopes WHERE expires_at <= ?1",
            params![now as i64],
        )?;
        transaction.execute(
            "DELETE FROM rate_windows WHERE window_start <= ?1",
            params![now.saturating_sub(60) as i64],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

fn stored_bytes(connection: &Connection) -> usize {
    let bytes: i64 = connection
        .query_row(
            "SELECT COALESCE(SUM(LENGTH(CAST(ciphertext AS BLOB))), 0) FROM envelopes",
            [],
            |row| row.get(0),
        )
        .unwrap_or_else(|error| fail_stop(error.into()));
    bytes as usize
}

fn admit_rate(
    transaction: &rusqlite::Transaction<'_>,
    scope: &[u8],
    limit: usize,
    now: u64,
) -> bool {
    let current: Option<(i64, i64)> = transaction
        .query_row(
            "SELECT window_start, deposits FROM rate_windows WHERE scope = ?1",
            params![scope],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .unwrap_or_else(|error| fail_stop(error.into()));
    let (start, count) = current.unwrap_or((now as i64, 0));
    let (start, count) = if now.saturating_sub(start as u64) >= 60 {
        (now as i64, 0)
    } else {
        (start, count)
    };
    if count as usize >= limit {
        return false;
    }
    transaction.execute(
        "INSERT INTO rate_windows (scope, window_start, deposits) VALUES (?1, ?2, ?3)
         ON CONFLICT(scope) DO UPDATE SET window_start = excluded.window_start, deposits = excluded.deposits",
        params![scope, start, count + 1],
    ).unwrap_or_else(|error| fail_stop(error.into()));
    true
}
