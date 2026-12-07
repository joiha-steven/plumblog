//! The references built from code, listed once for `blog guide` (built when asked, in the
//! owner's language) and for the Worker's build script (built in English and served over MCP),
//! so the two cannot disagree. The includer brings `Text` and `endpoint` into scope.
use super::{Text, endpoint};
use plumblog_i18n::{Key, key};

/// `(topic, summary key, build)`.
pub type Generated = (&'static str, Key, fn(&Text) -> String);

pub const GENERATED: &[Generated] = &[
    ("api", key!("cli.guide.api_summary"), |_| {
        plumblog_model::api_reference::markdown()
    }),
    ("options", key!("cli.guide.options_summary"), |_| {
        plumblog_render::options::reference()
    }),
    (
        "token",
        key!("cli.guide.token_summary"),
        endpoint::token_guide,
    ),
];
