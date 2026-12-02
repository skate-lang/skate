//! Who sent a request: the peer that connected or, when that peer is a
//! proxy the profile trusts, the client the proxy names in its header
//! (decisions: *`@skate.http` message shape*, the client's address).
//!
//! A header is read only from a trusted peer, and only the one header
//! `forwardedHeader` names, since a client can send either. It's read
//! from the right, as each proxy appends the peer it saw: every address
//! that is itself a trusted proxy is skipped, and the first that isn't
//! is the client. The leftmost entry is whatever the client wrote, so
//! taking it would let anyone choose their own address.
//!
//! The host the client asked for is read the same way: from a trusted
//! proxy, the last `x-forwarded-host` (beside `x-forwarded-for`), or the
//! `host=` of the entry that names the client (in `forwarded`); from any
//! other peer, or when the proxy sends none, it's `Host`.

use std::net::{IpAddr, Ipv6Addr};

use skate_config::{ForwardedHeader, Proxies};

/// What connected to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// An address, unmapped: a dual-stack socket reports an IPv4 client
    /// as `::ffff:192.0.2.1`, which is read as `192.0.2.1`.
    Ip(IpAddr),
    /// Something on this machine, over the server's Unix socket, which
    /// has no address.
    Unix,
}

impl Peer {
    /// The peer of a TCP connection, unmapped.
    pub fn tcp(address: IpAddr) -> Peer {
        Peer::Ip(address.to_canonical())
    }
}

/// Who a request is from, as the program sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    /// `None` over a Unix socket that no proxy setting covers, and when a
    /// trusted proxy on it named no client.
    pub client: Option<IpAddr>,
    /// A trusted proxy said the client used HTTPS.
    pub https: bool,
    /// The host a trusted proxy said the client asked for, as written:
    /// `None` when there's no trusted proxy or it said none, and the
    /// request's `Host` is the client's.
    pub host: Option<String>,
    /// A forwarding header the server didn't read, because the peer
    /// isn't trusted: its name, for the warning that says so.
    pub ignored: Option<&'static str>,
}

/// The headers a proxy names the client, its scheme or its host in.
const FORWARDING: [&str; 4] = [
    "x-forwarded-for",
    "forwarded",
    "x-forwarded-proto",
    "x-forwarded-host",
];

/// Who sent a request that arrived from `peer` with `headers` (names
/// lowercase), under `proxies`.
pub fn sender(peer: Peer, headers: &[(String, String)], proxies: &Proxies) -> Sender {
    let own = match peer {
        Peer::Ip(address) => Some(address),
        Peer::Unix => None,
    };
    let trusted = match peer {
        Peer::Ip(address) => proxies.trusts(address),
        Peer::Unix => proxies.trusts_unix(),
    };
    let header = match (trusted, proxies.header) {
        (true, Some(header)) => header,
        _ => {
            let ignored = FORWARDING
                .into_iter()
                .find(|name| headers.iter().any(|(sent, _)| sent == name));
            return Sender {
                client: own,
                https: false,
                host: None,
                ignored,
            };
        }
    };
    let values = |name: &str| -> Vec<&str> {
        headers
            .iter()
            .filter(|(sent, _)| sent == name)
            .map(|(_, value)| value.as_str())
            .collect()
    };
    let (hops, https, host) = match header {
        ForwardedHeader::XForwardedFor => {
            let hops = values("x-forwarded-for")
                .into_iter()
                .flat_map(|value| value.split(','))
                .map(|entry| read_address(entry.trim()))
                .map(|address| Hop {
                    address,
                    https: None,
                    host: None,
                })
                .collect::<Vec<_>>();
            // Read only when it's one value, which the proxy that
            // connected set, replacing any the client sent. A proxy that
            // doesn't set it passes the client's own through, and one
            // that appends leaves the client's beside its own: two
            // values can't say which is whose, so neither is taken.
            let protos = values("x-forwarded-proto")
                .into_iter()
                .flat_map(|value| value.split(','))
                .collect::<Vec<_>>();
            let https = match protos.as_slice() {
                [proto] => Some(proto.trim().eq_ignore_ascii_case("https")),
                _ => None,
            };
            let host = values("x-forwarded-host")
                .into_iter()
                .flat_map(|value| value.split(','))
                .next_back()
                .map(|host| host.trim().to_string());
            (hops, https, host)
        }
        ForwardedHeader::Forwarded => {
            let hops = values("forwarded")
                .into_iter()
                .flat_map(elements)
                .collect::<Vec<_>>();
            (hops, None, None)
        }
    };
    let chosen = choose(&hops, proxies);
    match chosen {
        // The header named a client: its own `proto=` says how it
        // connected, or `x-forwarded-proto` does.
        Some(hop) => Sender {
            client: hop.address,
            https: hop.https.or(https).unwrap_or(false),
            host: hop.host.or(host),
            ignored: None,
        },
        // No header, or one that doesn't read: the peer, as if none had
        // been sent, and the scheme and host it connected with.
        None => Sender {
            client: own,
            https: false,
            host: None,
            ignored: None,
        },
    }
}

/// One entry of a forwarding header: the address it names, if it reads
/// as one, and the scheme and host it says (`Forwarded`'s `proto=` and
/// `host=`).
#[derive(Debug, Clone)]
struct Hop {
    address: Option<IpAddr>,
    https: Option<bool>,
    host: Option<String>,
}

/// The entry that names the client: from the right, past every trusted
/// proxy. `None` for no entries, or one that doesn't read before the
/// client is found. When every entry is a proxy, the leftmost is the
/// furthest the proxies saw.
fn choose(hops: &[Hop], proxies: &Proxies) -> Option<Hop> {
    for hop in hops.iter().rev() {
        let address = hop.address?.to_canonical();
        if !proxies.trusts(address) {
            return Some(Hop {
                address: Some(address),
                ..hop.clone()
            });
        }
    }
    hops.first().map(|hop| Hop {
        address: hop.address.map(|address| address.to_canonical()),
        ..hop.clone()
    })
}

/// RFC 7239's elements, `for=192.0.2.60;proto=http, for="[2001:db8::17]:4711"`,
/// each as a hop. A comma or semicolon inside quotes isn't a separator.
fn elements(value: &str) -> Vec<Hop> {
    split_outside_quotes(value, ',')
        .into_iter()
        .map(|element| {
            let mut hop = Hop {
                address: None,
                https: None,
                host: None,
            };
            for pair in split_outside_quotes(element, ';') {
                let Some((name, raw)) = pair.split_once('=') else {
                    continue;
                };
                let raw = raw.trim();
                let text = raw
                    .strip_prefix('"')
                    .and_then(|inner| inner.strip_suffix('"'))
                    .unwrap_or(raw);
                match name.trim().to_ascii_lowercase().as_str() {
                    "for" => hop.address = node(text),
                    "proto" => hop.https = Some(text.eq_ignore_ascii_case("https")),
                    "host" => hop.host = Some(text.to_string()),
                    _ => {}
                }
            }
            hop
        })
        .collect()
}

/// An `x-forwarded-for` entry: an address, or one with the port the
/// proxy saw (`192.0.2.60:4711`, `[2001:db8::17]:4711`), as some proxies
/// write it; an IPv6 address with no port may be bare or bracketed.
fn read_address(text: &str) -> Option<IpAddr> {
    if let Ok(address) = text.parse::<IpAddr>() {
        return Some(address);
    }
    if let Ok(socket) = text.parse::<std::net::SocketAddr>() {
        return Some(socket.ip());
    }
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    inner.parse::<Ipv6Addr>().ok().map(IpAddr::V6)
}

/// A `for=` node: `192.0.2.60`, `192.0.2.60:4711`, `[2001:db8::17]` or
/// `[2001:db8::17]:4711`. `unknown` and an obfuscated `_name` give no
/// address.
fn node(text: &str) -> Option<IpAddr> {
    if let Some(inner) = text.strip_prefix('[') {
        let (address, after) = inner.split_once(']')?;
        if !(after.is_empty() || after.starts_with(':')) {
            return None;
        }
        return address.parse::<Ipv6Addr>().ok().map(IpAddr::V6);
    }
    let address = text.split_once(':').map_or(text, |(address, _)| address);
    address.parse::<std::net::Ipv4Addr>().ok().map(IpAddr::V4)
}

/// `text` split at each `separator` that isn't inside double quotes.
fn split_outside_quotes(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut quoted, mut escaped, mut start) = (false, false, 0);
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            c if c == separator && !quoted => {
                parts.push(&text[start..at]);
                start = at + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use skate_config::{ProxyKind, TrustedProxy};

    fn proxies(entries: &[&str], header: ForwardedHeader) -> Proxies {
        let trusted = entries
            .iter()
            .map(|entry| {
                let kind = match *entry {
                    "unix" => ProxyKind::Unix,
                    entry => {
                        let (network, length) = entry.split_once('/').unwrap_or((entry, ""));
                        let network: IpAddr = network.parse().unwrap();
                        let full = if network.is_ipv4() { 32 } else { 128 };
                        ProxyKind::Range {
                            network,
                            length: length.parse().unwrap_or(full),
                        }
                    }
                };
                TrustedProxy { kind, at: 0..0 }
            })
            .collect();
        Proxies {
            trusted,
            header: Some(header),
        }
    }

    fn peer(text: &str) -> Peer {
        Peer::tcp(text.parse().unwrap())
    }

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    fn client(sender: &Sender) -> Option<String> {
        sender.client.map(|address| address.to_string())
    }

    use ForwardedHeader::{Forwarded, XForwardedFor};

    #[test]
    fn with_no_proxy_trusted_the_client_is_the_peer() {
        let sent = headers(&[("x-forwarded-for", "1.2.3.4")]);
        let sender = sender(peer("127.0.0.1"), &sent, &Proxies::default());
        assert_eq!(client(&sender).as_deref(), Some("127.0.0.1"));
        assert_eq!(sender.ignored, Some("x-forwarded-for"));
        // Nothing sent, nothing ignored.
        let sender = super::sender(peer("127.0.0.1"), &[], &Proxies::default());
        assert_eq!(sender.ignored, None);
    }

    #[test]
    fn a_mapped_peer_is_its_ipv4_address() {
        let sender = sender(peer("::ffff:192.0.2.1"), &[], &Proxies::default());
        assert_eq!(client(&sender).as_deref(), Some("192.0.2.1"));
        // And is trusted as one.
        let trusted = proxies(&["192.0.2.1"], XForwardedFor);
        let sent = headers(&[("x-forwarded-for", "203.0.113.9")]);
        let sender = super::sender(peer("::ffff:192.0.2.1"), &sent, &trusted);
        assert_eq!(client(&sender).as_deref(), Some("203.0.113.9"));
    }

    #[test]
    fn the_rightmost_address_that_isnt_a_proxy_is_the_client() {
        let loopback = proxies(&["127.0.0.1"], XForwardedFor);
        let sent = headers(&[("x-forwarded-for", "6.6.6.6, 203.0.113.9")]);
        let sender = sender(peer("127.0.0.1"), &sent, &loopback);
        // Not 6.6.6.6, which the client wrote itself.
        assert_eq!(client(&sender).as_deref(), Some("203.0.113.9"));
        assert_eq!(sender.ignored, None);
        // A proxy in a trusted range is skipped; with only loopback
        // trusted, it's the client.
        let sent = headers(&[("x-forwarded-for", "6.6.6.6, 203.0.113.9, 10.1.2.3")]);
        let sender = super::sender(peer("127.0.0.1"), &sent, &loopback);
        assert_eq!(client(&sender).as_deref(), Some("10.1.2.3"));
        let both = proxies(&["127.0.0.1", "10.0.0.0/8"], XForwardedFor);
        let sender = super::sender(peer("127.0.0.1"), &sent, &both);
        assert_eq!(client(&sender).as_deref(), Some("203.0.113.9"));
        // Two header lines are one list, in the order they came.
        let sent = headers(&[
            ("x-forwarded-for", "6.6.6.6"),
            ("x-forwarded-for", "203.0.113.9, 10.1.2.3"),
        ]);
        let sender = super::sender(peer("127.0.0.1"), &sent, &both);
        assert_eq!(client(&sender).as_deref(), Some("203.0.113.9"));
        // Every entry a proxy: the leftmost, the furthest they saw.
        let sent = headers(&[("x-forwarded-for", "10.0.0.7, 10.0.0.8")]);
        let sender = super::sender(peer("127.0.0.1"), &sent, &both);
        assert_eq!(client(&sender).as_deref(), Some("10.0.0.7"));
    }

    /// The host a trusted proxy forwards is the client's: the last
    /// `x-forwarded-host`, which the proxy that connected wrote, or the
    /// `host=` of the `forwarded` entry naming the client, not one the
    /// client wrote to its left. From any other peer it's ignored, and
    /// with none forwarded the request's `Host` stands.
    // describes: "tools/skate-toml/http#hosts"
    #[test]
    fn the_host_is_read_from_a_trusted_peer_only() {
        let loopback = proxies(&["127.0.0.1"], XForwardedFor);
        let sent = headers(&[
            ("x-forwarded-for", "203.0.113.9"),
            ("x-forwarded-host", "evil.example, shop.example"),
        ]);
        let trusted = sender(peer("127.0.0.1"), &sent, &loopback);
        assert_eq!(trusted.host.as_deref(), Some("shop.example"));
        let untrusted = sender(peer("198.51.100.4"), &sent, &loopback);
        assert_eq!(untrusted.host, None);
        assert_eq!(untrusted.ignored, Some("x-forwarded-for"));
        let bare = headers(&[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(sender(peer("127.0.0.1"), &bare, &loopback).host, None);

        let rfc = proxies(&["127.0.0.1"], Forwarded);
        let sent = headers(&[(
            "forwarded",
            "for=6.6.6.6;host=evil.example, for=203.0.113.9;host=shop.example:8443",
        )]);
        let trusted = sender(peer("127.0.0.1"), &sent, &rfc);
        assert_eq!(trusted.host.as_deref(), Some("shop.example:8443"));
    }

    #[test]
    fn an_untrusted_peer_is_the_client_whatever_it_sends() {
        let loopback = proxies(&["127.0.0.1"], XForwardedFor);
        let sent = headers(&[
            ("x-forwarded-for", "6.6.6.6, 203.0.113.9"),
            ("x-forwarded-proto", "https"),
        ]);
        let sender = sender(peer("198.51.100.4"), &sent, &loopback);
        assert_eq!(client(&sender).as_deref(), Some("198.51.100.4"));
        assert!(!sender.https);
        assert_eq!(sender.ignored, Some("x-forwarded-for"));
    }

    #[test]
    fn a_header_that_doesnt_read_leaves_the_peer() {
        let loopback = proxies(&["127.0.0.1"], XForwardedFor);
        for value in ["", "nonsense", "203.0.113.9:x", "6.6.6.6, garbage", "[::1"] {
            let sent = headers(&[("x-forwarded-for", value)]);
            let sender = sender(peer("127.0.0.1"), &sent, &loopback);
            assert_eq!(client(&sender).as_deref(), Some("127.0.0.1"), "{value}");
        }
        // A bad entry left of the client is never reached.
        let sent = headers(&[("x-forwarded-for", "garbage, 203.0.113.9")]);
        let sender = sender(peer("127.0.0.1"), &sent, &loopback);
        assert_eq!(client(&sender).as_deref(), Some("203.0.113.9"));
    }

    #[test]
    fn the_scheme_is_read_from_a_trusted_peer_only() {
        let loopback = proxies(&["127.0.0.1"], XForwardedFor);
        let sent = headers(&[
            ("x-forwarded-for", "203.0.113.9"),
            ("x-forwarded-proto", "https"),
        ]);
        assert!(sender(peer("127.0.0.1"), &sent, &loopback).https);
        // `http` is `http`, not "anything but nothing".
        let sent = headers(&[
            ("x-forwarded-for", "203.0.113.9"),
            ("x-forwarded-proto", "http"),
        ]);
        assert!(!sender(peer("127.0.0.1"), &sent, &loopback).https);
        // Two values, one perhaps the client's beside the proxy's, in
        // one line or two: neither is taken.
        for sent in [
            headers(&[
                ("x-forwarded-for", "203.0.113.9"),
                ("x-forwarded-proto", "http, https"),
            ]),
            headers(&[
                ("x-forwarded-for", "203.0.113.9"),
                ("x-forwarded-proto", "https"),
                ("x-forwarded-proto", "https"),
            ]),
        ] {
            assert!(!sender(peer("127.0.0.1"), &sent, &loopback).https);
        }
    }

    /// Some proxies write the port they saw beside the address. Read as
    /// the address alone; without it, every client became the proxy.
    #[test]
    fn an_entry_with_a_port_is_its_address() {
        let loopback = proxies(&["127.0.0.1"], XForwardedFor);
        for (value, expected) in [
            ("203.0.113.9:4711", "203.0.113.9"),
            ("[2001:db8::17]:4711", "2001:db8::17"),
            ("[2001:db8::17]", "2001:db8::17"),
            ("2001:db8::17", "2001:db8::17"),
            ("6.6.6.6, 203.0.113.9:80, 127.0.0.1:5000", "203.0.113.9"),
        ] {
            let sent = headers(&[("x-forwarded-for", value)]);
            let sender = sender(peer("127.0.0.1"), &sent, &loopback);
            assert_eq!(client(&sender).as_deref(), Some(expected), "{value}");
        }
    }

    #[test]
    fn forwarded_is_read_with_quoted_ipv6_and_ports() {
        let loopback = proxies(&["127.0.0.1", "10.0.0.0/8"], Forwarded);
        let sent = headers(&[
            ("x-forwarded-for", "6.6.6.6"),
            (
                "forwarded",
                "for=6.6.6.6, for=\"[2001:db8:cafe::17]:4711\";proto=https;by=10.0.0.1, for=10.0.0.2:80",
            ),
        ]);
        let sender = sender(peer("127.0.0.1"), &sent, &loopback);
        assert_eq!(client(&sender).as_deref(), Some("2001:db8:cafe::17"));
        assert!(sender.https);
        // x-forwarded-for alone is ignored when `forwarded` is the header.
        let sent = headers(&[("x-forwarded-for", "203.0.113.9")]);
        let sender = super::sender(peer("127.0.0.1"), &sent, &loopback);
        assert_eq!(client(&sender).as_deref(), Some("127.0.0.1"));
        // So is x-forwarded-proto.
        let sent = headers(&[
            ("forwarded", "for=203.0.113.9"),
            ("x-forwarded-proto", "https"),
        ]);
        let sender = super::sender(peer("127.0.0.1"), &sent, &loopback);
        assert_eq!(client(&sender).as_deref(), Some("203.0.113.9"));
        assert!(!sender.https);
        // A quoted comma doesn't split an element; `unknown` doesn't read.
        let sent = headers(&[("forwarded", "for=unknown;by=\"a,b\"")]);
        let sender = super::sender(peer("127.0.0.1"), &sent, &loopback);
        assert_eq!(client(&sender).as_deref(), Some("127.0.0.1"));
        // An unquoted IPv6 node isn't valid RFC 7239, and isn't read.
        let sent = headers(&[("forwarded", "for=2001:db8::1")]);
        let sender = super::sender(peer("127.0.0.1"), &sent, &loopback);
        assert_eq!(client(&sender).as_deref(), Some("127.0.0.1"));
    }

    #[test]
    fn a_unix_socket_has_no_client_unless_unix_is_trusted() {
        let sent = headers(&[("x-forwarded-for", "203.0.113.9")]);
        let sender = sender(Peer::Unix, &sent, &Proxies::default());
        assert_eq!(sender.client, None);
        assert_eq!(sender.ignored, Some("x-forwarded-for"));
        let unix = proxies(&["unix"], XForwardedFor);
        let sender = super::sender(Peer::Unix, &sent, &unix);
        assert_eq!(client(&sender).as_deref(), Some("203.0.113.9"));
        // Trusted, but naming no one: still nobody.
        let sender = super::sender(Peer::Unix, &[], &unix);
        assert_eq!(sender.client, None);
        // `unix` trusts the socket, not loopback over TCP.
        let sender = super::sender(peer("127.0.0.1"), &sent, &unix);
        assert_eq!(client(&sender).as_deref(), Some("127.0.0.1"));
    }
}
