//! Loops across both kinds of redirect (#502): an exact row and a folder rule can send a
//! visitor round (`/c` -> `/a/x` with `/a/*` -> `/c`), though each kind alone is checked when
//! written. The reader follows one rule per request, so the write follows the hops instead:
//! exact chains as the reader collapses them, then the folder rule of a path no row matches.

use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{RedirectStore, folder_hop, normalize_from, other_spelling};

use crate::api::Ctx;

/// Hops followed before a walk counts as too long: each is one lookup, and a real site's
/// exact rows collapse into one hop, so only a long ring of folder rules gets near it.
const MAX_WALK: usize = 12;

/// A path as the reader looks it up: no query or fragment, no trailing slash.
fn path(p: &str) -> String {
    normalize_from(p.split(['?', '#']).next().unwrap_or(p))
}

/// Follows a new row's target through exact rows (as if `replaces` were gone) and folder rules
/// (`rules` as stored, the new set) and refuses when it comes back where `back` says, or runs
/// past [`MAX_WALK`] hops. `back` gets each path in its stored spelling.
pub(super) async fn refuse(
    ctx: &Ctx,
    lang: &str,
    to: &str,
    replaces: Option<&str>,
    rules: &[(String, String)],
    back: impl Fn(&str) -> bool,
) -> Result<()> {
    let mut seen: Vec<String> = Vec::new();
    let mut at = path(to);
    for _ in 0..MAX_WALK {
        let again = |p: &str| seen.iter().any(|s| s == p || other_spelling(lang, s) == p);
        if back(&at) || back(&other_spelling(lang, &at)) || again(&at) {
            let why = format!("to: following the redirects from {to:?} leads back here");
            return Err(Error::new(ErrorCode::RedirectLoop, why).at("to"));
        }
        let hit = match replaces {
            Some(old) => ctx.store.find_redirect_hit_except(&at, lang, old).await?,
            None => ctx.store.find_redirect_hit(&at, lang).await?,
        };
        let next = match hit {
            // A broken exact chain is the exact-row check's to report.
            Some(h) if h.refused => return Ok(()),
            Some(h) => path(&h.to),
            None => match folder_hop(rules, &at) {
                Some(t) => path(&t),
                None => return Ok(()),
            },
        };
        seen.push(at);
        at = next;
    }
    let why = format!("to: the redirects from {to:?} run past {MAX_WALK} hops");
    Err(Error::new(ErrorCode::RedirectLoop, why).at("to"))
}
