// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The push token this user's relays wake, and the tokens some relay has yet
//! to take back. A relay keeps a registration on disk, so an opt-out made while
//! one is unreachable must reach it later, also after a relaunch.

use super::{Client, ClientError};
use crate::directory::PushRemoval;
use crate::relay::PushToken;

impl Client {
    pub fn push_token(&self) -> Option<PushToken> {
        let token = self.directory.push_token.as_deref()?;
        PushToken::parse(token).ok()
    }

    /// Sets the APNs token this user's advertised relays wake, or clears it.
    /// Each relay that was given the previous one forgets it at its next
    /// subscription, also a dropped relay that is still read.
    pub fn set_push_token(&mut self, token: Option<PushToken>) -> Result<(), ClientError> {
        let token = token.map(|token| token.as_str().to_owned());
        if token == self.directory.push_token {
            return Ok(());
        }
        let reading = self.reading_relays();
        let removals = &mut self.directory.push_removals;
        removals.retain(|removal| reading.contains(&removal.relay));
        if let Some(old) = std::mem::replace(&mut self.directory.push_token, token.clone()) {
            for relay in self.directory.relays.clone() {
                self.owe_removal(relay, old.clone());
            }
        }
        for relay in reading {
            self.take_back_from_dropped(&relay);
        }
        let advertised = &self.directory.relays;
        self.directory.push_removals.retain(|removal| {
            Some(&removal.token) != token.as_ref() || !advertised.contains(&removal.relay)
        });
        self.save()
    }

    /// Notes that dropped `relay` is to forget the token it was given, which
    /// it keeps while it is drained so that mail there still wakes the device.
    /// Returns the token, once.
    pub(crate) fn take_back_push(&mut self, relay: &str) -> Result<Option<String>, ClientError> {
        let token = self.take_back_from_dropped(relay);
        if token.is_some() {
            self.save()?;
        }
        Ok(token)
    }

    fn take_back_from_dropped(&mut self, relay: &str) -> Option<String> {
        let mut dropped = self.directory.dropped.iter_mut();
        let token = dropped.find(|d| d.url == relay)?.push_token.take()?;
        self.owe_removal(relay.to_owned(), token.clone());
        Some(token)
    }

    fn owe_removal(&mut self, relay: String, token: String) {
        let removal = PushRemoval { token, relay };
        if !self.directory.push_removals.contains(&removal) {
            self.directory.push_removals.push(removal);
        }
    }

    /// Relays that still hold a token this user took back.
    pub fn relays_to_unregister(&self) -> Vec<String> {
        let mut relays: Vec<_> = self
            .directory
            .push_removals
            .iter()
            .map(|removal| removal.relay.clone())
            .collect();
        relays.sort();
        relays.dedup();
        relays
    }

    pub(crate) fn push_removals(&self, relay: &str) -> Vec<String> {
        self.directory
            .push_removals
            .iter()
            .filter(|removal| removal.relay == relay)
            .map(|removal| removal.token.clone())
            .collect()
    }

    /// `relay` no longer holds `token`.
    pub(crate) fn push_removed(&mut self, relay: &str, token: &str) -> Result<(), ClientError> {
        self.directory
            .push_removals
            .retain(|removal| removal.relay != relay || removal.token != token);
        self.save()
    }
}
