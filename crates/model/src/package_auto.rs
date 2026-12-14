//! Per-package automatic updates (decision 2026-12-11-package-auto-update): the owner's switch
//! per installed theme or plugin, and the one version rule that lets an update install without a
//! click. No I/O.

use crate::package::{PackageId, Version};
use crate::package_store::PackageKind;

/// Setting: the packages the owner switched automatic updates on for, a JSON array of
/// `"theme:<id>"` / `"plugin:<id>"` strings (at most [`MAX`]). No row, or `[]`, is off for all.
pub const SETTING: &str = "package_auto_update";
/// The most packages the switch can hold.
pub const MAX: usize = 64;

/// Setting: the automatic updates left for the owner's yes because they ask for more than the
/// version in use (`kind:id@version`, a JSON array, one per package). The list marks them `held`.
pub const HELD_SETTING: &str = "package_update_held";

/// The stored value of [`HELD_SETTING`] with `version` of the package held, newest last, at most
/// [`MAX`]; an older version held for the same package is dropped.
#[must_use]
pub fn hold(value: Option<&str>, kind: PackageKind, id: &str, version: &str) -> String {
    let own = format!("{}@", entry(kind, id));
    let mut list: Vec<String> = value
        .and_then(|v| serde_json::from_str(v).ok())
        .unwrap_or_default();
    list.retain(|e| !e.starts_with(&own));
    list.push(format!("{own}{version}"));
    let from = list.len().saturating_sub(MAX);
    serde_json::Value::from(&list[from..]).to_string()
}

/// Marks a held version that asks for nothing more but needs the owner's Cloudflare token: its
/// update redeploys a running background part (`kind:id@version!token`; the list says
/// "press Update", not "it asks for more").
pub const TOKEN_MARK: &str = "!token";

/// [`hold`] for a plugin update that waits for the owner's token ([`TOKEN_MARK`]).
#[must_use]
pub fn hold_token(value: Option<&str>, id: &str, version: &str) -> String {
    hold(
        value,
        PackageKind::Plugin,
        id,
        &format!("{version}{TOKEN_MARK}"),
    )
}

/// Whether plugin `id`'s `version` is held for the owner's token.
#[must_use]
pub fn held_token(value: Option<&str>, id: &str, version: &str) -> bool {
    let want = format!("{}@{version}{TOKEN_MARK}", entry(PackageKind::Plugin, id));
    value
        .and_then(|v| serde_json::from_str::<Vec<String>>(v).ok())
        .is_some_and(|l| l.contains(&want))
}

/// The entry for a package: `theme:<author>/<name>` or `plugin:<author>/<name>`.
#[must_use]
pub fn entry(kind: PackageKind, id: &str) -> String {
    format!("{}:{id}", kind.as_str())
}

/// The entries of a stored value, sorted and once each; `None` when it is not a JSON array of at
/// most [`MAX`] well-formed entries (the value is then refused on write and reads as off).
#[must_use]
pub fn parse(value: &str) -> Option<Vec<String>> {
    // Entries hold only lowercase letters, digits, `-`, `/` and `:`, so a JSON array of them
    // needs no escape handling: anything with a backslash is refused.
    let inner = value.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
    let mut list: Vec<String> = Vec::new();
    if !inner.is_empty() {
        for part in inner.split(',') {
            let e = part.trim().strip_prefix('"')?.strip_suffix('"')?;
            if !well_formed(e) {
                return None;
            }
            list.push(e.to_owned());
        }
    }
    if list.len() > MAX {
        return None;
    }
    list.sort();
    list.dedup();
    Some(list)
}

fn well_formed(e: &str) -> bool {
    let Some((kind, id)) = e.split_once(':') else {
        return false;
    };
    PackageKind::parse(kind).is_some() && PackageId::parse(id).is_ok()
}

/// Whether the stored value switches automatic updates on for `kind` and `id`.
#[must_use]
pub fn is_on(value: Option<&str>, kind: PackageKind, id: &str) -> bool {
    value
        .and_then(parse)
        .is_some_and(|l| l.contains(&entry(kind, id)))
}

/// The one rule that lets an update install by itself: a release of the same major and minor
/// version, newer in patch, and not a pre-release. Anything else is a manual update.
#[must_use]
pub fn patch_only(installed: &Version, offered: &Version) -> bool {
    offered.pre.is_empty()
        && offered.major == installed.major
        && offered.minor == installed.minor
        && offered.patch > installed.patch
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn only_a_newer_patch_of_the_same_minor_is_automatic() {
        assert!(patch_only(&v("1.2.3"), &v("1.2.4")));
        assert!(patch_only(&v("1.2.3"), &v("1.2.9")));
        // Build metadata does not make a pre-release: 1.2.4+build is a patch.
        assert!(patch_only(&v("1.2.3"), &v("1.2.4+build.7")));
        for (from, to) in [
            ("1.2.3", "1.3.0"),
            ("1.2.3", "2.0.0"),
            ("1.2.3", "1.2.3"),
            ("1.2.3", "1.2.2"),
            ("1.2.3", "1.2.4-beta.1"),
            ("1.2.3", "1.1.9"),
        ] {
            assert!(!patch_only(&v(from), &v(to)), "{from} -> {to}");
        }
    }

    #[test]
    fn a_version_held_for_the_token_is_told_apart_and_replaces_a_plain_hold() {
        let id = "a/box";
        let plain = hold(None, PackageKind::Plugin, id, "1.0.1");
        assert!(!held_token(Some(&plain), id, "1.0.1"));
        let token = hold_token(Some(&plain), id, "1.0.1");
        assert_eq!(token, r#"["plugin:a/box@1.0.1!token"]"#);
        assert!(held_token(Some(&token), id, "1.0.1"));
        assert!(!held_token(Some(&token), id, "1.0.2"));
        assert!(!held_token(Some(&token), "a/other", "1.0.1"));
        assert!(!held_token(Some("not json"), id, "1.0.1"));
    }

    #[test]
    fn a_held_update_replaces_the_one_held_before_for_the_package() {
        let one = hold(None, PackageKind::Plugin, "a/b", "1.0.1");
        assert_eq!(one, r#"["plugin:a/b@1.0.1"]"#);
        let two = hold(Some(&one), PackageKind::Theme, "a/b", "2.0.1");
        let new = hold(Some(&two), PackageKind::Plugin, "a/b", "1.0.2");
        assert_eq!(new, r#"["theme:a/b@2.0.1","plugin:a/b@1.0.2"]"#);
        assert_eq!(
            hold(Some("nonsense"), PackageKind::Plugin, "a/b", "1.0.1"),
            one
        );
    }

    #[test]
    fn the_switch_is_a_list_of_known_entries() {
        let on = r#"["plugin:a/b","theme:c/d","theme:c/d"]"#;
        assert_eq!(parse(on).unwrap().len(), 2);
        assert!(is_on(Some(on), PackageKind::Theme, "c/d"));
        assert!(!is_on(Some(on), PackageKind::Theme, "a/b"));
        assert!(!is_on(None, PackageKind::Theme, "c/d"));
        assert_eq!(parse("[]").unwrap().len(), 0);
        for bad in [
            "true",
            "{}",
            r#"["nokind"]"#,
            r#"["skin:a/b"]"#,
            r#"["theme:A/B"]"#,
            "[1]",
            r#"["theme:a/b\u0021"]"#,
        ] {
            assert!(parse(bad).is_none(), "{bad}");
            assert!(!is_on(Some(bad), PackageKind::Theme, "a/b"));
        }
        let many = format!(
            "[{}]",
            (0..=MAX)
                .map(|i| format!("\"theme:a/b{i}\""))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(parse(&many).is_none());
    }
}
