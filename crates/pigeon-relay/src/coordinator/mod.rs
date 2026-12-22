// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::sync::{Arc, Mutex};

pub(crate) mod protocol;
pub(crate) mod store;

use crate::durable::{CoordinatorJournal, DurableError};
use crate::signing::SigningKey;
use store::{Config, Store};

#[derive(Clone)]
pub struct Service {
    pub(crate) store: Arc<Mutex<Store>>,
}

impl Service {
    pub fn durable(
        config: Config,
        signer: SigningKey,
        journal: CoordinatorJournal,
        now: u64,
    ) -> Result<Self, DurableError> {
        Ok(Self {
            store: Arc::new(Mutex::new(Store::durable(config, signer, journal, now)?)),
        })
    }

    pub fn expire(&self, now: u64) {
        self.store.lock().unwrap().expire_at(now);
    }
}

#[cfg(test)]
pub(crate) mod tests;
