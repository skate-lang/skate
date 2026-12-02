//! `[profiles.<name>.http] trustedProxies`, `forwardedHeader` and
//! `scheme`: which peers may say who the client is, the one header they
//! say it in, and how clients reach them; and the entries of
//! `[http] blockedCidrs`, read as the proxies' are.

use std::net::IpAddr;
use std::ops::Range;

use crate::cidr::{Cidr, Refusal, width};

/// A profile's trusted proxies, with the header they set. With none
/// trusted, every request's client is the peer that connected and no
/// header is read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proxies {
    pub trusted: Vec<TrustedProxy>,
    /// `Some` whenever `trusted` isn't empty: one without the other is
    /// refused (E0768).
    pub header: Option<ForwardedHeader>,
    /// How clients reach the proxies, the scheme of every request
    /// through one. `Some` whenever `trusted` isn't empty, as `header`.
    pub scheme: Option<Scheme>,
}

impl Proxies {
    /// As the server uses them: no proxy is trusted without a header to
    /// read and a scheme, which the file is refused for anyway (E0768).
    pub(crate) fn checked(self) -> Proxies {
        if self.header.is_none() || self.scheme.is_none() {
            Proxies::default()
        } else {
            self
        }
    }

    /// Whether a peer at `address` is one of the proxies. A mapped
    /// address (`::ffff:10.0.0.1`) is read as its IPv4 one, as the
    /// server reads a dual-stack socket's peer.
    pub fn trusts(&self, address: IpAddr) -> bool {
        let address = address.to_canonical();
        self.trusted.iter().any(|proxy| proxy.covers(address))
    }

    /// Whether whatever connects to the server's Unix socket is a proxy.
    pub fn trusts_unix(&self) -> bool {
        self.trusted
            .iter()
            .any(|proxy| proxy.kind == ProxyKind::Unix)
    }

    /// The list as it would be written in `skate.toml`, for a message
    /// and for comparing two versions of the file.
    pub fn texts(&self) -> Vec<String> {
        self.trusted.iter().map(TrustedProxy::text).collect()
    }
}

/// One entry of `trustedProxies`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedProxy {
    pub kind: ProxyKind,
    /// Where the entry is written, for a message about it.
    pub at: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyKind {
    /// The addresses of a range: one address when its length is the
    /// family's whole width.
    Range(Cidr),
    /// `'unix'`: whatever connects to the server's Unix socket.
    Unix,
}

impl TrustedProxy {
    /// Whether `address` (already unmapped) is in this entry.
    pub fn covers(&self, address: IpAddr) -> bool {
        match (self.kind, address) {
            (ProxyKind::Unix, _) => false,
            (ProxyKind::Range(range), address) => range.contains(address),
        }
    }

    /// As it would be written in `skate.toml`: `127.0.0.1`, `10.0.0.0/8`
    /// or `unix`.
    pub fn text(&self) -> String {
        match self.kind {
            ProxyKind::Unix => "unix".to_string(),
            ProxyKind::Range(range) if range.is_single() => range.network().to_string(),
            ProxyKind::Range(range) => range.to_string(),
        }
    }
}

/// How clients reach the trusted proxies: `scheme`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Https,
    Http,
}

impl Scheme {
    /// As `scheme` writes it.
    pub fn name(self) -> &'static str {
        match self {
            Scheme::Https => "https",
            Scheme::Http => "http",
        }
    }

    /// `scheme`'s value read, exactly as written.
    pub(crate) fn parse(text: &str) -> Option<Scheme> {
        match text {
            "https" => Some(Scheme::Https),
            "http" => Some(Scheme::Http),
            _ => None,
        }
    }
}

/// The header the trusted proxies set to name the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardedHeader {
    /// `x-forwarded-for: client, proxy1`, with `x-forwarded-proto` for
    /// the scheme: what nginx, HAProxy and most load balancers send.
    XForwardedFor,
    /// RFC 7239's `forwarded: for=client;proto=https`.
    Forwarded,
}

impl ForwardedHeader {
    /// The header's name, lowercase, as `forwardedHeader` writes it.
    pub fn name(self) -> &'static str {
        match self {
            ForwardedHeader::XForwardedFor => "x-forwarded-for",
            ForwardedHeader::Forwarded => "forwarded",
        }
    }

    /// `forwardedHeader`'s value read, exactly as written.
    pub(crate) fn parse(text: &str) -> Option<ForwardedHeader> {
        match text {
            "x-forwarded-for" => Some(ForwardedHeader::XForwardedFor),
            "forwarded" => Some(ForwardedHeader::Forwarded),
            _ => None,
        }
    }
}

/// One `trustedProxies` entry read, or what's wrong with it and the
/// line to write instead.
pub(crate) fn entry(text: &str) -> Result<ProxyKind, (String, String)> {
    if text == "unix" {
        return Ok(ProxyKind::Unix);
    }
    if text.eq_ignore_ascii_case("unix") || text.starts_with("unix:") {
        return Err((
            format!("`'{text}'` isn't a proxy: the server's own Unix socket is written `'unix'`"),
            "write `'unix'` to trust whatever connects to the server's Unix socket".to_string(),
        ));
    }
    range_entry(text, List::Proxies).map(ProxyKind::Range)
}

/// Which list of addresses an entry is in, for the words of a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum List {
    /// `trustedProxies`: a bare address is one address.
    Proxies,
    /// `blockedCidrs`: every entry is a CIDR, so a bare address is
    /// refused, an IPv6 one offering the `/64` a client usually holds.
    Blocked,
}

impl List {
    /// What an entry is matched by, after "and": "a proxy is trusted by
    /// its address".
    fn matched_by(self) -> &'static str {
        match self {
            List::Proxies => "a proxy is trusted by its address",
            List::Blocked => "a client is blocked by its address",
        }
    }
}

/// One entry of a list of addresses and ranges read: an address (one
/// address, but see [`List::Blocked`]) or a range, by [`Cidr::parse`]'s
/// rules, and never every address of a family. `Err` is what's wrong
/// and the line to write instead.
pub(crate) fn range_entry(text: &str, list: List) -> Result<Cidr, (String, String)> {
    let (address, length) = match text.split_once('/') {
        Some((address, length)) => (address, Some(length)),
        None => (text, None),
    };
    let Ok(network) = address.parse::<IpAddr>() else {
        return Err(not_an_address(text, address, list));
    };
    if let IpAddr::V6(v6) = network
        && let Some(v4) = v6.to_ipv4_mapped()
    {
        let suggested = match length {
            Some(length) => match length.parse::<u8>() {
                Ok(length) if (96..=128).contains(&length) => format!("{v4}/{}", length - 96),
                _ => v4.to_string(),
            },
            None => v4.to_string(),
        };
        let reads = match list {
            List::Proxies => "the server reads such a peer as its IPv4 address",
            List::Blocked => "the server reads such a client as its IPv4 address",
        };
        return Err((
            format!("`'{text}'` is an IPv4 address written as IPv6, and {reads}"),
            format!("write it as IPv4: `'{suggested}'`"),
        ));
    }
    let full = width(network);
    let range = match Cidr::parse(text) {
        Ok(range) => range,
        Err(Refusal::Bare(IpAddr::V6(_))) if list == List::Blocked => {
            let block = Cidr::of(network, 64);
            return Err((
                format!(
                    "`'{text}'` is one IPv6 address, and a client is usually given the whole `/64` it's in, so it could move to the next address"
                ),
                format!(
                    "block the `/64` it's in, `'{block}'`, or write the one address as `'{network}/128'`"
                ),
            ));
        }
        Err(Refusal::Bare(IpAddr::V4(_))) if list == List::Blocked => {
            return Err((
                format!("`'{text}'` is one address, and each entry of `blockedCidrs` is a CIDR"),
                format!("write the one address as `'{network}/32'`"),
            ));
        }
        Err(Refusal::Bare(address)) => Cidr::of(address, full),
        Err(Refusal::Length { length, .. }) => {
            return Err((
                format!(
                    "`/{length}` isn't a prefix length for {}: it's a number from 1 to {full}",
                    family(network)
                ),
                format!(
                    "write the range's length after `/`, such as `'{}'`",
                    example(network)
                ),
            ));
        }
        Err(Refusal::HostBits { length, masked, .. }) => {
            let one = match list {
                List::Blocked => format!("{network}/{full}"),
                _ => network.to_string(),
            };
            return Err((
                format!(
                    "`'{text}'` has bits set past its first {length}, so it's an address, not the start of a range"
                ),
                format!(
                    "write the range from its first address, `'{masked}/{length}'`, or the one address, `'{one}'`"
                ),
            ));
        }
        Err(Refusal::Address(_)) => return Err(not_an_address(text, address, list)),
    };
    if range.length() == 0 {
        return Err(match list {
            List::Proxies => (
                format!("`'{text}'` is every {} address, so anyone could say who the client is", family(network)),
                "list only the addresses your proxies connect from, such as `'127.0.0.1'` for one on this machine or `'10.0.0.0/8'` for a private network".to_string(),
            ),
            List::Blocked => (
                format!("`'{text}'` is every {} address, so every client would be refused", family(network)),
                "list only the CIDRs to refuse, such as `'198.51.100.0/24'`".to_string(),
            ),
        });
    }
    Ok(range)
}

/// Why `text` (whose address part is `address`) isn't an address or a
/// range.
fn not_an_address(text: &str, address: &str, list: List) -> (String, String) {
    if let Some(inner) = address.strip_prefix('[')
        && let Some((inside, _)) = inner.split_once(']')
        && inside.parse::<IpAddr>().is_ok()
    {
        return (
            format!("`'{text}'` has brackets, which are how a URL writes an IPv6 address"),
            format!("write the address alone: `'{inside}'`"),
        );
    }
    if let Some((before, _)) = address.rsplit_once(':')
        && before.parse::<std::net::Ipv4Addr>().is_ok()
    {
        return (
            format!("`'{text}'` has a port, and {}", list.matched_by()),
            format!("write the address alone: `'{before}'`"),
        );
    }
    if address.eq_ignore_ascii_case("localhost") {
        return (
            format!("`'{text}'` is a host name, and {}", list.matched_by()),
            "write the addresses it stands for: `'127.0.0.1'` and `'::1'`".to_string(),
        );
    }
    let help = match list {
        List::Proxies => {
            "write an address, such as `'127.0.0.1'`, a range, such as `'10.0.0.0/8'`, or `'unix'`"
        }
        List::Blocked => {
            "write a CIDR, such as `'198.51.100.0/24'`, or one address as `'203.0.113.7/32'`"
        }
    };
    let what = match list {
        List::Proxies => "an IP address or a range",
        List::Blocked => "a CIDR",
    };
    (format!("`'{text}'` isn't {what}"), help.to_string())
}

fn family(address: IpAddr) -> &'static str {
    if address.is_ipv4() { "IPv4" } else { "IPv6" }
}

fn example(address: IpAddr) -> &'static str {
    if address.is_ipv4() {
        "10.0.0.0/8"
    } else {
        "fd00::/8"
    }
}
