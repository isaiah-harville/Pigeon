// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The relays an attachment may be fetched from. The sender's pointer names
//! the relay, and whoever runs it learns the network address of whoever
//! fetches, so this client connects only to relays that already know it:
//! the user's own, those their other devices read or stored an attachment on, and
//! their groups', now or in the recent past.

use pigeon_core::wire_proto as proto;

use super::relays::DROPPED_RELAY_TTL_MS;
use super::{now_ms, Client, ClientError};
use crate::attachment::AttachmentError;
use crate::directory::KnownRelay;
use crate::relay::host;

/// How long a relay counts as known after it was left. A contact may upload
/// there until the new card reaches them, at most one relay lifetime later,
/// and the relay keeps the blob for one lifetime more.
const KNOWN_AFTER_LEAVING_MS: i64 = 2 * DROPPED_RELAY_TTL_MS;

impl Client {
    /// Notes which relays this user's devices and groups use now, and when each
    /// former one was left. Seals the directory only when that changed.
    pub(super) fn note_relays(&mut self) -> Result<(), ClientError> {
        let groups = self.snapshot()?.groups;
        self.note_relays_of(&groups)
    }

    pub(super) fn note_relays_of(
        &mut self,
        groups: &[proto::GroupState],
    ) -> Result<(), ClientError> {
        let now = now_ms();
        let mut current = self.directory.relays.clone();
        current.extend(self.own_device_relays()?);
        current.extend(groups.iter().map(|group| group.relay_url.clone()));
        let mut known = self.directory.known_relays.clone();
        for dropped in &self.directory.dropped {
            if !known.iter().any(|relay| relay.url == dropped.url) {
                known.push(KnownRelay {
                    url: dropped.url.clone(),
                    left_at_ms: Some(dropped.dropped_at_ms),
                });
            }
        }
        for relay in &mut known {
            relay.left_at_ms = if current.contains(&relay.url) {
                None
            } else {
                Some(relay.left_at_ms.unwrap_or(now))
            };
        }
        for url in current {
            if !known.iter().any(|relay| relay.url == url) {
                known.push(KnownRelay {
                    url,
                    left_at_ms: None,
                });
            }
        }
        known.retain(|relay| is_known(relay, now));
        if known != self.directory.known_relays {
            self.directory.known_relays = known;
            self.save()?;
        }
        Ok(())
    }

    /// The relays this user's devices read. A contact stores an attachment once,
    /// on a relay of one device, for all of them.
    fn own_device_relays(&self) -> Result<Vec<String>, ClientError> {
        let Some(own) = self.core.own_account()? else {
            return Ok(Vec::new());
        };
        let Some(person) = self.core.person(&own.person_id())? else {
            return Ok(Vec::new());
        };
        let mut relays = Vec::new();
        for device in person.effective_devices() {
            let listed = person.list().and_then(|list| list.card_of(&device));
            relays.extend(listed.into_iter().flat_map(|card| card.relay_urls()));
            let told = hex::encode(device.as_bytes());
            relays.extend(
                self.directory
                    .own_device_relays
                    .get(&told)
                    .into_iter()
                    .flatten(),
            );
        }
        Ok(relays.into_iter().cloned().collect())
    }

    /// Counts a relay as known because another device of this user's stored an
    /// attachment there, which showed the relay this user's address.
    pub(super) fn note_used_relay(&mut self, url: &str) -> Result<(), ClientError> {
        let known = &mut self.directory.known_relays;
        if known.iter().any(|relay| server(&relay.url) == server(url)) {
            return Ok(());
        }
        known.push(KnownRelay {
            url: url.to_owned(),
            left_at_ms: Some(now_ms()),
        });
        self.save()
    }

    /// Refuses an attachment on a relay this user does not know already.
    pub(crate) fn check_blob_relay(&mut self, relay_url: &str) -> Result<(), AttachmentError> {
        self.note_relays()?;
        let now = now_ms();
        let wanted = server(relay_url);
        let known = self
            .directory
            .known_relays
            .iter()
            .any(|relay| is_known(relay, now) && server(&relay.url) == wanted);
        if wanted.is_some() && known {
            Ok(())
        } else {
            Err(AttachmentError::UnknownRelay(host(relay_url).to_owned()))
        }
    }
}

fn is_known(relay: &KnownRelay, now: i64) -> bool {
    relay
        .left_at_ms
        .is_none_or(|left| now < left + KNOWN_AFTER_LEAVING_MS)
}

/// Whether a relay URL uses TLS, and its host and port, which is what decides
/// who sees the connection. A plain `ws://` pointer matches only a relay this
/// user set up as `ws://` themselves, so a sender cannot remove the TLS.
fn server(relay_url: &str) -> Option<(bool, String)> {
    let (scheme, rest) = relay_url.split_once("://")?;
    let tls = match scheme.to_ascii_lowercase().as_str() {
        "wss" | "https" => true,
        "ws" => false,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let default_port = if tls { ":443" } else { ":80" };
    let authority = authority.strip_suffix(default_port).unwrap_or(&authority);
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some((tls, authority.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::server;

    #[test]
    fn a_relay_is_the_same_server_whatever_its_path_or_default_port() {
        let relay = server("wss://relay.example/ws");
        assert!(relay.is_some());
        for same in [
            "https://relay.example",
            "wss://Relay.Example:443/blob/ws",
            "WSS://relay.example?x",
        ] {
            assert_eq!(server(same), relay, "{same}");
        }
        for other in [
            "ws://relay.example/ws",
            "wss://relay.example:8443/ws",
            "wss://relay.example.evil/ws",
            "wss://evil/relay.example",
        ] {
            assert_ne!(server(other), relay, "{other}");
        }
        assert_eq!(server("wss://relay.example@evil/ws"), None);
        assert_eq!(server("http://relay.example"), None);
    }
}
