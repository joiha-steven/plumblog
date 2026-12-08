//! Where installed packages live and how they are named (issue #456; docs/ARCHITECTURE.md,
//! Theme and plugin packages). Pure, so the Worker, the CLI and their tests spell every key,
//! URL and reference one way.
//!
//! R2 (media bucket): `packages/blobs/<sha256>` holds a file's bytes, content-addressed, so
//! versions share unchanged files; `packages/<kind>/<author>/<name>/<version>-<hash16>.json`
//! holds a theme's or plugin's document (`plumblog_render::PushedTheme`, `PushedPlugin`), written
//! only once every blob it lists is present. D1 `site.theme_package` names the active theme as
//! a [`PackageRef`].

use crate::package::{PackageId, Version};

/// R2 prefix of every package object. Sweeps (page store cleanup, stats salts, media clean)
/// list only their own prefixes and never this one.
pub const PREFIX: &str = "packages/";
/// Largest package file: the cap Workers static assets put on one file, so a theme moves
/// between a push and an install unchanged. `blog theme check` uses it too.
pub const MAX_FILE: u64 = 25 * 1024 * 1024;
/// [`MAX_FILE`] as a body cap (a unit test keeps the two equal).
pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
/// Largest theme install body: the document (`plumblog_render::pushed::MAX_DOCUMENT`, which
/// the Worker checks stays below this) plus its `id`.
pub const MAX_THEME_UPLOAD: usize = 257 * 1024;
/// URL prefix under which the Worker serves an installed package's files, then `theme/` or
/// `plugin/`.
pub const ASSETS_PREFIX: &str = "/_pkg/";
/// [`ASSETS_PREFIX`] of themes.
pub const THEME_ASSETS_PREFIX: &str = "/_pkg/theme/";
/// Response header on pages an installed theme rendered: the first 16 hex digits of its hash.
pub const PACKAGE_HEADER: &str = "x-plumblog-package";

/// Whether `s` is 64 lowercase hex digits (a SHA-256 as packages name it).
#[must_use]
pub fn is_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_hash16(s: &str) -> bool {
    s.len() == 16
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// R2 key of a file's bytes.
#[must_use]
pub fn blob_key(sha256: &str) -> String {
    format!("{PREFIX}blobs/{sha256}")
}

/// The page cache tag of an active installed theme, from the raw `site.theme_package` value:
/// `-p<hash16>` when it ends in `#<16 lowercase hex>`, else `None`. Deliberately looser than
/// [`PackageRef::parse`]: crates/worker/js/entry.mjs applies this same rule, and a value only
/// this rule accepts makes the Worker render the default untagged, so the entry just misses.
#[must_use]
pub fn package_tag(value: &str) -> Option<String> {
    let (_, h) = value.rsplit_once('#')?;
    is_hash16(h).then(|| format!("-p{h}"))
}

/// What a package is: a theme or a plugin. Each has its own R2 keys and asset URLs, so a hash
/// never names the same package as both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageKind {
    Theme,
    Plugin,
}

impl PackageKind {
    /// The word in keys, URLs and the document's `kind`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Plugin => "plugin",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "theme" => Some(Self::Theme),
            "plugin" => Some(Self::Plugin),
            _ => None,
        }
    }
}

/// An installed package version: `<author>/<name>@<version>#<hash16>` (in `site.theme_package`
/// for a theme). The kind is not in the text: the column that holds it says which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageRef {
    pub kind: PackageKind,
    pub id: PackageId,
    pub version: String,
    /// The first 16 hex digits of the document's hash.
    pub hash16: String,
}

/// A [`PackageRef`] the code knows is a theme: the name theme code used before plugins.
pub type ThemeRef = PackageRef;

impl PackageRef {
    /// `None` unless `id` and `version` are valid and `hash` starts with 16 lowercase hex.
    #[must_use]
    pub fn new(kind: PackageKind, id: &str, version: &str, hash: &str) -> Option<Self> {
        let id = PackageId::parse(id).ok()?;
        Version::parse(version).ok()?;
        let hash16 = hash.get(..16).filter(|h| is_hash16(h))?.to_owned();
        Some(Self {
            kind,
            id,
            version: version.to_owned(),
            hash16,
        })
    }

    /// Reads a reference value of `kind`.
    #[must_use]
    pub fn parse(kind: PackageKind, value: &str) -> Option<Self> {
        let (rest, hash16) = value.rsplit_once('#')?;
        let (id, version) = rest.split_once('@')?;
        Self::new(kind, id, version, hash16).filter(|r| r.hash16 == hash16)
    }

    /// `<author>/<name>`.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}/{}", self.id.author, self.id.name)
    }

    /// The reference value.
    #[must_use]
    pub fn value(&self) -> String {
        format!("{}@{}#{}", self.id(), self.version, self.hash16)
    }

    /// The page cache tag (see [`package_tag`]).
    #[must_use]
    pub fn tag(&self) -> String {
        format!("-p{}", self.hash16)
    }

    /// R2 key of the package's document.
    #[must_use]
    pub fn doc_key(&self) -> String {
        format!(
            "{PREFIX}{}/{}/{}-{}.json",
            self.kind.as_str(),
            self.id(),
            self.version,
            self.hash16
        )
    }

    /// The URL its `assets/` files are served under (no trailing slash).
    #[must_use]
    pub fn assets_url(&self) -> String {
        format!(
            "{ASSETS_PREFIX}{}/{}/{}-{}",
            self.kind.as_str(),
            self.id(),
            self.version,
            self.hash16
        )
    }

    /// The package and the file (path below `assets/`, percent-decoded) a request path under
    /// `/_pkg/theme/` or `/_pkg/plugin/` names. `None` for anything else: a bad id, version or
    /// hash, an empty, `.` or `..` segment, a backslash, or a bad escape.
    #[must_use]
    pub fn parse_asset_path(path: &str) -> Option<(Self, String)> {
        let rest = path.strip_prefix(ASSETS_PREFIX)?;
        let (kind, rest) = rest.split_once('/')?;
        let kind = PackageKind::parse(kind)?;
        let mut it = rest.splitn(4, '/');
        let (author, name, at, file) = (it.next()?, it.next()?, it.next()?, it.next()?);
        let (version, hash16) = at.rsplit_once('-')?;
        if !is_hash16(hash16) {
            return None;
        }
        let r = Self::new(kind, &format!("{author}/{name}"), version, hash16)?;
        let mut out = Vec::new();
        for seg in file.split('/') {
            let seg = percent_decode(seg)?;
            if seg.is_empty() || seg == "." || seg == ".." || seg.contains(['\\', '/']) {
                return None;
            }
            out.push(seg);
        }
        Some((r, out.join("/")))
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Content type of a package or bundle file by extension; `None` when unknown (the CLI's
/// bundle leaves the header out, the Worker sends `application/octet-stream`).
#[must_use]
pub fn content_type(path: &str) -> Option<&'static str> {
    let ext = path.rsplit_once('.').map_or("", |(_, e)| e);
    Some(match ext.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "application/javascript",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "0123456789abcdef";

    const THEME: PackageKind = PackageKind::Theme;

    #[test]
    fn a_plugin_reference_names_its_own_keys() {
        let r = PackageRef::parse(PackageKind::Plugin, &format!("steven/ga@1.0.0#{H}")).unwrap();
        assert_eq!(r.kind, PackageKind::Plugin);
        assert_eq!(
            r.doc_key(),
            format!("packages/plugin/steven/ga/1.0.0-{H}.json")
        );
        assert_eq!(r.assets_url(), format!("/_pkg/plugin/steven/ga/1.0.0-{H}"));
        // Same text, other kind: a different reference.
        assert_ne!(r, PackageRef::parse(THEME, &r.value()).unwrap());
        let path = format!("/_pkg/plugin/steven/ga/1.0.0-{H}/a.css");
        let (back, file) = PackageRef::parse_asset_path(&path).unwrap();
        assert_eq!((back, file.as_str()), (r, "a.css"));
        assert_eq!(PackageKind::parse("plugin"), Some(PackageKind::Plugin));
        assert_eq!(PackageKind::parse("widget"), None);
    }

    #[test]
    fn a_reference_round_trips_and_names_its_keys() {
        let r = ThemeRef::parse(THEME, &format!("steven/paper@1.2.0-beta.1#{H}")).unwrap();
        assert_eq!(r.value(), format!("steven/paper@1.2.0-beta.1#{H}"));
        assert_eq!(r.tag(), format!("-p{H}"));
        assert_eq!(
            r.doc_key(),
            format!("packages/theme/steven/paper/1.2.0-beta.1-{H}.json")
        );
        assert_eq!(
            r.assets_url(),
            format!("/_pkg/theme/steven/paper/1.2.0-beta.1-{H}")
        );
        for bad in [
            "",
            "steven/paper@1.2.0",
            &format!("paper@1.2.0#{H}"),
            &format!("steven/paper@1.2#{H}"),
            &format!("steven/paper@1.2.0#{}", H.to_uppercase()),
            &format!("steven/paper@1.2.0#{H}0"),
            &format!("Steven/paper@1.2.0#{H}"),
        ] {
            assert!(ThemeRef::parse(THEME, bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_tag_rule_is_the_entrys_loose_one() {
        assert_eq!(package_tag(&format!("x#{H}")), Some(format!("-p{H}")));
        assert_eq!(
            package_tag(&format!("a/b@1.0.0#{H}")),
            Some(format!("-p{H}"))
        );
        for bad in ["", "a/b@1.0.0", "#0123", &format!("#{}", H.to_uppercase())] {
            assert_eq!(package_tag(bad), None, "{bad}");
        }
    }

    #[test]
    fn asset_paths_parse_only_when_plain() {
        let base = format!("/_pkg/theme/steven/paper/1.0.0-{H}");
        let (r, p) = PackageRef::parse_asset_path(&format!("{base}/fonts/a%20b.woff2")).unwrap();
        assert_eq!(r.value(), format!("steven/paper@1.0.0#{H}"));
        assert_eq!(p, "fonts/a b.woff2");
        // A pre-release version keeps its own dashes.
        let pre = format!("/_pkg/theme/steven/paper/1.0.0-rc-1-{H}/x.css");
        assert_eq!(
            PackageRef::parse_asset_path(&pre).unwrap().0.version,
            "1.0.0-rc-1"
        );
        for bad in [
            format!("{base}/../x.css"),
            format!("{base}/a/%2e%2e/x.css"),
            format!("{base}/a//x.css"),
            format!("{base}/"),
            format!("{base}/a%2fb.css"),
            format!("{base}/a%5cb.css"),
            format!("{base}/a%zz.css"),
            base.clone(),
            format!("/_pkg/theme/steven/paper/1.0.0-{}/x.css", &H[..15]),
            format!("/_pkg/theme/steven/paper/1.0.0-{}/x.css", H.to_uppercase()),
            format!("/_pkg/theme/steven/paper/1.0-{H}/x.css"),
            format!("/_pkg/theme/steven/Paper/1.0.0-{H}/x.css"),
            format!("/_pkg/theme/steven/1.0.0-{H}/x.css"),
            format!("/_pkg/widget/steven/paper/1.0.0-{H}/x.css"),
        ] {
            assert!(PackageRef::parse_asset_path(&bad).is_none(), "{bad}");
        }
    }

    /// The cases crates/worker/js/packages.mjs runs too (tools/worker-test/packages-js.test.mjs).
    #[test]
    fn shared_cases() {
        let all: serde_json::Value =
            serde_json::from_str(include_str!("../tests/package-cases.json")).unwrap();
        let s = |v: &serde_json::Value| v.as_str().unwrap().to_owned();
        for c in all["asset_paths"]["valid"].as_array().unwrap() {
            let (r, file) = PackageRef::parse_asset_path(&s(&c["path"])).unwrap();
            assert_eq!(
                (r.kind.as_str().to_owned(), r.doc_key(), file),
                (s(&c["kind"]), s(&c["doc_key"]), s(&c["file"])),
                "{c}"
            );
        }
        for p in all["asset_paths"]["invalid"].as_array().unwrap() {
            assert!(PackageRef::parse_asset_path(&s(p)).is_none(), "{p}");
        }
        for c in all["content_types"]["cases"].as_array().unwrap() {
            assert_eq!(content_type(c[0].as_str().unwrap()), c[1].as_str(), "{c}");
        }
    }

    #[test]
    fn keys_and_hashes() {
        assert_eq!(u64::try_from(MAX_FILE_BYTES).ok(), Some(MAX_FILE));
        let sha = "a".repeat(64);
        assert!(is_sha256(&sha));
        assert!(!is_sha256(&"A".repeat(64)) && !is_sha256(&sha[1..]));
        assert_eq!(blob_key(&sha), format!("packages/blobs/{sha}"));
        assert_eq!(content_type("a/B.WOFF2"), Some("font/woff2"));
        assert_eq!(content_type("x.bin"), None);
    }
}
