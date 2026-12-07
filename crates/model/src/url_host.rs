//! The host and port of an update address, parsed by hand: a package's `update_url` is
//! fetched by the Worker, so it must not point at the machine itself or a private network.

use crate::package::Reason;

/// Checks `authority` (the part of an `https://` url between the scheme and the first `/`
/// or `?`, with no user info): a plain port, and a public host.
pub(crate) fn check_authority(authority: &str) -> Result<(), Reason> {
    let (host, port) = split(authority)?;
    if let Some(port) = port {
        let ok = !port.is_empty()
            && port.len() <= 5
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u32>().is_ok_and(|n| (1..=65_535).contains(&n));
        if !ok {
            return Err(Reason::Port);
        }
    }
    if host.is_empty() {
        return Err(Reason::Host);
    }
    match host.strip_prefix('[') {
        Some(inner) => {
            let inner = inner.strip_suffix(']').ok_or(Reason::Host)?;
            classify_v6(parse_v6(inner).ok_or(Reason::Host)?)
        }
        None => name(host),
    }
}

/// `(host, port)`; a bracketed host keeps its brackets.
fn split(authority: &str) -> Result<(&str, Option<&str>), Reason> {
    if authority.starts_with('[') {
        let end = authority.find(']').ok_or(Reason::Host)?;
        let (host, rest) = authority.split_at(end + 1);
        return match rest {
            "" => Ok((host, None)),
            _ => rest
                .strip_prefix(':')
                .map(|p| (host, Some(p)))
                .ok_or(Reason::Host),
        };
    }
    match authority.split_once(':') {
        None => Ok((authority, None)),
        Some((_, rest)) if rest.contains(':') => Err(Reason::Host),
        Some((host, port)) => Ok((host, Some(port))),
    }
}

fn name(host: &str) -> Result<(), Reason> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return Err(Reason::Host);
    }
    if host == "localhost" || host.ends_with(".localhost") {
        return Err(Reason::Local);
    }
    let last = host.rsplit('.').next().unwrap_or_default();
    // A number-looking name is an address, and only the plain dotted form is read as one: the
    // short, hex and octal forms hide the same hosts.
    if last.bytes().all(|b| b.is_ascii_digit()) || last.starts_with("0x") {
        return classify_v4(parse_v4(&host).ok_or(Reason::Host)?);
    }
    Ok(())
}

fn parse_v4(s: &str) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut parts = s.split('.');
    for slot in &mut out {
        let p = parts.next()?;
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = p.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

fn classify_v4(a: [u8; 4]) -> Result<(), Reason> {
    match a {
        [0, ..] => Err(Reason::Unspecified),
        [127, ..] => Err(Reason::Loopback),
        [10, ..] | [192, 168, ..] | [172, 16..=31, ..] | [100, 64..=127, ..] => {
            Err(Reason::Private)
        }
        [169, 254, ..] => Err(Reason::LinkLocal),
        _ => Ok(()),
    }
}

/// Eight groups of an IPv6 literal, with `::` and a trailing dotted IPv4 understood.
fn parse_v6(s: &str) -> Option<[u16; 8]> {
    let (head, tail) = match s.split_once("::") {
        Some((h, t)) if !t.contains("::") => (h, Some(t)),
        Some(_) => return None,
        None => (s, None),
    };
    let groups = |part: &str, allow_v4: bool| -> Option<Vec<u16>> {
        if part.is_empty() {
            return Some(Vec::new());
        }
        let items: Vec<&str> = part.split(':').collect();
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            if allow_v4 && i + 1 == items.len() && item.contains('.') {
                let v4 = parse_v4(item)?;
                out.push(u16::from(v4[0]) << 8 | u16::from(v4[1]));
                out.push(u16::from(v4[2]) << 8 | u16::from(v4[3]));
            } else if (1..=4).contains(&item.len()) && item.bytes().all(|b| b.is_ascii_hexdigit()) {
                out.push(u16::from_str_radix(item, 16).ok()?);
            } else {
                return None;
            }
        }
        Some(out)
    };
    let mut all = [0u16; 8];
    match tail {
        None => {
            let g = groups(head, true)?;
            if g.len() != 8 {
                return None;
            }
            all.copy_from_slice(&g);
        }
        Some(t) => {
            let (h, t) = (groups(head, false)?, groups(t, true)?);
            if h.len() + t.len() > 7 {
                return None;
            }
            all[..h.len()].copy_from_slice(&h);
            all[8 - t.len()..].copy_from_slice(&t);
        }
    }
    Some(all)
}

fn classify_v6(g: [u16; 8]) -> Result<(), Reason> {
    let embedded = |hi: u16, lo: u16| {
        classify_v4([
            (hi >> 8) as u8,
            (hi & 0xff) as u8,
            (lo >> 8) as u8,
            (lo & 0xff) as u8,
        ])
    };
    match g {
        [0, 0, 0, 0, 0, 0, 0, 0] => Err(Reason::Unspecified),
        [0, 0, 0, 0, 0, 0, 0, 1] => Err(Reason::Loopback),
        // IPv4-mapped (::ffff:a.b.c.d), IPv4-compatible (::a.b.c.d) and NAT64 (64:ff9b::/96).
        [0, 0, 0, 0, 0, 0xffff | 0, hi, lo] | [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] => {
            embedded(hi, lo)
        }
        [a, ..] if a & 0xfe00 == 0xfc00 => Err(Reason::Private),
        [a, ..] if a & 0xffc0 == 0xfe80 => Err(Reason::LinkLocal),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bad(authority: &str, why: Reason) {
        assert_eq!(check_authority(authority), Err(why), "{authority}");
    }

    #[test]
    fn public_hosts_pass() {
        for a in [
            "example.com",
            "example.com:8443",
            "a-b.example.co.uk.",
            "93.184.216.34",
            "172.32.0.1",
            "100.128.0.1",
            "[2606:2800:220:1::1]",
            "[2606:2800:220:1::1]:443",
            "[::ffff:93.184.216.34]",
        ] {
            assert_eq!(check_authority(a), Ok(()), "{a}");
        }
    }

    #[test]
    fn local_names_and_addresses_are_refused() {
        bad("localhost", Reason::Local);
        bad("LOCALHOST:8080", Reason::Local);
        bad("app.localhost", Reason::Local);
        bad("localhost.", Reason::Local);
        bad("127.0.0.1", Reason::Loopback);
        bad("127.255.0.9", Reason::Loopback);
        bad("[::1]", Reason::Loopback);
        bad("[::]", Reason::Unspecified);
        bad("0.0.0.0", Reason::Unspecified);
        bad("10.1.2.3", Reason::Private);
        bad("172.16.0.1", Reason::Private);
        bad("172.31.255.255", Reason::Private);
        bad("192.168.1.1", Reason::Private);
        bad("100.64.0.1", Reason::Private);
        bad("100.127.255.255", Reason::Private);
        bad("169.254.169.254", Reason::LinkLocal);
        bad("[fc00::1]", Reason::Private);
        bad("[fd12:3456::1]", Reason::Private);
        bad("[fe80::1]", Reason::LinkLocal);
        bad("[febf::1]", Reason::LinkLocal);
    }

    #[test]
    fn ipv4_inside_ipv6_is_judged_as_ipv4() {
        bad("[::ffff:127.0.0.1]", Reason::Loopback);
        bad("[::ffff:10.0.0.1]", Reason::Private);
        bad("[::ffff:a9fe:a9fe]", Reason::LinkLocal);
        bad("[::ffff:0.0.0.0]", Reason::Unspecified);
        bad("[::127.0.0.1]", Reason::Loopback);
        bad("[64:ff9b::192.168.0.1]", Reason::Private);
    }

    #[test]
    fn hidden_number_forms_and_bad_syntax_are_refused() {
        for a in [
            "2130706433",
            "0x7f.0.0.1",
            "127.1",
            "1.2.3",
            "1.2.3.4.5",
            "256.1.1.1",
        ] {
            assert!(check_authority(a).is_err(), "{a}");
        }
        for a in [
            "[::1",
            "[::1]x",
            "[1:2:3]",
            "[1::2::3]",
            "[::g]",
            "a:b:c",
            "[::1%eth0]",
            "bad_host",
            "",
        ] {
            assert_eq!(check_authority(a), Err(Reason::Host), "{a}");
        }
        // IPv6 only in brackets.
        bad("::1", Reason::Host);
    }

    #[test]
    fn ports_are_numbers_in_range() {
        for a in [
            "example.com:",
            "example.com:0",
            "example.com:65536",
            "example.com:80a",
            "example.com:-1",
            "[::1]:x",
        ] {
            assert_eq!(check_authority(a), Err(Reason::Port), "{a}");
        }
        assert_eq!(check_authority("example.com:65535"), Ok(()));
        assert_eq!(check_authority("example.com:1"), Ok(()));
    }
}
