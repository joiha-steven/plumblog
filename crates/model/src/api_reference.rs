//! The HTTP API reference for AI operators, as Markdown.

use crate::api::{Access, INT_SETTINGS, MAX_LIMIT, ROUTES, RouteId};
use crate::plan::Plan;
use std::fmt::Write;

/// `blog guide api` and `plumblog://guides/api`: the Worker's `/api/v1` route table, the same
/// data that routes requests and answers `GET /api/v1/reference`.
#[must_use]
pub fn markdown() -> String {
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
                let s = s.for_plan(Plan::Free);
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
