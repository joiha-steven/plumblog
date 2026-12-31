//! What a Worker serves now. Its script settings cannot say: they describe the version uploaded
//! last, deployed or not (seen on Cloudflare; an upload nobody deployed once moved a blog to an
//! empty database). So: the newest deployment, then its versions. Reads only.

use super::known::{bucket_binding, d1_binding, marker_binding};
use super::{Code, Failure, MARKER_BINDING, Run, SCRIPT_NOT_FOUND};
use crate::deploy::{live_versions, version_bindings};
use plumblog_i18n::key;
use serde_json::Value;

pub(crate) struct Live {
    /// The version with the largest share.
    pub(crate) version: String,
    pub(crate) bindings: Vec<Value>,
}

/// `None`: no Worker of that name. Several versions may share the traffic while they agree on
/// the data and on whose they are. A Worker with no deployment is a malformed reply, as for
/// [`crate::deploy::active_version`]: Cloudflare deploys a script's first upload itself.
pub(crate) fn live(run: &Run, worker: &str) -> Result<Option<Live>, Failure> {
    let versions = match live_versions(run.client, worker) {
        Ok(v) => v,
        Err(e) if e.has_code(SCRIPT_NOT_FOUND) => return Ok(None),
        Err(e) => return Err(run.api(&e)),
    };
    let mut found: Option<Live> = None;
    for version in versions {
        let bindings = version_bindings(run.client, worker, &version).map_err(|e| run.api(&e))?;
        match &found {
            None => found = Some(Live { version, bindings }),
            Some(first) if same_blog(&first.bindings, &bindings) => {}
            Some(_) => {
                return Err(Failure::new(
                    Code::VersionsDisagree,
                    run.cx.text,
                    key!("cli.error.versions_disagree"),
                    &[
                        ("name", worker.to_string()),
                        ("binding", MARKER_BINDING.to_string()),
                    ],
                ));
            }
        }
    }
    Ok(found)
}

/// One version may lack the marker (the button's copy never sets it); two markers are two blogs.
fn same_blog(a: &[Value], b: &[Value]) -> bool {
    let markers = (marker_binding(a), marker_binding(b));
    d1_binding(a) == d1_binding(b)
        && bucket_binding(a) == bucket_binding(b)
        && !matches!(markers, (Some(x), Some(y)) if x != y)
}
