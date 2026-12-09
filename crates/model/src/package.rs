//! The package contract of a theme or plugin manifest: `id`, `version`, `api` and `update_url`.
//! Pure validators; `blog theme check` and `blog plugin check` turn the reasons into findings.

use std::cmp::Ordering;

use crate::ssrf::Blocked;

const MAX_PART: usize = 40;
const MAX_URL: usize = 512;

/// Why a manifest value was refused; a machine code, never text shown to a user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Not the expected shape at all (wrong type, missing parts).
    Shape,
    /// A number with a leading zero, or too large.
    Number,
    /// A pre-release or build identifier that is empty, has a bad character or a leading zero.
    Identifier,
    /// An id part is empty, too long or has a bad character.
    Part,
    /// An id is not `<author>/<name>`.
    Slash,
    /// An api bound is below 1.
    Bound,
    /// `min` is above `max`.
    Order,
    /// The url does not start with `https://`.
    Scheme,
    /// The url has no usable host (empty, or not a name or address).
    Host,
    /// The port is not a plain number in 1 to 65535, or is not 443.
    Port,
    /// The host is not on the public internet: `localhost`, a `.local`, `.internal` or
    /// `.home.arpa` name, a name with no dot, or a private, loopback, link-local, tunnelled,
    /// documentation, multicast or otherwise reserved address (the rules are `ssrf`'s).
    NotPublic,
    /// The url carries user info (`user@host`).
    Userinfo,
    /// The url has whitespace or a control character.
    Control,
    /// The url has a `#fragment`.
    Fragment,
    /// The url is longer than 512 characters.
    Length,
}

/// A semantic version (semver 2.0.0). Ordered by precedence: build metadata is ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<String>,
    pub build: Vec<String>,
}

fn numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn number(s: &str) -> Result<u64, Reason> {
    if !numeric(s) || (s.len() > 1 && s.starts_with('0')) {
        return Err(Reason::Number);
    }
    s.parse().map_err(|_| Reason::Number)
}

fn identifiers(s: &str, no_leading_zero: bool) -> Result<Vec<String>, Reason> {
    s.split('.')
        .map(|id| {
            let ok = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
            let zero = no_leading_zero && numeric(id) && id.len() > 1 && id.starts_with('0');
            if ok && !zero {
                Ok(id.to_owned())
            } else {
                Err(Reason::Identifier)
            }
        })
        .collect()
}

impl Version {
    /// # Errors
    /// The reason the text is not strict semver (`1.0`, `v1.0.0`, `01.0.0` and `1.0.0-` fail).
    pub fn parse(s: &str) -> Result<Self, Reason> {
        let (rest, build) = match s.split_once('+') {
            Some((r, b)) => (r, Some(b)),
            None => (s, None),
        };
        let (core, pre) = match rest.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (rest, None),
        };
        let nums: Vec<&str> = core.split('.').collect();
        let [major, minor, patch] = nums[..] else {
            return Err(Reason::Shape);
        };
        Ok(Self {
            major: number(major)?,
            minor: number(minor)?,
            patch: number(patch)?,
            pre: pre.map_or(Ok(Vec::new()), |p| identifiers(p, true))?,
            build: build.map_or(Ok(Vec::new()), |b| identifiers(b, false))?,
        })
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let core =
            (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch));
        if core != Ordering::Equal {
            return core;
        }
        // A version with a pre-release is lower than the same without one.
        match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Greater,
            (false, true) => return Ordering::Less,
            (false, false) => {}
        }
        for (a, b) in self.pre.iter().zip(&other.pre) {
            let o = match (numeric(a), numeric(b)) {
                // Numeric identifiers compare as numbers (by length first: no leading zeros).
                (true, true) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (false, false) => a.cmp(b),
            };
            if o != Ordering::Equal {
                return o;
            }
        }
        self.pre.len().cmp(&other.pre.len())
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// `<author>/<name>`: how a theme or plugin is named across blogs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageId {
    pub author: String,
    pub name: String,
}

fn part(s: &str) -> Result<(), Reason> {
    let mut bytes = s.bytes();
    let first_ok = bytes
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let rest_ok = bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if first_ok && rest_ok && s.len() <= MAX_PART {
        Ok(())
    } else {
        Err(Reason::Part)
    }
}

impl PackageId {
    /// # Errors
    /// The reason the text is not `<author>/<name>` with both parts 1..40 chars of `[a-z0-9-]`
    /// starting with `[a-z0-9]`.
    pub fn parse(s: &str) -> Result<Self, Reason> {
        let (author, name) = s.split_once('/').ok_or(Reason::Slash)?;
        part(author)?;
        part(name)?;
        Ok(Self {
            author: author.to_owned(),
            name: name.to_owned(),
        })
    }
}

/// The core API numbers (inclusive) a package runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiRange {
    pub min: u32,
    pub max: u32,
}

impl ApiRange {
    /// # Errors
    /// [`Reason::Bound`] when a bound is below 1, [`Reason::Order`] when `min` is above `max`.
    pub const fn new(min: u32, max: u32) -> Result<Self, Reason> {
        if min < 1 || max < 1 {
            Err(Reason::Bound)
        } else if min > max {
            Err(Reason::Order)
        } else {
            Ok(Self { min, max })
        }
    }

    #[must_use]
    pub const fn contains(self, api: u32) -> bool {
        self.min <= api && api <= self.max
    }
}

/// Whether `url` may be a package's update address.
///
/// # Errors
/// The first rule the url breaks.
pub fn check_update_url(url: &str) -> Result<(), Reason> {
    if url.chars().count() > MAX_URL {
        return Err(Reason::Length);
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Reason::Control);
    }
    let rest = url.strip_prefix("https://").ok_or(Reason::Scheme)?;
    if rest.contains('#') {
        return Err(Reason::Fragment);
    }
    let authority = rest.split(['/', '?']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err(Reason::Userinfo);
    }
    crate::ssrf::check(url, crate::ssrf::Policy::Production)
        .map(|_| ())
        .map_err(|b| match b {
            Blocked::NotHttps => Reason::Scheme,
            Blocked::Userinfo => Reason::Userinfo,
            Blocked::BadPort => Reason::Port,
            Blocked::IpNotPublic | Blocked::ReservedName | Blocked::SingleLabel => {
                Reason::NotPublic
            }
            _ => Reason::Host,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    /// The cases crates/worker/js/packages.mjs runs too (tools/worker-test/packages-js.test.mjs).
    #[test]
    fn shared_cases() {
        let all: serde_json::Value =
            serde_json::from_str(include_str!("../tests/package-cases.json")).unwrap();
        let list = |group: &str, kind: &str| -> Vec<String> {
            all[group][kind]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_owned())
                .collect()
        };
        for s in list("ids", "valid") {
            assert!(PackageId::parse(&s).is_ok(), "{s:?}");
        }
        for s in list("ids", "invalid") {
            assert!(PackageId::parse(&s).is_err(), "{s:?}");
        }
        for s in list("versions", "valid") {
            assert!(Version::parse(&s).is_ok(), "{s:?}");
        }
        for s in list("versions", "invalid") {
            assert!(Version::parse(&s).is_err(), "{s:?}");
        }
        for s in list("sha256", "valid") {
            assert!(crate::package_store::is_sha256(&s), "{s:?}");
        }
        for s in list("sha256", "invalid") {
            assert!(!crate::package_store::is_sha256(&s), "{s:?}");
        }
    }

    #[test]
    fn version_accepts_strict_semver() {
        for s in [
            "0.0.0",
            "1.2.3",
            "10.20.30",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-0.3.7",
            "1.0.0-x-y.0A",
            "1.0.0+build.01",
            "1.0.0-rc.1+sha-5114f85",
        ] {
            assert!(Version::parse(s).is_ok(), "{s}");
        }
    }

    #[test]
    fn version_rejects_the_rest() {
        for s in [
            "",
            "1",
            "1.0",
            "v1.0.0",
            "01.0.0",
            "1.00.0",
            "1.0.00",
            "1.0.0-",
            "1.0.0+",
            "1.0.0.0",
            "1.0.0-01",
            "1.0.0-a..b",
            "1.0.0-a_b",
            "1.0.0 ",
            "-1.0.0",
            "1.0.x",
            "1.0.0-a+",
            "99999999999999999999.0.0",
        ] {
            assert!(Version::parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn version_precedence_follows_semver() {
        let order = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
            "10.0.0",
        ];
        for pair in order.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert_eq!(v("1.0.0+a").cmp(&v("1.0.0+b")), Ordering::Equal);
    }

    #[test]
    fn id_accepts_author_and_name() {
        for s in ["plumblog/spring", "a/b", "0a/9-z", "a-b/c-d"] {
            assert!(PackageId::parse(s).is_ok(), "{s}");
        }
        let id = PackageId::parse("plumblog/spring").unwrap();
        assert_eq!(
            (id.author.as_str(), id.name.as_str()),
            ("plumblog", "spring")
        );
        assert!(PackageId::parse(&format!("{0}/{0}", "a".repeat(40))).is_ok());
    }

    #[test]
    fn id_rejects_the_rest() {
        for s in [
            "",
            "spring",
            "/spring",
            "plumblog/",
            "a/b/c",
            "-a/b",
            "a/-b",
            "A/b",
            "a/B",
            "a_b/c",
            "a/b_c",
            "a /b",
            "\u{e9}/b",
        ] {
            assert!(PackageId::parse(s).is_err(), "{s}");
        }
        assert!(PackageId::parse(&format!("{}/b", "a".repeat(41))).is_err());
        assert!(PackageId::parse(&format!("a/{}", "b".repeat(41))).is_err());
    }

    #[test]
    fn api_range_rules() {
        assert_eq!(ApiRange::new(0, 2), Err(Reason::Bound));
        assert_eq!(ApiRange::new(1, 0), Err(Reason::Bound));
        assert_eq!(ApiRange::new(3, 2), Err(Reason::Order));
        let r = ApiRange::new(2, 4).unwrap();
        assert!(!r.contains(1) && r.contains(2) && r.contains(4) && !r.contains(5));
        assert!(ApiRange::new(2, 2).unwrap().contains(2));
    }

    #[test]
    fn update_url_accepts_plain_https() {
        for u in [
            "https://example.com",
            "https://example.com/a/b.json",
            "https://example.com:443/x?y=1",
            "https://example.com/?u=a@b",
        ] {
            assert_eq!(check_update_url(u), Ok(()), "{u}");
        }
        let long = format!("https://example.com/{}", "a".repeat(512 - 20));
        assert_eq!(long.len(), 512);
        assert_eq!(check_update_url(&long), Ok(()));
    }

    #[test]
    fn update_url_rejects_the_rest() {
        let long = format!("https://example.com/{}", "a".repeat(512 - 19));
        let cases = [
            ("", Reason::Scheme),
            ("http://x", Reason::Scheme),
            ("ftp://x", Reason::Scheme),
            ("example.com", Reason::Scheme),
            ("https://", Reason::Host),
            ("https:///path", Reason::Host),
            ("https://:443/x", Reason::Host),
            ("https://localhost/x", Reason::NotPublic),
            ("https://127.0.0.1/x", Reason::NotPublic),
            ("https://10.0.0.1:8443/x", Reason::NotPublic),
            ("https://169.254.169.254/x", Reason::NotPublic),
            ("https://0.0.0.0/", Reason::NotPublic),
            ("https://[::1]/x", Reason::NotPublic),
            // The webhook policy's cases, which the update check shares (`ssrf`): metadata
            // and other reserved names, a single label, tunnelled and reserved IPv6, reserved
            // IPv4, and any port but 443.
            ("https://metadata.google.internal/x", Reason::NotPublic),
            ("https://intranet/x", Reason::NotPublic),
            ("https://[2002:7f00:1::]/", Reason::NotPublic),
            ("https://[fec0::1]/", Reason::NotPublic),
            ("https://[ff02::1]/", Reason::NotPublic),
            ("https://224.0.0.1/", Reason::NotPublic),
            ("https://255.255.255.255/", Reason::NotPublic),
            ("https://198.18.0.1/", Reason::NotPublic),
            ("https://192.0.0.1/", Reason::NotPublic),
            ("https://a.example:8080/", Reason::Port),
            ("https://example.com:99999/x", Reason::Port),
            ("https://user@example.com", Reason::Userinfo),
            ("https://user:pw@example.com/x", Reason::Userinfo),
            ("https://example.com/a b", Reason::Control),
            ("https://example.com/\n", Reason::Control),
            ("https://example.com/\u{7f}", Reason::Control),
            ("https://example.com/#top", Reason::Fragment),
            (long.as_str(), Reason::Length),
        ];
        for (u, why) in cases {
            assert_eq!(check_update_url(u), Err(why), "{u}");
        }
    }
}
