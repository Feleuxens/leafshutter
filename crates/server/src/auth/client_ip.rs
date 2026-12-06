//! The client's IP address, as far as it can be trusted.
//!
//! Behind a reverse proxy every connection comes from the proxy. Its
//! `X-Forwarded-For` header names the client, but anyone can send that header,
//! so it is read only when the connection comes from a trusted proxy.

use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

use axum::http::HeaderMap;
use ipnet::IpNet;

/// The proxies whose `X-Forwarded-For` header is believed.
#[derive(Debug, Clone, Default)]
pub struct TrustedProxies(Vec<IpNet>);

impl FromStr for TrustedProxies {
    type Err = String;

    /// Parses a comma-separated list of addresses or networks, for example
    /// `127.0.0.1, 172.16.0.0/12`.
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        input
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.parse::<IpNet>()
                    .or_else(|_| s.parse::<IpAddr>().map(IpNet::from))
                    .map_err(|_| format!("{s:?} is not an IP address or network"))
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }
}

impl TrustedProxies {
    /// No proxy is trusted: forwarded headers are ignored.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn trusts(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        self.0.iter().any(|net| net.contains(&ip))
    }

    /// The client's address: the connection's peer, or, when the peer is a
    /// trusted proxy, the nearest address in `X-Forwarded-For` that isn't one.
    pub fn client_ip(&self, peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
        let mut client = peer.ip().to_canonical();
        if !self.trusts(client) {
            return client;
        }
        let forwarded = headers
            .get_all("x-forwarded-for")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .map(str::trim)
            .collect::<Vec<_>>();
        // Walk from the nearest hop outwards; stop at the first untrusted one.
        for hop in forwarded.iter().rev() {
            match hop.parse::<IpAddr>() {
                Ok(ip) => {
                    client = ip.to_canonical();
                    if !self.trusts(client) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        client
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_str(value).unwrap());
        headers
    }

    fn peer(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), 50000)
    }

    #[test]
    fn forwarded_headers_from_untrusted_peers_are_ignored() {
        let proxies: TrustedProxies = "10.0.0.1".parse().unwrap();
        let ip = proxies.client_ip(peer("203.0.113.9"), &headers("198.51.100.1"));
        assert_eq!(ip, "203.0.113.9".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn a_trusted_proxy_names_the_client() {
        let proxies: TrustedProxies = "10.0.0.0/8, 127.0.0.1".parse().unwrap();
        let ip = proxies.client_ip(peer("10.0.0.1"), &headers("198.51.100.1"));
        assert_eq!(ip, "198.51.100.1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn spoofed_entries_before_the_real_client_are_ignored() {
        // The client sent "X-Forwarded-For: 1.2.3.4"; the proxy appended the
        // real address. Only the nearest untrusted hop counts.
        let proxies: TrustedProxies = "10.0.0.0/8".parse().unwrap();
        let ip = proxies.client_ip(
            peer("10.0.0.1"),
            &headers("1.2.3.4, 198.51.100.1, 10.0.0.2"),
        );
        assert_eq!(ip, "198.51.100.1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn no_proxies_means_the_peer_is_the_client() {
        let proxies = TrustedProxies::default();
        let ip = proxies.client_ip(peer("127.0.0.1"), &headers("198.51.100.1"));
        assert_eq!(ip, "127.0.0.1".parse::<IpAddr>().unwrap());
        assert!("".parse::<TrustedProxies>().unwrap().0.is_empty());
        assert!("not-an-ip".parse::<TrustedProxies>().is_err());
    }

    #[test]
    fn ipv4_mapped_ipv6_peers_match_ipv4_networks() {
        let proxies: TrustedProxies = "127.0.0.1".parse().unwrap();
        let ip = proxies.client_ip(peer("::ffff:127.0.0.1"), &headers("198.51.100.1"));
        assert_eq!(ip, "198.51.100.1".parse::<IpAddr>().unwrap());
    }
}
