//! `[profiles.<name>.http] trustedProxies` and `forwardedHeader`: which
//! peers may say who the client is, and the one header they say it in.

use std::net::IpAddr;
use std::ops::Range;

/// A profile's trusted proxies, with the header they set. With none
/// trusted, every request's client is the peer that connected and no
/// header is read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proxies {
    pub trusted: Vec<TrustedProxy>,
    /// `Some` whenever `trusted` isn't empty: one without the other is
    /// refused (E0768).
    pub header: Option<ForwardedHeader>,
}

impl Proxies {
    /// As the server uses them: no proxy is trusted without a header to
    /// read, which the file is refused for anyway (E0768).
    pub(crate) fn checked(self) -> Proxies {
        if self.header.is_none() {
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
    /// Addresses whose first `length` bits are `network`'s: one address
    /// when `length` is the family's whole width.
    Range { network: IpAddr, length: u8 },
    /// `'unix'`: whatever connects to the server's Unix socket.
    Unix,
}

impl TrustedProxy {
    /// Whether `address` (already unmapped) is in this entry.
    pub fn covers(&self, address: IpAddr) -> bool {
        match (self.kind, address) {
            (ProxyKind::Unix, _) => false,
            (ProxyKind::Range { network, length }, address) => in_range(network, length, address),
        }
    }

    /// As it would be written in `skate.toml`: `127.0.0.1`, `10.0.0.0/8`
    /// or `unix`.
    pub fn text(&self) -> String {
        match self.kind {
            ProxyKind::Unix => "unix".to_string(),
            ProxyKind::Range { network, length } if length == width(network) => network.to_string(),
            ProxyKind::Range { network, length } => format!("{network}/{length}"),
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

fn width(address: IpAddr) -> u8 {
    match address {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

fn bits(address: IpAddr) -> u128 {
    match address {
        IpAddr::V4(v4) => u128::from(v4.to_bits()),
        IpAddr::V6(v6) => v6.to_bits(),
    }
}

/// Whether `address` has `network`'s first `length` bits, in the same
/// family.
fn in_range(network: IpAddr, length: u8, address: IpAddr) -> bool {
    if network.is_ipv4() != address.is_ipv4() {
        return false;
    }
    let shift = u32::from(width(network) - length);
    // A shift by the whole width (`/0`) is refused when the file is read,
    // and would overflow here.
    shift >= 128 || bits(network) >> shift == bits(address) >> shift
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
    let (address, length) = match text.split_once('/') {
        Some((address, length)) => (address, Some(length)),
        None => (text, None),
    };
    let Ok(network) = address.parse::<IpAddr>() else {
        return Err(not_an_address(text, address));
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
        return Err((
            format!(
                "`'{text}'` is an IPv4 address written as IPv6, and the server reads such a peer as its IPv4 address"
            ),
            format!("write it as IPv4: `'{suggested}'`"),
        ));
    }
    let full = width(network);
    let Some(length) = length else {
        return Ok(ProxyKind::Range {
            network,
            length: full,
        });
    };
    let decimal = !length.is_empty()
        && length.bytes().all(|b| b.is_ascii_digit())
        && !(length.len() > 1 && length.starts_with('0'));
    let length = match length.parse::<u8>() {
        Ok(length) if decimal && length <= full => length,
        _ => {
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
    };
    if length == 0 {
        return Err((
            format!("`'{text}'` is every {} address, so anyone could say who the client is", family(network)),
            "list only the addresses your proxies connect from, such as `'127.0.0.1'` for one on this machine or `'10.0.0.0/8'` for a private network".to_string(),
        ));
    }
    let masked = mask(network, length);
    if masked != network {
        return Err((
            format!(
                "`'{text}'` has bits set past its first {length}, so it's an address, not the start of a range"
            ),
            format!(
                "write the range from its first address, `'{masked}/{length}'`, or the one address, `'{network}'`"
            ),
        ));
    }
    Ok(ProxyKind::Range { network, length })
}

/// Why `text` (whose address part is `address`) isn't an address or a
/// range.
fn not_an_address(text: &str, address: &str) -> (String, String) {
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
            format!("`'{text}'` has a port, and a proxy is trusted by its address"),
            format!("write the address alone: `'{before}'`"),
        );
    }
    if address.eq_ignore_ascii_case("localhost") {
        return (
            format!("`'{text}'` is a host name, and a proxy is trusted by its address"),
            "write the addresses it stands for: `'127.0.0.1'` and `'::1'`".to_string(),
        );
    }
    (
        format!("`'{text}'` isn't an IP address or a range"),
        "write an address, such as `'127.0.0.1'`, a range, such as `'10.0.0.0/8'`, or `'unix'`"
            .to_string(),
    )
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

/// `address` with every bit past the first `length` cleared.
fn mask(address: IpAddr, length: u8) -> IpAddr {
    let shift = u32::from(width(address) - length);
    let kept = if shift >= 128 {
        0
    } else {
        (bits(address) >> shift) << shift
    };
    match address {
        IpAddr::V4(_) => IpAddr::V4(std::net::Ipv4Addr::from_bits(kept as u32)),
        IpAddr::V6(_) => IpAddr::V6(std::net::Ipv6Addr::from_bits(kept)),
    }
}
