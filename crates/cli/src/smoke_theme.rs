//! The theme `/` must render with after a new version goes live (`blog deploy`, `blog theme
//! push`), and the words when it does not. An installed theme (issue #456; docs/ARCHITECTURE.md,
//! Theme and plugin packages) wins over a pushed one and answers `x-plumblog-package:
//! <hash16>` with no `x-plumblog-theme`, so while `site.theme_package` names one, the check
//! expects it. The Worker falls back to the bundled theme when it cannot load it (a document
//! missing in R2, or a core update whose contract API leaves the package's range on purpose);
//! that is a warning, never a failed deploy: the deploy did not cause it, and may be the fix.
//! Another package hash than D1's still fails the check.

use crate::d1::Database;
use crate::deploy::Site;
use crate::setup::Run;
use crate::state::ThemeRecord;
use crate::text::Text;
use plumblog_i18n::key;
use plumblog_model::package_store::{PackageKind, ThemeRef};
use serde_json::Value;
use std::cell::Cell;

/// The installed theme D1 names as active, read once before the check.
pub(crate) enum Active {
    None,
    /// Its `site.theme_package` value, the first 16 hex digits of its hash (what
    /// `x-plumblog-package` must say), and whether `/` was seen rendering the bundled theme.
    Package(String, String, Cell<bool>),
    /// D1 could not be read: any theme passes (a line says so).
    Unknown,
}

/// Reads `site.theme_package`. `SELECT *`, so a site whose schema predates the column (a theme
/// push before the deploy that migrates) reads as none instead of failing. Never fails the
/// command: what it cannot tell is a plain line, and the check then takes any theme.
pub(crate) fn active(run: &mut Run, site: &Site) -> Active {
    let db = Database::new(run.client, site.db_id.clone());
    let rows = match db.rows("SELECT * FROM site LIMIT 1", &[]) {
        Ok(rows) => rows,
        Err(e) => {
            let error = e.message(run.cx.text);
            run.line(key!("cli.deploy_package.unread"), &[("error", error)]);
            return Active::Unknown;
        }
    };
    let value = rows
        .first()
        .and_then(|r| r.get("theme_package"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if value.is_empty() {
        return Active::None;
    }
    if let Some(r) = ThemeRef::parse(PackageKind::Theme, value) {
        Active::Package(r.value(), r.hash16, Cell::new(false))
    } else {
        // The Worker renders the bundled theme for a value it cannot read, and logs it.
        let shown = crate::setup::printable(value);
        run.line(key!("cli.deploy_package.invalid"), &[("value", shown)]);
        Active::None
    }
}

/// After the check passed: a warning when `/` rendered the bundled theme while D1 names an
/// installed one (the check let it pass).
pub(crate) fn warn_fallback(run: &mut Run, active: &Active) {
    if let Active::Package(value, _, fell) = active
        && fell.get()
    {
        let shown = crate::setup::printable(value);
        run.line(key!("cli.deploy_package.fallback"), &[("package", shown)]);
    }
}

/// What `/` must render with.
#[derive(Clone, Copy)]
pub(crate) enum ThemeWant<'a> {
    /// Not checked (a rollback to a version whose theme is not on record).
    Any,
    /// The embedded default: no header.
    Default,
    /// The pushed theme with this full hash.
    Hash(&'a str),
    /// The installed theme whose hash starts with these 16 hex digits; a fallback to the
    /// bundled theme passes and is noted in the cell.
    Package(&'a str, &'a Cell<bool>),
}

impl<'a> ThemeWant<'a> {
    /// The installed theme when one is active, else the theme on record (none: the default).
    pub(crate) fn of(theme: Option<&'a ThemeRecord>, active: &'a Active) -> Self {
        match active {
            Active::Package(_, h, fell) => Self::Package(h, fell),
            Active::Unknown => Self::Any,
            Active::None => theme.map_or(Self::Default, |t| Self::Hash(&t.hash)),
        }
    }

    /// `Err` when the two headers of `/` (printable, if sent) show another theme.
    pub(crate) fn check(
        self,
        theme: Option<String>,
        package: Option<String>,
    ) -> Result<(), Mismatch> {
        let got = match (package, theme) {
            (Some(p), _) => Served::Installed(p),
            (None, Some(t)) => Served::Pushed(t),
            (None, None) => Served::Default,
        };
        let want = match self {
            Self::Any => return Ok(()),
            Self::Default => Served::Default,
            Self::Hash(h) => Served::Pushed(plumblog_render::pushed::theme_tag(h).to_string()),
            Self::Package(h, fell) => {
                if !matches!(got, Served::Installed(_)) {
                    fell.set(true);
                    return Ok(());
                }
                Served::Installed(h.to_string())
            }
        };
        if got == want {
            Ok(())
        } else {
            Err(Mismatch { got, want })
        }
    }
}

/// What `/` was rendered with.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Served {
    Default,
    /// `x-plumblog-theme`.
    Pushed(String),
    /// `x-plumblog-package`.
    Installed(String),
}

impl Served {
    fn label(&self, text: &Text) -> String {
        match self {
            Self::Default => text.t(key!("cli.deploy_package.label_default"), &[]),
            Self::Pushed(t) => text.t(
                key!("cli.deploy_package.label_pushed"),
                &[("tag", t.clone())],
            ),
            Self::Installed(h) => text.t(
                key!("cli.deploy_package.label_installed"),
                &[("hash", h.clone())],
            ),
        }
    }
}

/// `/` rendered with another theme than wanted.
pub(crate) struct Mismatch {
    got: Served,
    want: Served,
}

impl Mismatch {
    /// For the deploy record: the pushed tag as before, `package <hash16>`, or `-`.
    pub(crate) fn record(&self) -> String {
        match &self.got {
            Served::Default => "/ theme -".into(),
            Served::Pushed(t) => format!("/ theme {t}"),
            Served::Installed(h) => format!("/ package {h}"),
        }
    }

    pub(crate) fn words(&self, text: &Text) -> String {
        match (&self.got, &self.want) {
            (Served::Default, Served::Pushed(w)) => text.t(
                key!("cli.deploy.seen_theme_default"),
                &[("want", w.clone())],
            ),
            (Served::Pushed(g), Served::Default) => {
                text.t(key!("cli.deploy.seen_theme_still"), &[("got", g.clone())])
            }
            (Served::Pushed(g), Served::Pushed(w)) => text.t(
                key!("cli.deploy.seen_theme_other"),
                &[("got", g.clone()), ("want", w.clone())],
            ),
            (got, want) => text.t(
                key!("cli.deploy_package.seen_other"),
                &[("got", got.label(text)), ("want", want.label(text))],
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: &str = "0123456789abcdef";

    fn check(want: ThemeWant, theme: Option<&str>, package: Option<&str>) -> Option<Mismatch> {
        want.check(theme.map(str::to_owned), package.map(str::to_owned))
            .err()
    }

    #[test]
    fn an_installed_theme_must_answer_its_package_header_or_fall_back() {
        let text = Text::new("en");
        let fell = Cell::new(false);
        assert!(check(ThemeWant::Package(H, &fell), None, Some(H)).is_none());
        assert!(!fell.get());
        // The Worker fell back (the bundled default, or the pushed theme): passes, noted.
        for theme in [None, Some(H)] {
            let fell = Cell::new(false);
            assert!(check(ThemeWant::Package(H, &fell), theme, None).is_none());
            assert!(fell.get());
        }
        // Another installed version than D1's active one fails.
        let m = check(ThemeWant::Package(H, &fell), None, Some("fedcba9876543210")).unwrap();
        assert_eq!(m.record(), "/ package fedcba9876543210");
        assert!(m.words(&text).contains(H), "{}", m.words(&text));
        // A package header where none is active is caught as well.
        let whole = "a".repeat(64);
        let m = check(ThemeWant::Hash(&whole), None, Some(H)).unwrap();
        assert!(m.words(&text).contains(H));
        assert!(check(ThemeWant::Hash(&whole), Some(&whole[..16]), None).is_none());
        assert!(check(ThemeWant::Default, None, None).is_none());
        assert!(check(ThemeWant::Any, None, Some(H)).is_none());
    }

    #[test]
    fn an_active_installed_theme_wins_over_the_pushed_one_on_record() {
        let pushed = ThemeRecord {
            name: "paper".into(),
            version: "1.0.0".into(),
            hash: "b".repeat(64),
        };
        let active = Active::Package(
            format!("steven/paper@1.0.0#{H}"),
            H.into(),
            Cell::new(false),
        );
        let want = ThemeWant::of(Some(&pushed), &active);
        assert!(check(want, None, Some(H)).is_none());
        // The pushed theme rendering instead is a fallback, not a failure.
        assert!(check(want, Some(&pushed.hash[..16]), None).is_none());
        let want = ThemeWant::of(Some(&pushed), &Active::None);
        assert!(check(want, Some(&pushed.hash[..16]), None).is_none());
        assert!(matches!(
            ThemeWant::of(None, &Active::Unknown),
            ThemeWant::Any
        ));
    }
}
