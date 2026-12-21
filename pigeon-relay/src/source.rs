// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Limits for each source address. Addresses and their counters live in
//! memory only and are never logged.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex};

use axum::http::HeaderMap;
use tokio::sync::Semaphore;
use tokio::time::{Duration, Instant};

use crate::quota::{Allowances, Demand};

const MAX_SOCKETS: usize = 32;
const MAX_INVITE_DEPOSITS_PER_MINUTE: usize = 12;
const INVITE_WINDOW: Duration = Duration::from_secs(60);

/// New groups one source may register at once, and how often it may register
/// another after that. Each registration keeps its keys on disk for good.
const REGISTRATION_BURST: u32 = 60;
const REGISTRATION_INTERVAL: Duration = Duration::from_secs(120);

/// Sources remembered at once. Past it, the source without a socket that
/// matters least is forgotten, never a new one refused.
const MAX_TRACKED: usize = 4096;

struct Entry {
    sockets: usize,
    invite_window: Option<(Instant, usize)>,
    registrations_refilled: Instant,
    allowances: Allowances,
    outbound_bytes: Arc<Semaphore>,
}

impl Entry {
    /// When nothing the source did limits it any more.
    fn clear_at(&self) -> Instant {
        self.invite_window
            .map(|(start, _)| start + INVITE_WINDOW)
            .into_iter()
            .chain(self.allowances.refilled_at())
            .fold(self.registrations_refilled, Instant::max)
    }
}

#[derive(Clone)]
pub struct Sources {
    entries: Arc<Mutex<HashMap<IpAddr, Entry>>>,
    /// The part of the relay's outbound byte budget one source may hold.
    outbound_share: usize,
}

/// One open socket of a source, counted until it is dropped.
pub struct Source {
    sources: Sources,
    address: IpAddr,
    outbound_bytes: Arc<Semaphore>,
}

impl Sources {
    pub fn new(outbound_share: usize) -> Self {
        Self {
            entries: Arc::default(),
            outbound_share,
        }
    }

    pub fn open_socket(&self, address: IpAddr) -> Option<Source> {
        let address = source_of(address);
        let mut entries = self.entries.lock().unwrap();
        if !entries.contains_key(&address) {
            make_room(&mut entries);
        }
        let entry = entries.entry(address).or_insert_with(|| Entry {
            sockets: 0,
            invite_window: None,
            registrations_refilled: Instant::now(),
            allowances: Allowances::default(),
            outbound_bytes: Arc::new(Semaphore::new(self.outbound_share)),
        });
        if entry.sockets >= MAX_SOCKETS {
            return None;
        }
        entry.sockets += 1;
        Some(Source {
            sources: self.clone(),
            address,
            outbound_bytes: entry.outbound_bytes.clone(),
        })
    }
}

impl Source {
    pub fn outbound_bytes(&self) -> Arc<Semaphore> {
        self.outbound_bytes.clone()
    }

    pub fn admit_invite(&self) -> bool {
        self.with_entry(|entry| {
            let now = Instant::now();
            let (start, count) = entry.invite_window.get_or_insert((now, 0));
            if now.duration_since(*start) >= INVITE_WINDOW {
                *start = now;
                *count = 0;
            }
            if *count >= MAX_INVITE_DEPOSITS_PER_MINUTE {
                return false;
            }
            *count += 1;
            true
        })
    }

    pub fn admit_registration(&self) -> bool {
        self.with_entry(|entry| {
            let now = Instant::now();
            let refilled = entry.registrations_refilled.max(now) + REGISTRATION_INTERVAL;
            if refilled > now + REGISTRATION_INTERVAL * REGISTRATION_BURST {
                return false;
            }
            entry.registrations_refilled = refilled;
            true
        })
    }

    /// Whether every demand fits its budget and what the source may still
    /// take of it. Spends all of them, or none.
    pub fn admit(&self, demands: &[Demand]) -> bool {
        self.with_entry(|entry| entry.allowances.spend(demands, Instant::now()))
    }

    fn with_entry<T>(&self, use_entry: impl FnOnce(&mut Entry) -> T) -> T {
        let mut entries = self.sources.entries.lock().unwrap();
        let entry = entries
            .get_mut(&self.address)
            .expect("a source is kept while it has a socket");
        use_entry(entry)
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.with_entry(|entry| entry.sockets -= 1);
    }
}

fn make_room(entries: &mut HashMap<IpAddr, Entry>) {
    let now = Instant::now();
    entries.retain(|_, entry| entry.sockets > 0 || entry.clear_at() > now);
    if entries.len() >= MAX_TRACKED {
        let forgotten = entries
            .iter()
            .filter(|(_, entry)| entry.sockets == 0)
            .min_by_key(|(_, entry)| entry.clear_at())
            .map(|(address, _)| *address);
        if let Some(address) = forgotten {
            entries.remove(&address);
        }
    }
}

/// The address limits are counted against. One IPv6 host usually holds a
/// whole /64, and an IPv4 client can arrive as an IPv4-mapped IPv6 address.
fn source_of(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => {
            let network = u128::from(address) & !u128::from(u64::MAX);
            IpAddr::V6(Ipv6Addr::from(network))
        }
        address @ IpAddr::V4(_) => address,
    }
}

pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted_proxy: Option<IpAddr>) -> IpAddr {
    if trusted_proxy.map(|proxy| proxy.to_canonical()) != Some(peer.to_canonical()) {
        return peer;
    }
    headers
        .get("x-real-ip")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<IpAddr>().ok())
        .unwrap_or(peer)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::quota::Budget;

    /// A source no limit has touched.
    pub(crate) fn source() -> Source {
        Sources::new(1).open_socket(ip("192.0.2.1")).unwrap()
    }

    fn ip(address: &str) -> IpAddr {
        address.parse().unwrap()
    }

    #[test]
    fn socket_limit_is_per_source_and_released_on_drop() {
        let sources = Sources::new(1);
        let open: Vec<_> = (0..MAX_SOCKETS)
            .map(|_| sources.open_socket(ip("192.0.2.1")).unwrap())
            .collect();
        assert!(sources.open_socket(ip("192.0.2.1")).is_none());
        assert!(sources.open_socket(ip("192.0.2.2")).is_some());
        drop(open);
        assert!(sources.open_socket(ip("192.0.2.1")).is_some());
    }

    #[test]
    fn one_ipv6_network_and_one_mapped_ipv4_address_are_each_one_source() {
        for (first, second, same) in [
            ("2001:db8:1:2::1", "2001:db8:1:2:ffff::9", true),
            ("2001:db8:1:2::1", "2001:db8:1:3::1", false),
            ("192.0.2.1", "::ffff:192.0.2.1", true),
            ("::ffff:192.0.2.1", "::ffff:192.0.2.2", false),
        ] {
            let sources = Sources::new(1);
            let _open: Vec<_> = (0..MAX_SOCKETS)
                .map(|_| sources.open_socket(ip(first)).unwrap())
                .collect();
            assert_eq!(sources.open_socket(ip(second)).is_none(), same, "{second}");
        }
    }

    #[test]
    fn limits_outlive_the_socket_that_used_them() {
        let sources = Sources::new(1);
        let address = ip("192.0.2.1");
        let full = [Demand::new(Budget::Mailboxes, 99, 100, 1)];
        let source = sources.open_socket(address).unwrap();
        for _ in 0..MAX_INVITE_DEPOSITS_PER_MINUTE {
            assert!(source.admit_invite());
        }
        for _ in 0..REGISTRATION_BURST {
            assert!(source.admit_registration());
        }
        assert!(source.admit(&full));
        drop(source);
        let again = sources.open_socket(address).unwrap();
        assert!(!again.admit_invite());
        assert!(!again.admit_registration());
        assert!(!again.admit(&full));
        let other = sources.open_socket(ip("192.0.2.2")).unwrap();
        assert!(other.admit_invite() && other.admit_registration() && other.admit(&full));
    }

    #[test]
    fn many_limited_sources_never_lock_out_a_new_one() {
        let sources = Sources::new(1);
        for index in 0..=MAX_TRACKED as u32 {
            let address = IpAddr::V4(index.into());
            assert!(sources.open_socket(address).unwrap().admit_invite());
        }
        assert!(sources.entries.lock().unwrap().len() <= MAX_TRACKED);
    }

    #[test]
    fn forwarded_address_requires_matching_trusted_proxy() {
        let peer = ip("127.0.0.1");
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", "192.0.2.9".parse().unwrap());
        assert_eq!(client_ip(peer, &headers, None), peer);
        assert_eq!(client_ip(peer, &headers, Some(peer)), ip("192.0.2.9"));
        let mapped = ip("::ffff:127.0.0.1");
        assert_eq!(client_ip(mapped, &headers, Some(peer)), ip("192.0.2.9"));
    }
}
