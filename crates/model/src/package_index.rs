//! A package's update index (`update_url`, decision 2026-12-08-package-updates): which offered
//! version, if any, a site may update to. Pure: the Worker fetches and parses the JSON, this picks.
//!
//! An offer counts only if it is strictly newer than the active version (never a downgrade or a
//! reinstall), runs on this core's api, allows updating from the active version (`min_from`), and
//! names a zip at an address `check_update_url` accepts, with a sha256 and a size under the cap.
//! Every other offer is skipped with its reason, so the log can say why nothing was offered.

use crate::package::{ApiRange, Reason, Version, check_update_url};

/// The most offers an index may list; a longer one is refused whole.
pub const MAX_OFFERS: usize = 100;
/// The longest changelog kept for one offer, in characters (the admin shows it as plain text).
pub const MAX_CHANGELOG: usize = 4000;
/// A package zip's size cap: the same as an upload's (`MAX_FILE_BYTES` in packages.mjs).
pub const MAX_ZIP_BYTES: u64 = 25 * 1024 * 1024;

/// One offer as the index states it, before any check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawOffer {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub api_min: u32,
    pub api_max: u32,
    pub min_from: Option<String>,
    pub changelog: String,
}

/// An offer that passed every check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub version_text: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub changelog: String,
}

/// Why an offer was not taken; a machine code for the log, never text shown to a user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// The version is not strict semver.
    Version,
    /// Not newer than the active version: equal or older is never offered.
    NotNewer,
    /// A pre-release offered to a site on a stable version: only a pre-release site follows those.
    PreRelease,
    /// The api range is malformed or does not hold this core's api.
    Api,
    /// The active version is below the offer's `min_from` (or `min_from` is not semver).
    MinFrom,
    /// The zip address breaks a rule of `check_update_url`.
    Url(Reason),
    /// `sha256` is not 64 lowercase hex characters.
    Sha256,
    /// The size is 0 or over [`MAX_ZIP_BYTES`].
    Size,
}

impl Skip {
    /// The code written to the log.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Version => "version",
            Self::NotNewer => "not_newer",
            Self::PreRelease => "pre_release",
            Self::Api => "api",
            Self::MinFrom => "min_from",
            Self::Url(_) => "url",
            Self::Sha256 => "sha256",
            Self::Size => "size",
        }
    }
}

/// What an index gave: the newest acceptable offer, if any, and every offer skipped with why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub update: Option<Offer>,
    pub skipped: Vec<(String, Skip)>,
}

fn sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Checks one offer against the active version and the core's api.
///
/// # Errors
/// The first rule the offer breaks.
pub fn check(o: &RawOffer, active: &Version, core_api: u32) -> Result<Offer, Skip> {
    let version = Version::parse(&o.version).map_err(|_| Skip::Version)?;
    if version <= *active {
        return Err(Skip::NotNewer);
    }
    // A site on a stable release never moves to a beta; one on a pre-release follows newer
    // pre-releases and stables.
    if active.pre.is_empty() && !version.pre.is_empty() {
        return Err(Skip::PreRelease);
    }
    let api = ApiRange::new(o.api_min, o.api_max).map_err(|_| Skip::Api)?;
    if !api.contains(core_api) {
        return Err(Skip::Api);
    }
    if let Some(from) = &o.min_from {
        let from = Version::parse(from).map_err(|_| Skip::MinFrom)?;
        if *active < from {
            return Err(Skip::MinFrom);
        }
    }
    check_update_url(&o.url).map_err(Skip::Url)?;
    if !sha256(&o.sha256) {
        return Err(Skip::Sha256);
    }
    if o.size == 0 || o.size > MAX_ZIP_BYTES {
        return Err(Skip::Size);
    }
    Ok(Offer {
        version,
        version_text: o.version.clone(),
        url: o.url.clone(),
        sha256: o.sha256.clone(),
        size: o.size,
        changelog: o.changelog.chars().take(MAX_CHANGELOG).collect(),
    })
}

/// [`check`] against several apis a core reads (a Worker that reads two document shapes): the
/// offer passes when its range holds any of them; the error is the first one that is not about
/// the api (a bad url is a bad url whichever api is tried), else `Skip::Api`.
///
/// # Errors
/// The first rule the offer breaks.
pub fn check_any(o: &RawOffer, active: &Version, core_apis: &[u32]) -> Result<Offer, Skip> {
    let mut why = Skip::Api;
    for api in core_apis {
        match check(o, active, *api) {
            Err(Skip::Api) => {}
            Err(other) => {
                why = other;
                break;
            }
            ok => return ok,
        }
    }
    Err(why)
}

/// The newest offer that passes [`check`]; ties (the same precedence, other build metadata)
/// keep the one listed first.
#[must_use]
pub fn pick(offers: &[RawOffer], active: &Version, core_api: u32) -> Choice {
    pick_any(offers, active, &[core_api])
}

/// [`pick`] for a core that reads several apis ([`check_any`]).
#[must_use]
pub fn pick_any(offers: &[RawOffer], active: &Version, core_apis: &[u32]) -> Choice {
    let mut update: Option<Offer> = None;
    let mut skipped = Vec::new();
    for o in offers {
        match check_any(o, active, core_apis) {
            Ok(ok) => {
                if update.as_ref().is_none_or(|u| ok.version > u.version) {
                    update = Some(ok);
                }
            }
            Err(why) => skipped.push((o.version.clone(), why)),
        }
    }
    Choice { update, skipped }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cases the Worker's index reader runs too (tests/package-index-cases.json).
    #[test]
    fn shared_cases() {
        let all: serde_json::Value =
            serde_json::from_str(include_str!("../tests/package-index-cases.json")).unwrap();
        let cases = all["cases"].as_array().unwrap();
        assert!(cases.len() >= 12);
        for c in cases {
            let name = c["name"].as_str().unwrap();
            let offers: Vec<RawOffer> = c["offers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| RawOffer {
                    version: o["version"].as_str().unwrap().to_owned(),
                    url: o["url"].as_str().unwrap().to_owned(),
                    sha256: o["sha256"].as_str().unwrap().to_owned(),
                    size: o["size"].as_u64().unwrap(),
                    api_min: u32::try_from(o["api"]["min"].as_u64().unwrap()).unwrap(),
                    api_max: u32::try_from(o["api"]["max"].as_u64().unwrap()).unwrap(),
                    min_from: o["min_from"].as_str().map(str::to_owned),
                    changelog: o["changelog"].as_str().unwrap_or_default().to_owned(),
                })
                .collect();
            let active = Version::parse(c["active"].as_str().unwrap()).unwrap();
            let api = u32::try_from(c["api"].as_u64().unwrap()).unwrap();
            let got = pick(&offers, &active, api);
            let want_update = c["expect"]["update"].as_str();
            assert_eq!(
                got.update.as_ref().map(|u| u.version_text.as_str()),
                want_update,
                "{name}: update"
            );
            let want_skipped: Vec<(String, String)> = c["expect"]["skipped"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    (
                        s[0].as_str().unwrap().to_owned(),
                        s[1].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            let got_skipped: Vec<(String, String)> = got
                .skipped
                .iter()
                .map(|(v, w)| (v.clone(), w.code().to_owned()))
                .collect();
            assert_eq!(got_skipped, want_skipped, "{name}: skipped");
        }
    }

    #[test]
    fn a_long_changelog_is_cut_at_the_cap() {
        let o = RawOffer {
            version: "2.0.0".into(),
            url: "https://example.com/p.zip".into(),
            sha256: "a".repeat(64),
            size: 10,
            api_min: 1,
            api_max: 9,
            min_from: None,
            changelog: "\u{e9}".repeat(MAX_CHANGELOG + 5),
        };
        let got = check(&o, &Version::parse("1.0.0").unwrap(), 2).unwrap();
        assert_eq!(got.changelog.chars().count(), MAX_CHANGELOG);
    }

    #[test]
    fn a_core_reading_two_apis_takes_an_offer_for_either() {
        let offer = |min, max| RawOffer {
            version: "2.0.0".into(),
            url: "https://example.com/a.zip".into(),
            sha256: "a".repeat(64),
            size: 10,
            api_min: min,
            api_max: max,
            min_from: None,
            changelog: String::new(),
        };
        let active = Version::parse("1.0.0").unwrap();
        for (min, max, ok) in [
            (2, 2, true),
            (3, 3, true),
            (2, 3, true),
            (4, 4, false),
            (1, 1, false),
        ] {
            let got = pick_any(&[offer(min, max)], &active, &[2, 3])
                .update
                .is_some();
            assert_eq!(got, ok, "{min}..{max}");
        }
        assert!(pick(&[offer(3, 3)], &active, 2).update.is_none());
        // A fault that is not about the api is named whichever api was tried.
        let mut bad = offer(2, 2);
        bad.sha256 = "x".into();
        assert_eq!(check_any(&bad, &active, &[2, 3]).unwrap_err(), Skip::Sha256);
        assert_eq!(
            check_any(&offer(9, 9), &active, &[2, 3]).unwrap_err(),
            Skip::Api
        );
    }
}
