//! [`Index::validate`]: everything about an index that can be checked without the blob.

use super::{
    FORMAT, Index, JS_MODULE, MAX_ASSET_BYTES, MAX_ASSETS, MAX_BLOB_BYTES, MAX_HEADERS_BYTES,
    MAX_MIGRATION_BYTES, MAX_MODULE_BYTES, PackError, Problem, WASM_MODULE, blob_name, err,
};
use crate::{Version, base64, is_lower_hex, sums::is_safe_name};

/// `NNNN_name.sql`, as in `migrations/`.
fn is_migration_name(name: &str) -> bool {
    let b = name.as_bytes();
    let Some(stem) = name.strip_suffix(".sql") else {
        return false;
    };
    b.len() > 9
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'_'
        && stem[5..]
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// `/a/b.css`: absolute, no empty, `.` or `..` segment, and only the characters
/// `scripts/package-release` allows in release file names, so no `%`, `?`, `#`, space or
/// non-ASCII can make a path mean something else once it reaches a URL.
fn is_asset_path(path: &str) -> bool {
    path.len() <= 1024
        && path.strip_prefix('/').is_some_and(|rest| {
            rest.split('/')
                .all(|s| !s.is_empty() && s != "." && s != "..")
        })
        && path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._/@+-".contains(&c))
}

/// `type/subtype`, token characters only.
fn is_content_type(ct: &str) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };
    ct.len() <= 128
        && ct
            .split_once('/')
            .is_some_and(|(t, s)| token(t) && token(s))
}

fn is_date(d: &str) -> bool {
    let b = d.as_bytes();
    let num = |r: std::ops::Range<usize>| {
        b[r.clone()]
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| d[r].parse::<u32>().ok())
            .flatten()
    };
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && num(0..4).is_some()
        && num(5..7).is_some_and(|m| (1..=12).contains(&m))
        && num(8..10).is_some_and(|d| (1..=31).contains(&d))
}

/// `b64` is canonical base64 of exactly `size` bytes.
pub(super) fn is_base64_of(b64: &[u8], size: u64) -> bool {
    if size == 0 {
        return b64.is_empty();
    }
    std::str::from_utf8(b64)
        .ok()
        .and_then(base64::decode)
        .is_some_and(|d| d.len() as u64 == size)
}

/// Names in strictly increasing byte order: sorted, and no name twice.
fn check_order<'a>(what: &str, names: impl Iterator<Item = &'a str>) -> Result<(), PackError> {
    let mut prev: Option<&str> = None;
    for n in names {
        if let Some(p) = prev {
            if p == n {
                return err(format!("{what} {n}"), Problem::Duplicate);
            }
            if p > n {
                return err(format!("{what} {n}"), Problem::Order);
            }
        }
        prev = Some(n);
    }
    Ok(())
}

impl Index {
    /// Everything that can be checked without the blob.
    ///
    /// # Errors
    /// The first [`PackError`] found.
    pub fn validate(&self) -> Result<(), PackError> {
        if self.format != FORMAT {
            return err("format", Problem::Format(self.format));
        }
        // Bare `X.Y.Z`: `vX.Y.Z` would be a second spelling of one version.
        let parse = |s: &str| Version::parse(s).filter(|_| !s.starts_with('v'));
        let Some(version) = parse(&self.version) else {
            return err("version", Problem::Version);
        };
        let Some(min_from) = parse(&self.min_from) else {
            return err("min_from", Problem::Version);
        };
        if min_from > version {
            return err("min_from", Problem::MinFrom);
        }
        if !is_lower_hex(&self.commit, 40) {
            return err("commit", Problem::Commit);
        }
        if self.blob.name != blob_name(version) {
            return err("blob", Problem::BlobName);
        }
        if !is_lower_hex(&self.blob.sha256, 64) {
            return err("blob", Problem::Hash);
        }
        if self.blob.size > MAX_BLOB_BYTES {
            return err("blob", Problem::TooLarge);
        }
        self.validate_worker()?;
        self.validate_migrations()?;
        self.validate_assets()?;
        self.validate_tiling()
    }

    fn validate_worker(&self) -> Result<(), PackError> {
        let w = &self.worker;
        if !is_date(&w.compatibility_date) {
            return err("worker", Problem::Date);
        }
        if w.modules.is_empty() {
            return err("worker", Problem::Empty);
        }
        for m in &w.modules {
            let at = || format!("module {}", m.name);
            let want = match m.name.rsplit_once('.').map(|(_, e)| e) {
                Some("js" | "mjs") => JS_MODULE,
                Some("wasm") => WASM_MODULE,
                _ => return err(at(), Problem::Name),
            };
            if !is_safe_name(&m.name) {
                return err(at(), Problem::Name);
            }
            if m.content_type != want {
                return err(at(), Problem::ContentType);
            }
            if m.length > MAX_MODULE_BYTES {
                return err(at(), Problem::TooLarge);
            }
        }
        check_order("module", w.modules.iter().map(|m| m.name.as_str()))?;
        if !w.modules.iter().any(|m| m.name == w.main_module) {
            return err(format!("module {}", w.main_module), Problem::MainModule);
        }
        if w.modules
            .iter()
            .find(|m| m.name == w.main_module)
            .is_some_and(|m| m.content_type != JS_MODULE)
        {
            return err(format!("module {}", w.main_module), Problem::MainModule);
        }
        if !w.modules.iter().any(|m| m.content_type == WASM_MODULE) {
            return err("worker", Problem::NoWasm);
        }
        Ok(())
    }

    fn validate_migrations(&self) -> Result<(), PackError> {
        if self.migrations.is_empty() {
            return err("migrations", Problem::Empty);
        }
        for m in &self.migrations {
            let at = || format!("migration {}", m.name);
            if !is_migration_name(&m.name) {
                return err(at(), Problem::Name);
            }
            if m.length > MAX_MIGRATION_BYTES {
                return err(at(), Problem::TooLarge);
            }
        }
        check_order("migration", self.migrations.iter().map(|m| m.name.as_str()))
    }

    fn validate_assets(&self) -> Result<(), PackError> {
        let a = &self.assets;
        if a.headers
            .as_ref()
            .is_some_and(|h| h.len() > MAX_HEADERS_BYTES)
        {
            return err("assets.headers", Problem::TooLarge);
        }
        if a.files.len() > MAX_ASSETS {
            return err("assets", Problem::TooLarge);
        }
        for f in &a.files {
            let at = || format!("asset {}", f.path);
            if !is_asset_path(&f.path) {
                return err(at(), Problem::Name);
            }
            if !is_lower_hex(&f.hash, 32) {
                return err(at(), Problem::Hash);
            }
            if !is_content_type(&f.content_type) {
                return err(at(), Problem::ContentType);
            }
            if f.size > MAX_ASSET_BYTES {
                return err(at(), Problem::TooLarge);
            }
            if f.length != base64::encoded_len(f.size) {
                return err(at(), Problem::Length);
            }
        }
        check_order("asset", a.files.iter().map(|f| f.path.as_str()))
    }

    /// `(label, offset, length)` of every entry, in blob order.
    fn entries(&self) -> impl Iterator<Item = (String, u64, u64)> + '_ {
        let modules = self
            .worker
            .modules
            .iter()
            .map(|m| (format!("module {}", m.name), m.offset, m.length));
        let migrations = self
            .migrations
            .iter()
            .map(|m| (format!("migration {}", m.name), m.offset, m.length));
        let assets = self
            .assets
            .files
            .iter()
            .map(|f| (format!("asset {}", f.path), f.offset, f.length));
        modules.chain(migrations).chain(assets)
    }

    /// The entries tile the blob: each starts where the previous ended, the last ends at its
    /// size.
    fn validate_tiling(&self) -> Result<(), PackError> {
        let mut end = 0u64;
        for (at, offset, length) in self.entries() {
            if offset > end {
                return err(at, Problem::Gap);
            }
            if offset < end {
                return err(at, Problem::Overlap);
            }
            end = match offset.checked_add(length) {
                Some(e) if e <= self.blob.size => e,
                _ => return err(at, Problem::End),
            };
        }
        if end != self.blob.size {
            return err("blob", Problem::End);
        }
        Ok(())
    }
}
