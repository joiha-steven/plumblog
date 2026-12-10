//! The smoke render of a theme update (decision 2026-12-10-update-auto-revert): once
//! `update_finish` made the update active, the update request renders a few of the site's own
//! pages with it (home and the newest post), through the readers' render path (`pages::render_in`), and reports the first
//! that fails. A reader request never changes package state, so this is the only place an
//! update can be undone by itself. Only failures these pages show are caught: a page with other
//! data may still fail later and fall back to the default theme for readers, as before.

use plumblog_model::package_store::package_tag;
use plumblog_store::SiteStore;
use std::fmt::Write;

use crate::api::Ctx;
use crate::pages::source::ReaderSource;
use crate::pages::{Outcome, RenderError, db_source, render_in};
use crate::theme_runtime::ActiveTheme;

/// Longest `detail` kept for the log and the answer, in chars.
const MAX_DETAIL: usize = 300;

/// What the smoke found.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Smoke {
    /// Every page rendered with the update.
    Fine { pages: usize },
    /// The update failed on `path`: a template error, or the update did not load at all.
    Broken { path: String, detail: String },
    /// Nothing can be concluded (a D1 or R2 read failed): the update stays, as it would
    /// without the smoke.
    Unchecked(String),
    /// The site no longer names the update (the owner switched meanwhile): theirs stands.
    Switched,
}

/// What loading the update gave: `read_failed` from `theme_package::select` (an R2 read that
/// may work next time), `is_update` whether the theme now chosen is the update. Only a document
/// that was read and refused counts against the update.
fn loaded(read_failed: bool, is_update: bool) -> Option<Smoke> {
    match (is_update, read_failed) {
        (true, _) => None,
        (false, true) => Some(Smoke::Unchecked(
            "the update's document could not be read (theme.package_fetch_failed in the Worker log)"
                .to_owned(),
        )),
        (false, false) => Some(Smoke::Broken {
            path: "/".to_owned(),
            detail: "the update did not load (theme.package_invalid in the Worker log)".to_owned(),
        }),
    }
}

/// One page's render, as the smoke reads it.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Rendered,
    /// A redirect within the site: its target is rendered instead (once).
    Follow(String),
    Broken(String),
    Unchecked(String),
}

fn step(r: std::result::Result<Outcome, RenderError>) -> Step {
    match r {
        Ok(Outcome::Redirect(to) | Outcome::Stored(to) | Outcome::TempRedirect(to))
            if to.starts_with('/') && !to.starts_with("//") =>
        {
            Step::Follow(to)
        }
        Ok(_) => Step::Rendered,
        Err(RenderError::Theme(d)) => Step::Broken(d),
        Err(RenderError::Other(d)) => Step::Unchecked(d),
    }
}

/// `detail` cut to [`MAX_DETAIL`] chars.
fn short(detail: &str) -> String {
    match detail.char_indices().nth(MAX_DETAIL) {
        Some((at, _)) => format!("{}...", &detail[..at]),
        None => detail.to_owned(),
    }
}

/// The pages tried: home and the newest post. Each render costs several D1 queries, and the
/// whole update request must stay well under the free plan's 50 subrequests (measured by
/// package-update-revert.test.mjs), so tag, series, 404 and feed pages are not tried.
fn paths(post: Option<String>) -> Vec<String> {
    let mut out = vec!["/".to_owned()];
    out.extend(post);
    out
}

/// Whether the theme this request now renders with is the installed update `reference`
/// (`<id>@<version>#<hash16>`), not the pushed or default one a failed load leaves.
fn is_update(theme: &ActiveTheme, reference: &str) -> bool {
    match theme {
        ActiveTheme::Package(p) => p.installed && package_tag(reference).as_deref() == Some(p.tag),
        ActiveTheme::Static(_) => false,
    }
}

/// Renders the site's pages with the update `reference`, which `update_finish` just made
/// active. The isolate's choice is refreshed from the site row first, so the pages use it.
pub(super) async fn run(ctx: &Ctx, reference: &str) -> Smoke {
    crate::theme_runtime::prepare(&ctx.env).await;
    let head = match ctx.store.site_head().await {
        Ok(h) => h,
        Err(e) => return Smoke::Unchecked(format!("site row: {e}")),
    };
    if head.theme_package.as_deref() != Some(reference) {
        return Smoke::Switched;
    }
    let started = now();
    let read_failed = crate::theme_package::select(
        head.theme_package.as_deref(),
        head.plugin_packages.as_deref(),
    )
    .await;
    // Where the time goes (wall time; on Cloudflare the clock moves only at I/O), for the
    // CPU budget of the update request.
    let mut times = format!("load_ms={}", now().saturating_sub(started));
    let year = crate::pages::year::tag_at(head.this_year, crate::pages::year::now_ms());
    let choice = crate::theme_runtime::choose(year);
    let chosen = choice.theme.as_ref().is_ok_and(|t| is_update(t, reference));
    if let Some(verdict) = loaded(read_failed, chosen) {
        return verdict;
    }
    let db = db_source(&ctx.store);
    let settings = match db.settings().await {
        Ok(s) => s,
        Err(e) => return Smoke::Unchecked(format!("settings: {e}")),
    };
    let post = match ctx.store.smoke_post(&settings.lang).await {
        Ok(v) => v,
        Err(e) => return Smoke::Unchecked(format!("pages to try: {e}")),
    };
    let post = post.map(|(lang, slug)| settings.post_url(&lang, &slug));
    let list = paths(post);
    for path in &list {
        let started = now();
        let mut at = path.clone();
        for hop in 0..2 {
            match step(render_in(&choice, &db, &db, &db, &at, "").await) {
                Step::Follow(to) if hop == 0 => at = to,
                Step::Rendered | Step::Follow(_) => break,
                Step::Broken(d) => {
                    return Smoke::Broken {
                        path: at,
                        detail: short(&d),
                    };
                }
                Step::Unchecked(d) => return Smoke::Unchecked(format!("{at}: {}", short(&d))),
            }
        }
        let _ = write!(times, " {path}={}", now().saturating_sub(started));
    }
    worker::console_log!("theme.update_smoke_times {times}");
    Smoke::Fine { pages: list.len() }
}

fn now() -> u64 {
    worker::Date::now().as_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_tried_are_home_and_the_newest_post() {
        assert_eq!(paths(Some("/hello".to_owned())), ["/", "/hello"]);
        assert_eq!(paths(None), ["/"]);
    }

    #[test]
    fn only_a_template_error_counts_as_broken() {
        assert_eq!(
            step(Err(RenderError::Theme("bad".into()))),
            Step::Broken("bad".into())
        );
        // A store read that failed says nothing about the theme.
        assert_eq!(
            step(Err(RenderError::Other("d1".into()))),
            Step::Unchecked("d1".into())
        );
        let page = Outcome::Page {
            status: 404,
            content_type: "text/html",
            body: String::new(),
            cacheable: true,
        };
        assert_eq!(step(Ok(page)), Step::Rendered);
    }

    #[test]
    fn only_a_redirect_within_the_site_is_followed() {
        assert_eq!(
            step(Ok(Outcome::Redirect("/vi/xin-chao".into()))),
            Step::Follow("/vi/xin-chao".into())
        );
        assert_eq!(
            step(Ok(Outcome::Stored("//evil.example/".into()))),
            Step::Rendered
        );
        assert_eq!(
            step(Ok(Outcome::ExternalRedirect(
                "https://a.example/i.png".into()
            ))),
            Step::Rendered
        );
    }

    #[test]
    fn a_failed_read_keeps_the_update_and_a_refused_document_reverts_it() {
        assert_eq!(loaded(false, true), None);
        assert_eq!(
            loaded(true, true),
            None,
            "a stale copy that is the update still renders"
        );
        assert!(matches!(loaded(true, false), Some(Smoke::Unchecked(_))));
        assert!(matches!(
            loaded(false, false),
            Some(Smoke::Broken { ref path, .. }) if path == "/"
        ));
    }

    #[test]
    fn a_long_detail_is_cut_on_a_char_boundary() {
        let long = "\u{e9}".repeat(MAX_DETAIL + 5);
        let cut = short(&long);
        assert_eq!(cut.chars().count(), MAX_DETAIL + 3);
        assert!(cut.ends_with("..."));
        assert_eq!(short("ok"), "ok");
    }
}
