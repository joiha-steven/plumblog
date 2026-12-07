//! Where the updater fetches from, and the key releases must be signed with. Production values
//! are constants; only a `contract-tests` build may point them at a local fake (the Worker
//! tests' GitHub and Cloudflare stand-in), so a release build can never be redirected by a
//! variable.

use plumblog_release::minisign::{KeyError, PublicKey};

/// The repository's REST API (public: no token).
pub const GITHUB_API: &str = "https://api.github.com/repos/joiha-steven/plumblog";
/// Release files, by tag then name; GitHub answers with a redirect to [`REDIRECT_PREFIXES`].
pub const GITHUB_DOWNLOAD: &str = "https://github.com/joiha-steven/plumblog/releases/download";
/// The only places a download may be redirected to (as `blog update` allows).
pub const REDIRECT_PREFIXES: [&str; 2] = [
    "https://objects.githubusercontent.com/",
    "https://release-assets.githubusercontent.com/",
];
/// A release's page, for the admin's link (never taken from the API's answer).
pub const RELEASE_PAGE: &str = "https://github.com/joiha-steven/plumblog/releases/tag/";
pub const CLOUDFLARE_API: &str = "https://api.cloudflare.com/client/v4";
/// The release key, as `blog update` checks it.
const RELEASE_KEY: &str = include_str!("../../../../release/minisign.pub");

/// Test builds only: the fake server's origin (`http://127.0.0.1:<port>`). Every production
/// URL keeps its path and gets this origin instead of its own, so the fake serves the same
/// paths GitHub and Cloudflare do.
#[cfg(feature = "contract-tests")]
pub const TEST_BASE_VAR: &str = "PLUMBLOG_TEST_UPDATE_BASE";
/// Test builds only: the base64 line of the test release key.
#[cfg(feature = "contract-tests")]
pub const TEST_KEY_VAR: &str = "PLUMBLOG_TEST_RELEASE_KEY";
/// Test builds without [`TEST_BASE_VAR`]: a closed local port, so no test ever reaches the
/// real GitHub or Cloudflare (`api.test.mjs` calls every route).
#[cfg(feature = "contract-tests")]
const TEST_NOWHERE: &str = "http://127.0.0.1:9";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bases {
    pub github_api: String,
    pub github_download: String,
    pub redirect_prefixes: Vec<String>,
    pub cloudflare: String,
}

impl Bases {
    fn production() -> Self {
        Self {
            github_api: GITHUB_API.to_owned(),
            github_download: GITHUB_DOWNLOAD.to_owned(),
            redirect_prefixes: REDIRECT_PREFIXES.iter().map(|p| (*p).to_owned()).collect(),
            cloudflare: CLOUDFLARE_API.to_owned(),
        }
    }

    /// Whether `url` may be fetched as (or redirected to) a release file.
    #[must_use]
    pub fn download_allowed(&self, url: &str) -> bool {
        url.starts_with(&format!("{}/", self.github_download))
            || self.redirect_prefixes.iter().any(|p| url.starts_with(p))
    }
}

/// The bases this build uses; `var` reads a Worker variable (unused by a release build).
#[must_use]
pub fn bases(var: impl Fn(&str) -> Option<String>) -> Bases {
    let production = Bases::production();
    #[cfg(feature = "contract-tests")]
    {
        let base = var(TEST_BASE_VAR).unwrap_or_else(|| TEST_NOWHERE.to_owned());
        let local = |url: &str| match url
            .find("://")
            .and_then(|i| url[i + 3..].find('/').map(|j| i + 3 + j))
        {
            Some(path) => format!("{base}{}", &url[path..]),
            None => format!("{base}/"),
        };
        Bases {
            github_api: local(&production.github_api),
            github_download: local(&production.github_download),
            redirect_prefixes: vec![format!("{base}/")],
            cloudflare: local(&production.cloudflare),
        }
    }
    #[cfg(not(feature = "contract-tests"))]
    {
        let _ = var;
        production
    }
}

/// The key `SHA256SUMS.minisig` must verify under.
///
/// # Errors
/// [`KeyError`] for a placeholder or malformed key.
pub fn release_key(var: impl Fn(&str) -> Option<String>) -> Result<PublicKey, KeyError> {
    #[cfg(feature = "contract-tests")]
    if let Some(k) = var(TEST_KEY_VAR) {
        return PublicKey::parse(&k);
    }
    let _ = &var;
    PublicKey::parse(RELEASE_KEY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_key_parses() {
        let key = PublicKey::parse(RELEASE_KEY).expect("release/minisign.pub");
        assert_eq!(key.to_file().lines().nth(1), RELEASE_KEY.lines().nth(1));
    }

    #[test]
    fn redirects_only_to_github_hosts() {
        let b = Bases::production();
        assert!(b.download_allowed(
            "https://github.com/joiha-steven/plumblog/releases/download/v1.2.3/SHA256SUMS"
        ));
        assert!(b.download_allowed("https://objects.githubusercontent.com/x"));
        assert!(b.download_allowed("https://release-assets.githubusercontent.com/x"));
        for bad in [
            "http://objects.githubusercontent.com/x",
            "https://objects.githubusercontent.com.evil.test/x",
            "https://github.com/joiha-steven/plumblog/releases/downloadx",
            "https://github.com/other/plumblog/releases/download/v1/x",
        ] {
            assert!(!b.download_allowed(bad), "{bad}");
        }
    }

    /// A release build never reads a variable: the overrides do not exist in it.
    #[cfg(not(feature = "contract-tests"))]
    #[test]
    fn release_builds_ignore_override_variables() {
        let var = |_: &str| -> Option<String> { panic!("a release build read a variable") };
        assert_eq!(bases(var), Bases::production());
        let built_in = PublicKey::parse(RELEASE_KEY).unwrap();
        assert_eq!(release_key(var).unwrap().key, built_in.key);
    }
}
