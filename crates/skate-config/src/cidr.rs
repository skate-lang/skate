//! IP ranges written as CIDR (`198.51.100.0/24`): the one reader behind
//! `trustedProxies`, `blockedAddresses`, `@skate.network`'s `Cidr` and
//! the outbound client's private ranges. It says what's wrong with a
//! range as a [`Refusal`]; each caller words it for where it was written.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// A range of addresses: those whose first `length` bits are
/// `network`'s. `network` has no bits set past `length`, so two ranges
/// are equal exactly when they hold the same addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cidr {
    network: IpAddr,
    length: u8,
}

/// Why text isn't a range, for the caller to word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The part before `/` (all of it, without one) isn't an address.
    Address(String),
    /// No `/`: one address, which as a range is written `/32` or `/128`.
    Bare(IpAddr),
    /// The text after `/` isn't a decimal number from 0 to the family's
    /// width, without leading zeros.
    Length { address: IpAddr, length: String },
    /// Bits are set past the prefix: `masked` is the range's start.
    HostBits {
        address: IpAddr,
        length: u8,
        masked: IpAddr,
    },
}

/// How many bits an address of `address`'s family has.
pub fn width(address: IpAddr) -> u8 {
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

/// `address` with every bit past the first `length` cleared.
pub fn mask(address: IpAddr, length: u8) -> IpAddr {
    let length = length.min(width(address));
    let shift = u32::from(width(address) - length);
    let kept = if shift >= 128 {
        0
    } else {
        (bits(address) >> shift) << shift
    };
    match address {
        IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::from_bits(kept as u32)),
        IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::from_bits(kept)),
    }
}

impl Cidr {
    /// The range of `length` bits `address` is in: bits past it cleared,
    /// and `length` no more than the family's width.
    pub fn of(address: IpAddr, length: u8) -> Cidr {
        let length = length.min(width(address));
        Cidr {
            network: mask(address, length),
            length,
        }
    }

    /// A range written out, for a table of fixed ranges: `network` must
    /// have no bits set past `length`.
    pub const fn v4(network: [u8; 4], length: u8) -> Cidr {
        Cidr {
            network: IpAddr::V4(Ipv4Addr::new(
                network[0], network[1], network[2], network[3],
            )),
            length,
        }
    }

    /// As [`Cidr::v4`], for IPv6, from its eight groups.
    pub const fn v6(groups: [u16; 8], length: u8) -> Cidr {
        Cidr {
            network: IpAddr::V6(Ipv6Addr::new(
                groups[0], groups[1], groups[2], groups[3], groups[4], groups[5], groups[6],
                groups[7],
            )),
            length,
        }
    }

    /// `text` read strictly: an address as `std::net` reads it (no
    /// leading zeros, no shortened IPv4, no zone), `/`, and a decimal
    /// length no longer than the family's, without leading zeros, with
    /// no bits set past it. A bare address is refused ([`Refusal::Bare`]):
    /// a caller that takes one as a single address reads it first.
    pub fn parse(text: &str) -> Result<Cidr, Refusal> {
        let Some((address, length)) = text.split_once('/') else {
            return Err(match text.parse::<IpAddr>() {
                Ok(address) => Refusal::Bare(address),
                Err(_) => Refusal::Address(text.to_string()),
            });
        };
        let Ok(address) = address.parse::<IpAddr>() else {
            return Err(Refusal::Address(address.to_string()));
        };
        let decimal = !length.is_empty()
            && length.bytes().all(|b| b.is_ascii_digit())
            && !(length.len() > 1 && length.starts_with('0'));
        let parsed = match length.parse::<u8>() {
            Ok(parsed) if decimal && parsed <= width(address) => parsed,
            _ => {
                return Err(Refusal::Length {
                    address,
                    length: length.to_string(),
                });
            }
        };
        let masked = mask(address, parsed);
        if masked != address {
            return Err(Refusal::HostBits {
                address,
                length: parsed,
                masked,
            });
        }
        Ok(Cidr {
            network: address,
            length: parsed,
        })
    }

    /// The first address.
    pub fn network(self) -> IpAddr {
        self.network
    }

    /// How many leading bits every address in it shares.
    pub fn length(self) -> u8 {
        self.length
    }

    /// Whether this is one address: its length is the family's width.
    pub fn is_single(self) -> bool {
        self.length == width(self.network)
    }

    /// Whether `address` is in it: same family, same first `length`
    /// bits. A mapped IPv6 address isn't in an IPv4 range.
    pub fn contains(self, address: IpAddr) -> bool {
        self.network.is_ipv4() == address.is_ipv4() && mask(address, self.length) == self.network
    }

    /// Whether every address of `other` is in this range: the same
    /// family, at least as long, and its start inside this one.
    pub fn covers(self, other: Cidr) -> bool {
        other.length >= self.length && self.contains(other.network)
    }

    /// Whether the two hold any address in common: one covers the other.
    pub fn overlaps(self, other: Cidr) -> bool {
        self.covers(other) || other.covers(self)
    }
}

/// `198.51.100.0/24`, the network in its canonical text and the length.
impl fmt::Display for Cidr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.network, self.length)
    }
}

/// IPv4 ranges first, then by first address, then the wider range
/// first: `10.0.0.0/8 < 10.0.0.0/16 < 10.1.0.0/16`.
impl Ord for Cidr {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let key = |c: &Cidr| (c.network.is_ipv6(), bits(c.network), c.length);
        key(self).cmp(&key(other))
    }
}

impl PartialOrd for Cidr {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(text: &str) -> Cidr {
        Cidr::parse(text).expect(text)
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().expect(text)
    }

    #[test]
    fn a_range_reads_and_writes_back() {
        for (text, shown) in [
            ("198.51.100.0/24", "198.51.100.0/24"),
            ("0.0.0.0/0", "0.0.0.0/0"),
            ("192.0.2.1/32", "192.0.2.1/32"),
            ("2001:DB8::/32", "2001:db8::/32"),
            ("::/0", "::/0"),
        ] {
            assert_eq!(range(text).to_string(), shown);
        }
    }

    #[test]
    fn each_refusal_is_told_apart() {
        assert_eq!(
            Cidr::parse("198.51.100.7/24"),
            Err(Refusal::HostBits {
                address: ip("198.51.100.7"),
                length: 24,
                masked: ip("198.51.100.0"),
            })
        );
        assert_eq!(
            Cidr::parse("192.0.2.1"),
            Err(Refusal::Bare(ip("192.0.2.1")))
        );
        for (text, length) in [
            ("10.0.0.0/33", "33"),
            ("2001:db8::/129", "129"),
            ("10.0.0.0/08", "08"),
            ("10.0.0.0/", ""),
            ("10.0.0.0/+8", "+8"),
        ] {
            assert!(
                matches!(Cidr::parse(text), Err(Refusal::Length { length: l, .. }) if l == length),
                "{text}"
            );
        }
        assert_eq!(
            Cidr::parse("010.0.0.0/8"),
            Err(Refusal::Address("010.0.0.0".to_string()))
        );
    }

    /// The first and last address of a range are in it; the ones on
    /// either side aren't; the other family never is.
    #[test]
    fn containment_has_edges() {
        let block = range("198.51.100.0/24");
        assert!(block.contains(ip("198.51.100.0")));
        assert!(block.contains(ip("198.51.100.255")));
        assert!(!block.contains(ip("198.51.99.255")));
        assert!(!block.contains(ip("198.51.101.0")));
        assert!(!block.contains(ip("::ffff:198.51.100.1")));
        assert!(range("::/0").contains(ip("2001:db8::1")));
        assert!(!range("::/0").contains(ip("192.0.2.1")));
        assert!(range("0.0.0.0/0").contains(ip("192.0.2.1")));

        let wide = range("10.0.0.0/8");
        assert!(wide.covers(range("10.1.0.0/16")));
        assert!(wide.covers(wide));
        assert!(!wide.covers(range("0.0.0.0/0")));
        assert!(!wide.covers(range("11.0.0.0/16")));
        assert!(!range("::/0").covers(wide));
    }

    #[test]
    fn a_range_is_made_from_an_address() {
        assert_eq!(
            Cidr::of(ip("2001:db8:1:2:3:4:5:6"), 64),
            range("2001:db8:1:2::/64")
        );
        assert_eq!(Cidr::of(ip("192.0.2.77"), 24), range("192.0.2.0/24"));
        assert_eq!(Cidr::of(ip("192.0.2.77"), 64), range("192.0.2.77/32"));
    }

    #[test]
    fn ranges_are_ordered() {
        let mut list = [
            range("::/0"),
            range("10.1.0.0/16"),
            range("10.0.0.0/16"),
            range("10.0.0.0/8"),
        ];
        list.sort();
        let shown: Vec<String> = list.iter().map(Cidr::to_string).collect();
        assert_eq!(shown, ["10.0.0.0/8", "10.0.0.0/16", "10.1.0.0/16", "::/0"]);
    }
}
