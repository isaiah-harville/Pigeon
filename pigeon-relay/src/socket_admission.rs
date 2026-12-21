//! Ephemeral per-address admission. Addresses never enter durable state or logs.

use axum::http::HeaderMap;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;

const MAX_SOCKETS_PER_IP: usize = 32;
const MAX_INVITE_DEPOSITS_PER_IP_MINUTE: usize = 12;
const MAX_TRACKED_IPS: usize = 4096;

struct Entry {
    sockets: usize,
    invite_window: Option<(Instant, usize)>,
    outbound_bytes: Arc<Semaphore>,
}

#[derive(Clone)]
pub struct SocketAdmission {
    entries: Arc<Mutex<HashMap<IpAddr, Entry>>>,
    /// The part of the relay's outbound byte budget one address may hold.
    outbound_share: usize,
}

pub struct SocketPermit {
    admission: SocketAdmission,
    address: IpAddr,
    outbound_bytes: Arc<Semaphore>,
}

impl SocketPermit {
    pub fn outbound_bytes(&self) -> Arc<Semaphore> {
        self.outbound_bytes.clone()
    }
}

impl SocketAdmission {
    pub fn new(outbound_share: usize) -> Self {
        Self {
            entries: Arc::default(),
            outbound_share,
        }
    }

    fn entry<'a>(
        &self,
        entries: &'a mut HashMap<IpAddr, Entry>,
        address: IpAddr,
    ) -> Option<&'a mut Entry> {
        prune(entries);
        if !entries.contains_key(&address) && entries.len() >= MAX_TRACKED_IPS {
            return None;
        }
        Some(entries.entry(address).or_insert_with(|| Entry {
            sockets: 0,
            invite_window: None,
            outbound_bytes: Arc::new(Semaphore::new(self.outbound_share)),
        }))
    }

    pub fn acquire(&self, address: IpAddr) -> Option<SocketPermit> {
        let mut entries = self.entries.lock().unwrap();
        let entry = self.entry(&mut entries, address)?;
        if entry.sockets >= MAX_SOCKETS_PER_IP {
            return None;
        }
        entry.sockets += 1;
        Some(SocketPermit {
            admission: self.clone(),
            address,
            outbound_bytes: entry.outbound_bytes.clone(),
        })
    }

    pub fn admit_invite(&self, address: IpAddr) -> bool {
        let mut entries = self.entries.lock().unwrap();
        let Some(entry) = self.entry(&mut entries, address) else {
            return false;
        };
        let now = Instant::now();
        let (start, count) = entry.invite_window.get_or_insert((now, 0));
        if now.duration_since(*start) >= Duration::from_secs(60) {
            *start = now;
            *count = 0;
        }
        if *count >= MAX_INVITE_DEPOSITS_PER_IP_MINUTE {
            return false;
        }
        *count += 1;
        true
    }
}

pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted_proxy: Option<IpAddr>) -> IpAddr {
    if trusted_proxy != Some(peer) {
        return peer;
    }
    headers
        .get("x-real-ip")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<IpAddr>().ok())
        .unwrap_or(peer)
}

fn prune(entries: &mut HashMap<IpAddr, Entry>) {
    let now = Instant::now();
    entries.retain(|_, entry| {
        entry.sockets > 0
            || entry
                .invite_window
                .is_some_and(|(start, _)| now.duration_since(start) < Duration::from_secs(60))
    });
}

impl Drop for SocketPermit {
    fn drop(&mut self) {
        let mut entries = self.admission.entries.lock().unwrap();
        if let Some(entry) = entries.get_mut(&self.address) {
            entry.sockets -= 1;
            if entry.sockets == 0 && entry.invite_window.is_none() {
                entries.remove(&self.address);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_limit_is_per_ip_and_released_on_drop() {
        let admission = SocketAdmission::new(1);
        let first: IpAddr = "192.0.2.1".parse().unwrap();
        let second: IpAddr = "192.0.2.2".parse().unwrap();
        let permits: Vec<_> = (0..MAX_SOCKETS_PER_IP)
            .map(|_| admission.acquire(first).unwrap())
            .collect();
        assert!(admission.acquire(first).is_none());
        assert!(admission.acquire(second).is_some());
        drop(permits);
        assert!(admission.acquire(first).is_some());
    }

    #[test]
    fn invite_rate_is_per_ip() {
        let admission = SocketAdmission::new(1);
        let first: IpAddr = "192.0.2.1".parse().unwrap();
        let second: IpAddr = "192.0.2.2".parse().unwrap();
        for _ in 0..MAX_INVITE_DEPOSITS_PER_IP_MINUTE {
            assert!(admission.admit_invite(first));
        }
        assert!(!admission.admit_invite(first));
        assert!(admission.admit_invite(second));
    }

    #[test]
    fn forwarded_address_requires_matching_trusted_proxy() {
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        let claimed: IpAddr = "192.0.2.9".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", "192.0.2.9".parse().unwrap());
        assert_eq!(client_ip(peer, &headers, None), peer);
        assert_eq!(client_ip(peer, &headers, Some(peer)), claimed);
    }
}
