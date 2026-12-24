//! `@skate.network`: IP addresses and CIDRs.
//!
//! An `IpAddress` is `opaque(bytes)`: 4 bytes for IPv4, 16 for IPv6, in
//! network order, so `==` on two of them compares the bytes and a mapped
//! address (`::ffff:192.0.2.1`, 16 bytes) is never equal to the IPv4 one
//! (4). What parses is exactly what `std::net` reads, which is RFC 4291's
//! text and strict dotted-decimal IPv4 (no leading zeros, no shortened
//! forms); the rest of this file is only about saying why something
//! didn't.
//!
//! A `Cidr` is `opaque(bytes)` too: its first address's 4 or 16 bytes
//! and then its prefix length, one byte. Its first address has no bits
//! set past the prefix, so `==` on the bytes compares ranges. It's read
//! by `skate_config::cidr`, the reader `trustedProxies` and
//! `blockedCidrs` use.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use skate_config::cidr::{Cidr, Refusal};
use skate_vm::{Args, Trap, Value, Vm};

use crate::{Natives, ordering, panic, wrong};

pub(crate) const NATIVES: Natives = &[
    ("@skate.network.IpAddress.parse", parse),
    // A hook's native is named for its package, not its type.
    ("@skate.network.@compare", compare),
    ("@skate.network.@toString", to_string),
    ("@skate.network.Cidr.parse", parse_range),
    ("@skate.network.Cidr.fromAddress", from_address),
    ("@skate.network.Cidr.contains", contains),
    ("@skate.network.Cidr.containsCidr", contains_cidr),
    ("@skate.network.Cidr.address", range_address),
    ("@skate.network.Cidr.prefixLength", prefix_length),
    ("@skate.network.compareRanges", compare_ranges),
];

/// `text` read as an IP address, by the rules `IpAddress.parse` follows.
pub fn read(text: &str) -> Option<IpAddr> {
    text.parse().ok()
}

/// An `IpAddress` value holding `address`.
pub fn to_value(address: IpAddr) -> Value {
    Value::bytes(match address {
        IpAddr::V4(v4) => v4.octets().to_vec(),
        IpAddr::V6(v6) => v6.octets().to_vec(),
    })
}

/// The address an `IpAddress` value holds.
fn address(value: &Value) -> Result<IpAddr, Trap> {
    let Value::Bytes(data) = value else {
        return Err(wrong("an `IpAddress` that isn't bytes"));
    };
    if let Ok(v4) = <[u8; 4]>::try_from(&data[..]) {
        Ok(IpAddr::V4(Ipv4Addr::from(v4)))
    } else if let Ok(v6) = <[u8; 16]>::try_from(&data[..]) {
        Ok(IpAddr::V6(Ipv6Addr::from(v6)))
    } else {
        Err(wrong("an `IpAddress` that is neither 4 nor 16 bytes"))
    }
}

/// `IpAddress.parse(text)`.
fn parse(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    if let Some(address) = read(&text) {
        return Ok(Value::ok(to_value(address)));
    }
    let reason = reason(&text);
    Ok(refuse(vm, text, reason, "address"))
}

/// An `InvalidAddress` failure: `text` isn't an `address` or a `range`.
fn refuse(vm: &Vm<'_>, text: String, reason: String, kind: &str) -> Value {
    let error = vm.std_record(
        "InvalidAddress",
        &[
            ("text", Value::str(text)),
            ("reason", Value::str(reason)),
            ("kind", Value::str(kind)),
        ],
    );
    Value::failure(error, Vec::new())
}

/// A `Cidr` value holding `range`.
pub fn range_to_value(range: Cidr) -> Value {
    let mut data = match range.network() {
        IpAddr::V4(v4) => v4.octets().to_vec(),
        IpAddr::V6(v6) => v6.octets().to_vec(),
    };
    data.push(range.length());
    Value::bytes(data)
}

/// The range a `Cidr` value holds.
fn range(value: &Value) -> Result<Cidr, Trap> {
    let Value::Bytes(data) = value else {
        return Err(wrong("a `Cidr` that isn't bytes"));
    };
    let Some((&length, address)) = data.split_last() else {
        return Err(wrong("a `Cidr` with no bytes"));
    };
    let address = if let Ok(v4) = <[u8; 4]>::try_from(address) {
        IpAddr::V4(Ipv4Addr::from(v4))
    } else if let Ok(v6) = <[u8; 16]>::try_from(address) {
        IpAddr::V6(Ipv6Addr::from(v6))
    } else {
        return Err(wrong("a `Cidr` that is neither 5 nor 17 bytes"));
    };
    Ok(Cidr::of(address, length))
}

/// `Cidr.parse(text)`.
fn parse_range(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let text = vm.arg(args, 0).as_str().to_string();
    match Cidr::parse(&text) {
        Ok(range) => Ok(Value::ok(range_to_value(range))),
        Err(refusal) => {
            let reason = range_reason(&text, refusal);
            Ok(refuse(vm, text, reason, "cidr"))
        }
    }
}

/// Why `text` isn't a range, and what to write instead.
fn range_reason(text: &str, refusal: Refusal) -> String {
    match refusal {
        Refusal::Bare(address) => {
            let whole = if address.is_ipv4() { 32 } else { 128 };
            format!(
                "it's one address, and a CIDR has its prefix length after `/`: the CIDR of that address alone is `{address}/{whole}`"
            )
        }
        Refusal::Length { address, length } => {
            let (family, whole) = if address.is_ipv4() {
                ("IPv4", 32)
            } else {
                ("IPv6", 128)
            };
            format!(
                "`/{length}` isn't a prefix length for {family}, which is a whole number from 0 to {whole} with no leading zeros"
            )
        }
        Refusal::HostBits { length, masked, .. } => format!(
            "it has bits set past its first {length}, so it's an address inside a CIDR rather than the CIDR: the CIDR is `{masked}/{length}`"
        ),
        Refusal::Address(address) => {
            if text.contains('/') {
                format!("before `/`, {}", reason(&address))
            } else {
                reason(&address)
            }
        }
    }
}

/// `Cidr.fromAddress(address, ipv4Bits, ipv6Bits)`: the range of the
/// family's number of bits that the address is in.
fn from_address(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let address = address(vm.arg(args, 0))?;
    let (name, bits, whole) = match address {
        IpAddr::V4(_) => ("ipv4Bits", vm.arg(args, 1).as_int(), 32),
        IpAddr::V6(_) => ("ipv6Bits", vm.arg(args, 2).as_int(), 128),
    };
    let Some(length) = u8::try_from(bits).ok().filter(|&b| b <= whole) else {
        return Err(panic(format!(
            "`{name}` is {bits}, and an IPv{} address has {whole} bits: give a number from 0 to {whole}",
            if whole == 32 { 4 } else { 6 }
        )));
    };
    Ok(range_to_value(Cidr::of(address, length)))
}

/// `cidr.contains(address)`.
fn contains(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let within = range(vm.arg(args, 0))?;
    let address = address(vm.arg(args, 1))?;
    Ok(Value::Bool(within.contains(address)))
}

/// `cidr.containsCidr(other)`.
fn contains_cidr(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let within = range(vm.arg(args, 0))?;
    let other = range(vm.arg(args, 1))?;
    Ok(Value::Bool(within.covers(other)))
}

/// `cidr.address`: the first address.
fn range_address(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(to_value(range(vm.arg(args, 0))?.network()))
}

/// `cidr.prefixLength`.
fn prefix_length(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::Int(i64::from(range(vm.arg(args, 0))?.length())))
}

/// IPv4 ranges first, then by first address, then the wider first.
fn compare_ranges(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let left = range(vm.arg(args, 0))?;
    let right = range(vm.arg(args, 1))?;
    Ok(ordering(left.cmp(&right)))
}

/// IPv4 before IPv6, then numeric order within a family, which for
/// bytes in network order is their order byte by byte.
fn compare(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    let key = |address: IpAddr| match address {
        IpAddr::V4(v4) => (4, v4.to_bits() as u128),
        IpAddr::V6(v6) => (6, v6.to_bits()),
    };
    let left = key(address(vm.arg(args, 0))?);
    let right = key(address(vm.arg(args, 1))?);
    Ok(ordering(left.cmp(&right)))
}

/// The canonical text, RFC 5952 for IPv6, which is how `std::net`
/// writes one: lowercase, no leading zeros, the longest run of two or
/// more zero groups (the first of equals) as `::`, and a mapped
/// address with its IPv4 tail.
fn to_string(vm: &mut Vm<'_>, args: Args) -> Result<Value, Trap> {
    Ok(Value::str(address(vm.arg(args, 0))?.to_string()))
}

/// Whether `text` reads as an address rather than as hex, for
/// `bytes.fromHex`'s refusal: it's one, or it's dotted decimal groups
/// that only an address is written as (`10.0.0`, `192.168.1.300`).
/// Colon-separated pairs (`de:ad:be:ef`) are bytes written with the
/// wrong separator unless they happen to be a whole IPv6 address. The
/// lint that says the same of a literal is `check_lints::hex_separators`.
pub(crate) fn looks_like_an_address(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    read(text).is_some()
        || parts.len() > 1
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Why `text` isn't an address, and what to write instead where only
/// one thing could have been meant.
fn reason(text: &str) -> String {
    if text.is_empty() {
        return String::from("it's empty");
    }
    if let Some(at) = text.chars().position(char::is_whitespace) {
        let trimmed = text.trim();
        return if read(trimmed).is_some() {
            format!("it has spaces around it: trim them first, to read `{trimmed}`")
        } else {
            format!("it has a space at {at}, and an address has none")
        };
    }
    if let Some(inner) = text.strip_prefix('[') {
        if let Some((inside, after)) = inner.split_once(']')
            && inside.parse::<Ipv6Addr>().is_ok()
        {
            return if after.is_empty() {
                format!(
                    "the brackets are how a URL writes an IPv6 address, not part of it: write `{inside}`"
                )
            } else {
                format!("this is an address and a port, `{after}`: the address alone is `{inside}`")
            };
        }
        return String::from(
            "the brackets are how a URL writes an IPv6 address, not part of it: remove them",
        );
    }
    if let Some((before, length)) = text.split_once('/')
        && read(before).is_some()
    {
        return format!(
            "`/{length}` makes this a CIDR, a range of addresses, and an `IpAddress` is one address: the address alone is `{before}`"
        );
    }
    if let Some((before, zone)) = text.split_once('%') {
        return if before.parse::<Ipv6Addr>().is_ok() {
            format!(
                "`%{zone}` is a zone, which names a network interface on one machine, and an `IpAddress` holds no zone: write `{before}`"
            )
        } else {
            reason(before)
        };
    }
    if let Some((before, port)) = text.split_once(':')
        && !port.contains(':')
        && before.parse::<Ipv4Addr>().is_ok()
    {
        return format!("`:{port}` is a port, which isn't part of an address: write `{before}`");
    }
    if text.contains(':') {
        return ipv6_reason(text);
    }
    if let Some(found) = text
        .split('.')
        .find(|p| p.len() > 2 && p[..2].eq_ignore_ascii_case("0x"))
    {
        return format!("`{found}` is hexadecimal, and the numbers in an IPv4 address are decimal");
    }
    if text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return ipv4_reason(text, "it").unwrap_or_else(|| String::from("it isn't an IPv4 address"));
    }
    if text
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return String::from(
            "it reads like a host name, and only a numeric address is read: a name would have to be looked up first",
        );
    }
    let (at, found) = text
        .chars()
        .enumerate()
        .find(|(_, c)| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '.' | ':'))
        .unwrap_or((0, '?'));
    format!("`{found}` at {at} can't be in an IP address, which is digits with `.` or `:`")
}

/// Why dotted decimal `text` isn't an IPv4 address, `whole` naming it
/// ("it", or "its IPv4 tail"); `None` if it is one.
fn ipv4_reason(text: &str, whole: &str) -> Option<String> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.iter().any(|p| p.is_empty()) {
        return Some(format!(
            "{whole} has a number missing: an IPv4 address is four numbers with one `.` between each"
        ));
    }
    if let [number] = parts[..] {
        return Some(match number.parse::<u32>() {
            Ok(value) => format!(
                "{whole} is one number, which some readers take as a whole IPv4 address: write `{}` if that's what it means",
                Ipv4Addr::from(value)
            ),
            Err(_) => format!("{whole} is one number, and an IPv4 address is four"),
        });
    }
    if parts.len() != 4 {
        return Some(format!(
            "{whole} has {} numbers, and an IPv4 address has four (a shortened form such as `127.1` isn't read)",
            parts.len()
        ));
    }
    if let Some(part) = parts
        .iter()
        .find(|p| !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Some(format!("`{part}` isn't a decimal number"));
    }
    if let Some(part) = parts
        .iter()
        .find(|p| p.len() > 3 || p.parse::<u16>().is_ok_and(|n| n > 255))
    {
        return Some(format!(
            "`{part}` is more than 255, the largest number in an IPv4 address"
        ));
    }
    if let Some(part) = parts.iter().find(|p| p.len() > 1 && p.starts_with('0')) {
        let decimal = part.trim_start_matches('0');
        let decimal = if decimal.is_empty() { "0" } else { decimal };
        return Some(format!(
            "`{part}` has a leading zero, which some readers take as octal: write `{decimal}` if it's decimal"
        ));
    }
    None
}

/// Why `text`, which has a `:`, isn't an IPv6 address.
fn ipv6_reason(text: &str) -> String {
    if let Some((at, found)) = text
        .chars()
        .enumerate()
        .find(|(_, c)| !c.is_ascii_hexdigit() && !matches!(c, ':' | '.'))
    {
        return format!(
            "`{found}` at {at} can't be in an IPv6 address, which is groups of hex digits separated by `:`"
        );
    }
    if text.contains(":::") {
        return String::from(
            "it has `:::`: groups are separated by one `:`, and `::` stands for a run of zero groups",
        );
    }
    let compressed = text.matches("::").count();
    if compressed > 1 {
        return String::from(
            "it has `::` twice, and `::` may stand for one run of zero groups only, or the address would be ambiguous",
        );
    }
    if text.starts_with(':') && !text.starts_with("::") {
        return String::from(
            "it starts with a single `:`: write `::` if zero groups were left out there",
        );
    }
    if text.ends_with(':') && !text.ends_with("::") {
        return String::from(
            "it ends with a single `:`: write `::` if zero groups were left out there",
        );
    }
    let groups: Vec<&str> = text.split(':').filter(|g| !g.is_empty()).collect();
    let mut count = groups.len();
    let dotted = groups.iter().filter(|g| g.contains('.')).count();
    let tail = text.rsplit(':').next().unwrap_or("");
    if dotted > 1 || dotted == 1 && !tail.contains('.') {
        return String::from("a dotted IPv4 part can only come at the end");
    }
    if dotted == 1 {
        if let Some(why) = ipv4_reason(tail, "its IPv4 tail") {
            return why;
        }
        // An IPv4 tail is two groups' worth of bits.
        count += 1;
    }
    if let Some(group) = groups.iter().find(|g| !g.contains('.') && g.len() > 4) {
        return format!("`{group}` has more than four hex digits, and a group is at most `ffff`");
    }
    if compressed == 0 && count != 8 {
        return format!(
            "it has {count} groups, and an IPv6 address has eight: write `::` where zero groups were left out"
        );
    }
    if compressed == 1 && count > 7 {
        return format!(
            "it has {count} groups beside `::`, which leaves `::` nothing to stand for: an IPv6 address has eight"
        );
    }
    String::from("it isn't an IPv6 address")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The canonical form, as RFC 5952 §4 writes it: each case is a
    /// spelling and what it's written back as.
    #[test]
    fn an_address_is_written_back_in_its_canonical_form() {
        for (text, canonical) in [
            ("192.0.2.1", "192.0.2.1"),
            ("0.0.0.0", "0.0.0.0"),
            ("2001:0DB8:0000:0000:0000:0000:0000:0001", "2001:db8::1"),
            // The longest run of zeros is compressed, not the first.
            ("2001:db8:0:0:1:0:0:0", "2001:db8:0:0:1::"),
            // Of two runs as long, the first.
            ("2001:db8:0:0:1:0:0:1", "2001:db8::1:0:0:1"),
            // A single zero group is never `::`.
            ("2001:db8:0:1:1:1:1:1", "2001:db8:0:1:1:1:1:1"),
            ("::", "::"),
            ("::1", "::1"),
            ("fe80::", "fe80::"),
            ("::ffff:192.0.2.1", "::ffff:192.0.2.1"),
            ("::FFFF:c000:0201", "::ffff:192.0.2.1"),
            // The deprecated IPv4-compatible form has no tail of its
            // own: only a mapped address is written with one.
            ("::192.0.2.1", "::c000:201"),
        ] {
            let address = read(text).expect(text);
            assert_eq!(address.to_string(), canonical, "{text}");
        }
    }

    /// What `std::net` refuses, which is what makes the reasons below
    /// reachable: each would be read by some other parser.
    #[test]
    fn the_lenient_spellings_are_refused() {
        for text in [
            "010.0.0.1",
            "127.1",
            "0x7f.0.0.1",
            "2130706433",
            " 192.0.2.1",
            "[::1]",
            "fe80::1%eth0",
            "192.0.2.1:80",
            "1:2:3:4:5:6:7:8:9",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn each_refusal_says_why() {
        for (text, why) in [
            ("", "it's empty"),
            (
                " 192.0.2.1",
                "it has spaces around it: trim them first, to read `192.0.2.1`",
            ),
            ("1 2", "it has a space at 1, and an address has none"),
            (
                "[2001:db8::1]",
                "the brackets are how a URL writes an IPv6 address, not part of it: write `2001:db8::1`",
            ),
            (
                "[::1]:8080",
                "this is an address and a port, `:8080`: the address alone is `::1`",
            ),
            (
                "fe80::1%eth0",
                "`%eth0` is a zone, which names a network interface on one machine, and an `IpAddress` holds no zone: write `fe80::1`",
            ),
            (
                "192.0.2.1:80",
                "`:80` is a port, which isn't part of an address: write `192.0.2.1`",
            ),
            (
                "127.1",
                "it has 2 numbers, and an IPv4 address has four (a shortened form such as `127.1` isn't read)",
            ),
            (
                "2130706433",
                "it is one number, which some readers take as a whole IPv4 address: write `127.0.0.1` if that's what it means",
            ),
            (
                "99999999999",
                "it is one number, and an IPv4 address is four",
            ),
            (
                "10..0.1",
                "it has a number missing: an IPv4 address is four numbers with one `.` between each",
            ),
            (
                "192.168.1.256",
                "`256` is more than 255, the largest number in an IPv4 address",
            ),
            (
                "010.0.0.1",
                "`010` has a leading zero, which some readers take as octal: write `10` if it's decimal",
            ),
            (
                "10.0.0.00",
                "`00` has a leading zero, which some readers take as octal: write `0` if it's decimal",
            ),
            (
                "0x7f.0.0.1",
                "`0x7f` is hexadecimal, and the numbers in an IPv4 address are decimal",
            ),
            (
                "localhost",
                "it reads like a host name, and only a numeric address is read: a name would have to be looked up first",
            ),
            (
                "10.0.0.0/8",
                "`/8` makes this a CIDR, a range of addresses, and an `IpAddress` is one address: the address alone is `10.0.0.0`",
            ),
            (
                "2001:db8::/32",
                "`/32` makes this a CIDR, a range of addresses, and an `IpAddress` is one address: the address alone is `2001:db8::`",
            ),
            (
                "1.2.3.4!",
                "`!` at 7 can't be in an IP address, which is digits with `.` or `:`",
            ),
            ("::ffff:1.2.3.a", "`a` isn't a decimal number"),
            (
                "2001:db8::g",
                "`g` at 10 can't be in an IPv6 address, which is groups of hex digits separated by `:`",
            ),
            (
                "1::2::3",
                "it has `::` twice, and `::` may stand for one run of zero groups only, or the address would be ambiguous",
            ),
            (
                "1:::2",
                "it has `:::`: groups are separated by one `:`, and `::` stands for a run of zero groups",
            ),
            (
                ":1:2:3:4:5:6:7",
                "it starts with a single `:`: write `::` if zero groups were left out there",
            ),
            (
                "1:2:3:4:5:6:7:",
                "it ends with a single `:`: write `::` if zero groups were left out there",
            ),
            (
                "2001:db8:12345::1",
                "`12345` has more than four hex digits, and a group is at most `ffff`",
            ),
            (
                "1:2:3:4:5:6:7",
                "it has 7 groups, and an IPv6 address has eight: write `::` where zero groups were left out",
            ),
            (
                "1:2:3:4:5:6:7:8:9",
                "it has 9 groups, and an IPv6 address has eight: write `::` where zero groups were left out",
            ),
            (
                "1:2:3:4::5:6:7:8",
                "it has 8 groups beside `::`, which leaves `::` nothing to stand for: an IPv6 address has eight",
            ),
            // An IPv4 tail counts as two groups.
            (
                "1:2:3:4:5:6::1.2.3.4",
                "it has 8 groups beside `::`, which leaves `::` nothing to stand for: an IPv6 address has eight",
            ),
            (
                "1:2:3:4:5:6:7:1.2.3.4",
                "it has 9 groups, and an IPv6 address has eight: write `::` where zero groups were left out",
            ),
            (
                "::ffff:1.2.3.256",
                "`256` is more than 255, the largest number in an IPv4 address",
            ),
            (
                "::ffff:1.2.3",
                "its IPv4 tail has 3 numbers, and an IPv4 address has four (a shortened form such as `127.1` isn't read)",
            ),
            ("1.2.3.4::", "a dotted IPv4 part can only come at the end"),
        ] {
            assert_eq!(read(text), None, "{text} should be refused");
            assert_eq!(reason(text), why, "{text}");
        }
    }

    /// `1:2:3:4:5:6:7::` is eight groups with `::` standing for one,
    /// which RFC 4291 allows: the group count's limit is seven beside
    /// `::`, and seven is read.
    #[test]
    fn a_compression_standing_for_one_group_is_read() {
        assert!(read("1:2:3:4:5:6:7::").is_some());
        assert!(read("1:2:3:4:5::1.2.3.4").is_some());
    }

    /// An address, either family, or dotted decimal that only an
    /// address is written as; colon-separated bytes are not, unless
    /// they happen to be a whole IPv6 address.
    #[test]
    fn hex_with_separators_is_told_from_an_address() {
        for text in ["10.0.0.1", "192.168.1.300", "10.0.0", "2001:db8::1", "::1"] {
            assert!(looks_like_an_address(text), "{text}");
        }
        for text in ["de:ad:be:ef", "89:50:4e:47", "de-ad", "dead.beef", "1."] {
            assert!(!looks_like_an_address(text), "{text}");
        }
    }
}
