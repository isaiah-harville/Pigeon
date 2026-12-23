// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Which devices to wake for each mailbox or group reader. Memory answers
//! deposits; every change is on disk before the client gets its reply, so a
//! relay restart does not silence phones that are not open (ADR 0019).

use std::collections::HashMap;

use crate::durable::{DurableError, PushJournal, PushRecord, fail_stop};
use crate::quota::{Budget, Demand};
use crate::source::Source;

/// Device tokens kept per mailbox. One user may legitimately run Pigeon on a
/// handful of devices; past that, the registration for that mailbox that has
/// gone longest without renewal is dropped. Without a cap, a mailbox's key
/// holder could register unbounded tokens — and since keys are free to
/// generate, so is the abuse.
pub(super) const MAX_TOKENS_PER_MAILBOX: usize = 8;

/// Mailboxes and group readers tracked at once. Registration past this is
/// refused rather than evicting someone else's wake-ups; clients register
/// again after every authenticated subscribe, so a refused registration heals
/// once expiry makes room.
pub(super) const MAX_PUSH_MAILBOXES: usize = 50_000;

const SECONDS_PER_DAY: u64 = 24 * 3600;

struct Registration {
    token: String,
    day: u64,
}

pub(super) struct Registrations {
    by_scope: HashMap<String, Vec<Registration>>,
    journal: PushJournal,
    ttl_days: u64,
}

impl Registrations {
    pub(super) fn open(
        journal: PushJournal,
        ttl_days: u64,
        now: u64,
    ) -> Result<Self, DurableError> {
        let mut by_scope: HashMap<String, Vec<Registration>> = HashMap::new();
        for PushRecord { scope, token, day } in journal.load()? {
            let registrations = by_scope.entry(scope).or_default();
            registrations.push(Registration { token, day });
        }
        let mut registrations = Self {
            by_scope,
            journal,
            ttl_days,
        };
        registrations.expire(now);
        Ok(registrations)
    }

    /// Adds or renews a registration. Returns false when there is no room for
    /// another mailbox, or `source` has used its share of what is left.
    pub(super) fn register(
        &mut self,
        source: &Source,
        scope: &str,
        token: String,
        now: u64,
    ) -> bool {
        let demand = Demand::new(
            Budget::PushMailboxes,
            self.by_scope.len(),
            MAX_PUSH_MAILBOXES,
            usize::from(!self.by_scope.contains_key(scope)),
        );
        if !source.admit(&[demand]) {
            return false;
        }
        let day = now / SECONDS_PER_DAY;
        let registrations = self.by_scope.entry(scope.to_owned()).or_default();
        let known = registrations.iter().position(|known| known.token == token);
        if let Some(index) = known {
            let mut renewed = registrations.remove(index);
            let is_new_day = day > renewed.day;
            renewed.day = renewed.day.max(day);
            registrations.push(renewed);
            if !is_new_day {
                return true;
            }
        } else {
            registrations.push(Registration {
                token: token.clone(),
                day,
            });
        }
        let dropped =
            (registrations.len() > MAX_TOKENS_PER_MAILBOX).then(|| registrations.remove(0).token);
        let scope = scope.to_owned();
        if let Some(dropped) = dropped {
            persisted(self.journal.delete(&scope, &dropped));
        }
        persisted(self.journal.save(&PushRecord { scope, token, day }));
        true
    }

    /// Returns whether the scope has no registration left.
    pub(super) fn unregister(&mut self, scope: &str, token: &str) -> bool {
        let Some(registrations) = self.by_scope.get_mut(scope) else {
            return true;
        };
        let before = registrations.len();
        registrations.retain(|known| known.token != token);
        let emptied = registrations.is_empty();
        if registrations.len() != before {
            persisted(self.journal.delete(scope, token));
        }
        if emptied {
            self.by_scope.remove(scope);
        }
        emptied
    }

    /// Deletes registrations not renewed for `ttl_days`, and returns the
    /// scopes left with none.
    pub(super) fn expire(&mut self, now: u64) -> Vec<String> {
        let oldest = (now / SECONDS_PER_DAY).saturating_sub(self.ttl_days);
        let mut expired = false;
        let mut emptied = Vec::new();
        self.by_scope.retain(|scope, registrations| {
            let before = registrations.len();
            registrations.retain(|known| known.day >= oldest);
            expired |= registrations.len() != before;
            if registrations.is_empty() {
                emptied.push(scope.clone());
            }
            !registrations.is_empty()
        });
        if expired {
            persisted(self.journal.delete_before(oldest));
        }
        emptied
    }

    /// Adds `count` mailboxes to memory only.
    #[cfg(test)]
    pub(super) fn fill_for_test(&mut self, count: usize, day: u64) {
        for index in 0..count {
            let token = "aa".into();
            self.by_scope
                .insert(format!("filler-{index}"), vec![Registration { token, day }]);
        }
    }

    pub(super) fn tokens(&self, scope: &str) -> Vec<String> {
        self.by_scope
            .get(scope)
            .into_iter()
            .flatten()
            .map(|registration| registration.token.clone())
            .collect()
    }
}

fn persisted(result: Result<(), DurableError>) {
    result.unwrap_or_else(|error| fail_stop(error));
}
