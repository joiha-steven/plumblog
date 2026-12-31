//! Every Cloudflare resource one blog owns, named from the blog's `<name>` in one place
//! (decision `2026-12-13-plugin-worker`, Naming).

/// What a blog called `<name>` owns on Cloudflare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Names {
    /// The blog Worker and its D1: `<name>`.
    pub worker: String,
    pub d1: String,
    /// The media bucket: `<name>-media`.
    pub media: String,
    /// The plugin Worker and its own D1: `<name>-jobs`.
    pub jobs_worker: String,
    pub jobs_d1: String,
    /// The tag both Workers carry: `plumblog:<name>`.
    pub tag: String,
}

/// The blog Worker's service binding to the plugin Worker.
/// Ends the plugin Worker's and its D1's names; a blog name may never end in it
/// ([`crate::setup::valid_name`]), so no blog's resources are another blog's.
pub const PLUGIN_WORKER_SUFFIX: &str = "-jobs";
pub const PLUGIN_WORKER_BINDING: &str = "JOBS";
/// Starts the tag of every blog's Workers, whichever the blog.
pub(crate) const TAG_PREFIX: &str = "plumblog:";

impl Names {
    /// The names of the blog called `name` (already checked by [`crate::setup::valid_name`]).
    #[must_use]
    pub fn of(name: &str) -> Self {
        Self {
            worker: name.to_owned(),
            d1: name.to_owned(),
            media: format!("{name}-media"),
            jobs_worker: format!("{name}{PLUGIN_WORKER_SUFFIX}"),
            jobs_d1: format!("{name}{PLUGIN_WORKER_SUFFIX}"),
            tag: format!("{TAG_PREFIX}{name}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::{MAX_NAME, valid_name};

    #[test]
    fn every_resource_is_named_from_the_blog() {
        assert_eq!(
            Names::of("plumblog"),
            Names {
                worker: "plumblog".into(),
                d1: "plumblog".into(),
                media: "plumblog-media".into(),
                jobs_worker: "plumblog-jobs".into(),
                jobs_d1: "plumblog-jobs".into(),
                tag: "plumblog:plumblog".into(),
            }
        );
    }

    #[test]
    fn the_longest_name_still_gives_valid_cloudflare_names() {
        let name = "a".repeat(MAX_NAME);
        assert!(valid_name(&name));
        let n = Names::of(&name);
        // Workers and D1 take up to 63 characters of `a-z 0-9 -`; R2 buckets 3 to 63.
        for s in [&n.worker, &n.d1, &n.media, &n.jobs_worker, &n.jobs_d1] {
            assert!(s.len() <= 63, "{s}");
            assert!(
                s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            );
        }
        assert_eq!(n.jobs_worker.len(), 55);
        assert!(!valid_name(&"a".repeat(MAX_NAME + 1)));
    }
}
