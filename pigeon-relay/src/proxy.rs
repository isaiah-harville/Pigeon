// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The reverse proxies whose word the relay takes for a client's address.

use std::net::IpAddr;

use axum::http::HeaderMap;
use ipnet::{IpNet, Ipv4Net};

#[derive(Clone, Debug, Default)]
pub struct TrustedProxies(Vec<IpNet>);

impl TrustedProxies {
    /// Reads a comma-separated list of addresses and CIDR ranges. Trusting
    /// every address would let any client name its own, so ranges that
    /// together cover a whole address family are refused.
    pub fn parse(list: &str) -> Result<Self, &'static str> {
        let ranges = list
            .split(',')
            .map(|item| parse_range(item.trim()))
            .collect::<Option<Vec<_>>>()
            .ok_or("must be IP addresses or CIDR ranges, separated by commas")?;
        if IpNet::aggregate(&ranges)
            .iter()
            .any(|range| range.prefix_len() == 0)
        {
            return Err(
                "must not cover every address: any client could then claim any address. \
                 List only your proxy",
            );
        }
        Ok(Self(ranges))
    }

    fn contain(&self, address: IpAddr) -> bool {
        let address = address.to_canonical();
        self.0.iter().any(|range| range.contains(&address))
    }

    /// The client behind `peer`: the address in `X-Real-IP` when `peer` is a
    /// trusted proxy that sent one, else `peer`.
    pub fn client_ip(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        if !self.contain(peer) {
            return peer;
        }
        headers
            .get("x-real-ip")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok())
            .unwrap_or(peer)
    }
}

/// An IPv4-mapped range becomes the IPv4 range it stands for, since peers are
/// compared in that form.
fn parse_range(item: &str) -> Option<IpNet> {
    let range = item
        .parse::<IpNet>()
        .ok()
        .or_else(|| item.parse::<IpAddr>().ok().map(IpNet::from))?;
    if let IpNet::V6(mapped) = range {
        if let (Some(address), Some(prefix)) = (
            mapped.addr().to_ipv4_mapped(),
            mapped.prefix_len().checked_sub(96),
        ) {
            return Ipv4Net::new(address, prefix).ok().map(IpNet::V4);
        }
    }
    Some(range)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(proxies: &str, peer: &str) -> String {
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", "192.0.2.9".parse().unwrap());
        TrustedProxies::parse(proxies)
            .unwrap()
            .client_ip(peer.parse().unwrap(), &headers)
            .to_string()
    }

    #[test]
    fn a_forwarded_address_counts_only_from_a_listed_proxy() {
        for (proxies, peer, trusted) in [
            ("10.0.0.5", "10.0.0.5", true),
            ("10.0.0.5", "10.0.0.6", false),
            ("10.42.0.0/16", "10.42.7.9", true),
            ("10.42.0.0/16", "10.43.0.1", false),
            ("10.0.0.5, 10.42.0.0/16,fd00::/64", "10.0.0.5", true),
            ("10.0.0.5, 10.42.0.0/16,fd00::/64", "fd00::7", true),
            ("10.0.0.5, 10.42.0.0/16,fd00::/64", "fd01::7", false),
            ("10.42.0.0/16", "::ffff:10.42.7.9", true),
            ("::ffff:10.42.0.0/112", "10.42.7.9", true),
            ("::ffff:10.0.0.5", "10.0.0.5", true),
        ] {
            let expected = if trusted { "192.0.2.9" } else { peer };
            assert_eq!(client(proxies, peer), expected, "{proxies} from {peer}");
        }
    }

    #[test]
    fn no_proxy_is_trusted_unless_one_is_listed() {
        let mut headers = HeaderMap::new();
        headers.insert("x-real-ip", "192.0.2.9".parse().unwrap());
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        assert_eq!(TrustedProxies::default().client_ip(peer, &headers), peer);
    }

    #[test]
    fn a_missing_or_malformed_forwarded_address_counts_as_the_proxy() {
        let proxies = TrustedProxies::parse("10.0.0.5").unwrap();
        let peer: IpAddr = "10.0.0.5".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(proxies.client_ip(peer, &headers), peer);
        headers.insert("x-real-ip", "unknown".parse().unwrap());
        assert_eq!(proxies.client_ip(peer, &headers), peer);
    }

    #[test]
    fn ranges_that_cover_everything_are_refused() {
        for list in [
            "0.0.0.0/0",
            "::/0",
            "10.0.0.5,0.0.0.0/0",
            "0.0.0.0/1,128.0.0.0/1",
            "::ffff:0:0/96",
        ] {
            let error = TrustedProxies::parse(list).unwrap_err();
            assert!(error.starts_with("must not cover"), "{list}: {error}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for list in [
            "",
            "traefik",
            "10.0.0.5,",
            "10.0.0.0/33",
            "10.0.0.5 10.0.0.6",
        ] {
            assert!(TrustedProxies::parse(list).is_err(), "{list}");
        }
    }
}
