//! The guides `blog guide` prints, and the same ones as the Worker's lazy `guides` module
//! serves over MCP (docs/ARCHITECTURE.md, Lazy JS modules): one source, so they cannot disagree.

use crate::cloudflare::endpoint;
use crate::text::Text;
use crate::theme::contract;
use plumblog_i18n::{Key, key};
use serde_json::json;
use std::fmt::Write;

// `GUIDES`: `(topic, summary, text)` for every guides/*.md (build.rs).
include!(concat!(env!("OUT_DIR"), "/guides.rs"));

/// `(topic, summary key, build)`.
pub type Generated = (&'static str, Key, fn(&Text) -> String);

/// References built from code at run time, so they can never drift from what the blog
/// accepts.
pub const GENERATED: &[Generated] = &[
    ("api", key!("cli.guide.api_summary"), |_| api_reference()),
    ("contract", contract::SUMMARY, contract::reference),
    ("options", key!("cli.guide.options_summary"), |_| {
        plumblog_render::options::reference()
    }),
    (
        "token",
        key!("cli.guide.token_summary"),
        endpoint::token_guide,
    ),
];

/// `blog guide api`: the Worker's `/api/v1` route table, the same data that routes requests
/// and answers `GET /api/v1/reference`.
fn api_reference() -> String {
    use plumblog_model::api::{Access, INT_SETTINGS, MAX_LIMIT, ROUTES, RouteId};
    let mut o = format!(
        "# HTTP API v1\n\n\
         JSON over HTTPS. Send `Authorization: Bearer plb_...` (an API token) or use the admin \
         session. Errors: `{{\"error\": \"<code>\", \"field\": \"<name>\"}}` (`field` only for input \
         errors). Lists page with an opaque `cursor` (`next_cursor` of the previous page) and \
         `limit` <= {MAX_LIMIT}; follow `next_cursor` until it is null, as a filtered page (such as \
         `missing_sizes=true`) may be short or empty before the end; a 400 `input.invalid` on \
         `cursor` (one kept across an upgrade, or made up) means start again from the first page. \
         Tags list in display-name order, series by slug. Integers only, no floats. `GET /api/v1/reference` serves this \
         table as JSON.\n"
    );
    for r in ROUTES {
        let access = match r.access {
            Access::Read => "read".to_owned(),
            Access::Require(p) => p.as_str().to_owned(),
        };
        let _ = write!(
            o,
            "\n## {} {}\n\naccess: {access}\n",
            r.method.as_str(),
            r.path
        );
        if !r.also.is_empty() {
            let also: Vec<&str> = r.also.iter().map(|p| p.as_str()).collect();
            let _ = writeln!(o, "also, when the input calls for it: {}", also.join(", "));
        }
        if r.session_only {
            let _ = writeln!(o, "session only (API tokens get 403)");
        }
        if !r.session_only_keys.is_empty() {
            let _ = writeln!(
                o,
                "session only (API tokens get 403) for keys: {}",
                r.session_only_keys.join(", ")
            );
        }
        if !r.note.is_empty() {
            let _ = writeln!(o, "note: {}", r.note);
        }
        let _ = writeln!(
            o,
            "body: {}, limit {} bytes\nanswer: {} {}",
            r.body.as_str(),
            r.documented_max_body(),
            r.status,
            r.response
        );
        if let Some(v) = r.variants {
            let _ = writeln!(o, "variants: {}", v.as_str());
        }
        if let Some(d) = r.dedupe {
            let _ = writeln!(
                o,
                "dedupe: {} on `{}` (optional, verified by R2 against the body): the \
                 caller's existing item, answer {} {}, unchanged",
                d.as_str(),
                d.field(),
                d.status(),
                r.response
            );
        }
        for f in r.fields {
            let need = if f.required { "required" } else { "optional" };
            let _ = writeln!(
                o,
                "- `{}` ({}, {}, {need})",
                f.name,
                f.ty.as_str(),
                f.at.as_str()
            );
        }
        if r.id == RouteId::SettingPut {
            for s in INT_SETTINGS {
                // The free plan's range and default, which every site shares.
                let s = s.for_plan(plumblog_model::plan::Plan::Free);
                let _ = writeln!(
                    o,
                    "checked key `{}`: integer {}..={}, default {} while unset",
                    s.key, s.min, s.max, s.default
                );
            }
        }
    }
    o
}

/// `guides-text.mjs`, which `scripts/worker-entry` writes into the Worker bundle:
/// `[topic, summary, title, text]` per guide, in English.
#[must_use]
pub fn module() -> String {
    let text = Text::new("en");
    let row = |name: &str, summary: &str, body: &str| {
        let title = body.lines().next().and_then(|l| l.strip_prefix("# "));
        json!([name, summary, title.unwrap_or_default().trim(), body])
    };
    let mut rows: Vec<_> = GUIDES.iter().map(|(n, s, b)| row(n, s, b)).collect();
    for (name, summary, build) in GENERATED {
        rows.push(row(name, &text.t(*summary, &[]), &build(&text)));
    }
    format!(
        "export const GUIDES = {};\n",
        serde_json::Value::Array(rows)
    )
}
