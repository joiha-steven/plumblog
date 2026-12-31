//! Every request the Worker answers that writes (D1 or R2), and what limits it: the source of
//! the table in docs/ARCHITECTURE.md (Users and auth, after "Daily upload cap"), which the test
//! below keeps equal to [`table`] (`BLESS=1` rewrites it).
//!
//! `/api/v1` writes come from `plumblog_model::api::ROUTES`, the table the router dispatches
//! on, so a new one shows up by itself. Everything else is routed by hand (`fetch` in lib.rs,
//! `api::route`, the comment form, `/mcp`) and is listed in [`OTHER`]: a new non-GET arm there,
//! or a GET that starts writing, goes in this list in the same change. Test only: nothing here
//! reaches the wasm.

use std::fmt::Write as _;

use plumblog_auth::ratelimit::{LOCK_AFTER, TURNSTILE_AFTER, WINDOW_MS};
use plumblog_model::api::{
    self, Access, Method, UPLOAD_DAILY_BYTES_SETTING, WRITE_DAILY_ROWS_SETTING,
    WRITE_LIMIT_BINDING, WRITE_ROWS_ESTIMATE,
};
use plumblog_model::plan::{FREE, PAID};

use crate::api::limit::OPTIONS_PER_WINDOW;
use plumblog_comments::{
    CHECKS_PER_WINDOW, CHECKS_WINDOW_MS, COMMENTS_PER_WINDOW, COMMENTS_WINDOW_MS,
    PREVIEWS_PER_WINDOW,
};

/// What limits a write. Each is described once, under the table ([`describe`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Guard {
    WriteCounter,
    Upload,
    Mcp,
    SignIn,
    PasskeyOptions,
    PasskeySignIn,
    Reauth,
    ReauthCounted,
    Comment,
    Preview,
    SessionOnly,
    OncePerToken,
    SessionRenewal,
    PageStore,
    OncePerSite,
    UpdateCache,
    SignedLink,
    TestOnly,
}

const ALL_GUARDS: &[Guard] = &[
    Guard::WriteCounter,
    Guard::Upload,
    Guard::Mcp,
    Guard::SignIn,
    Guard::PasskeyOptions,
    Guard::PasskeySignIn,
    Guard::Reauth,
    Guard::ReauthCounted,
    Guard::Comment,
    Guard::Preview,
    Guard::SessionOnly,
    Guard::OncePerToken,
    Guard::SessionRenewal,
    Guard::PageStore,
    Guard::OncePerSite,
    Guard::UpdateCache,
    Guard::SignedLink,
    Guard::TestOnly,
];

/// A write routed outside the `/api/v1` table.
struct Write {
    method: &'static str,
    path: &'static str,
    who: &'static str,
    guard: Guard,
}

const fn w(method: &'static str, path: &'static str, who: &'static str, guard: Guard) -> Write {
    Write {
        method,
        path,
        who,
        guard,
    }
}

const OTHER: &[Write] = &[
    w("POST", "/api/auth/login", "anonymous", Guard::SignIn),
    w(
        "POST",
        "/api/auth/login/two-step",
        "anonymous, sign-in challenge",
        Guard::SignIn,
    ),
    w(
        "POST",
        "/api/auth/setup",
        "anonymous, setup code",
        Guard::SignIn,
    ),
    w(
        "POST",
        "/api/auth/reset",
        "anonymous, reset code",
        Guard::SignIn,
    ),
    w(
        "POST",
        "/api/auth/invite/accept",
        "anonymous, invite code",
        Guard::SignIn,
    ),
    w(
        "POST",
        "/api/auth/passkey/login/options",
        "anonymous",
        Guard::PasskeyOptions,
    ),
    w(
        "POST",
        "/api/auth/passkey/login/verify",
        "anonymous",
        Guard::PasskeySignIn,
    ),
    w("POST", "/api/auth/password", "session", Guard::Reauth),
    w("POST", "/api/auth/two-step/setup", "session", Guard::Reauth),
    w(
        "POST",
        "/api/auth/two-step/recovery",
        "session",
        Guard::Reauth,
    ),
    w(
        "POST",
        "/api/auth/two-step/disable",
        "session",
        Guard::Reauth,
    ),
    w(
        "POST",
        "/api/auth/two-step/enable",
        "session",
        Guard::WriteCounter,
    ),
    w(
        "POST",
        "/api/auth/passkey/register/verify",
        "session",
        Guard::ReauthCounted,
    ),
    w("DELETE", "/api/auth/passkey/{id}", "session", Guard::Reauth),
    w("PATCH", "/api/auth/me", "session", Guard::WriteCounter),
    w("POST", "/api/auth/logout", "session", Guard::SessionOnly),
    w(
        "POST",
        "/api/auth/logout/others",
        "session",
        Guard::SessionOnly,
    ),
    w(
        "POST",
        "/api/auth/passkey/register/options",
        "session",
        Guard::WriteCounter,
    ),
    w("POST", "/api/auth/tokens", "session", Guard::ReauthCounted),
    w(
        "DELETE",
        "/api/auth/tokens/{id}",
        "session",
        Guard::OncePerToken,
    ),
    w("POST", "/mcp", "token", Guard::Mcp),
    w(
        "POST",
        "/{slug}/comments, /{lang}/{slug}/comments",
        "anonymous",
        Guard::Comment,
    ),
    w(
        "POST",
        "/{slug}/comments/preview, /{lang}/{slug}/comments/preview",
        "anonymous, same origin",
        Guard::Preview,
    ),
    w(
        "POST",
        "/comments/subscription/confirm, /comments/subscription/unsubscribe",
        "anonymous, signed link",
        Guard::SignedLink,
    ),
    w(
        "GET",
        "/api/* (any route)",
        "session",
        Guard::SessionRenewal,
    ),
    w("GET", "/* (reader pages)", "anonymous", Guard::PageStore),
    w("GET", "/api/auth/params", "anonymous", Guard::OncePerSite),
    w(
        "GET",
        "/api/v1/update",
        "session, `settings.manage`",
        Guard::UpdateCache,
    ),
    w(
        "any",
        "/__contract, /__seed, /__option, /__moderate, /__preview, /__instance, /__webhooks/*, /__crypto, /api/__probe/*",
        "test builds",
        Guard::TestOnly,
    ),
];

fn label(g: Guard) -> &'static str {
    match g {
        Guard::WriteCounter => "write counter",
        Guard::Upload => "write counter + upload cap",
        Guard::Mcp => "write counter (write tools)",
        Guard::SignIn => "sign-in counters",
        Guard::PasskeyOptions => "options counter",
        Guard::PasskeySignIn => "passkey counters",
        Guard::Reauth => "re-auth counters",
        Guard::ReauthCounted => "write counter + re-auth",
        Guard::Comment => "comment gate",
        Guard::Preview => "preview cap",
        Guard::SessionOnly => "session only",
        Guard::OncePerToken => "once per token",
        Guard::SessionRenewal => "session renewal",
        Guard::PageStore => "page store",
        Guard::OncePerSite => "once per site",
        Guard::UpdateCache => "release cache",
        Guard::SignedLink => "one row per signed link",
        Guard::TestOnly => "test builds only",
    }
}

fn describe(g: Guard) -> String {
    let min = WINDOW_MS / 60_000;
    // What the plan decides, free then paid, from the limits table.
    let (free_cap, paid_cap) = (FREE.global_cap, PAID.global_cap);
    let global_cap = format!("{free_cap} on the free plan, {paid_cap} on paid");
    match g {
        Guard::WriteCounter => format!(
            "the `{}` binding, then a D1 count per user (all its tokens; a \
             non-owner's sessions too): {} per {} s, and the rows its writes wrote today under the setting \
             `{WRITE_DAILY_ROWS_SETTING}` (default {} on the free plan, {} on paid; each write \
             reserves {WRITE_ROWS_ESTIMATE} first); the owner's browser session has its own \
             minute row (`write:user:<id>:session`) and no day cap, so a token can't block the \
             owner's saves. Anonymous: 401 before any count",
            WRITE_LIMIT_BINDING,
            format_args!(
                "{} on the free plan, {} on paid",
                FREE.write_rate.limit, PAID.write_rate.limit
            ),
            FREE.write_rate.period,
            FREE.write_daily_rows,
            PAID.write_daily_rows
        ),
        Guard::Upload => format!(
            "the write counter, checked before the body is read, then the daily byte cap \
             `{UPLOAD_DAILY_BYTES_SETTING}` (default {} GiB on the free plan, {} on paid) before R2",
            FREE.upload_daily_bytes >> 30,
            PAID.upload_daily_bytes >> 30
        ),
        Guard::Mcp => "tool calls that write dispatch through `/api/v1`, so the write counter \
                       (and the upload cap) apply; reads and protocol messages write nothing"
            .to_owned(),
        Guard::SignIn => format!(
            "D1 `login_failures` counters per login or code and per address in a {min}-minute \
             window, counted before the secret is checked: Turnstile after {TURNSTILE_AFTER} \
             failures, locked at {LOCK_AFTER}; site-wide cap of {global_cap} anonymous attempts \
             a window, past it each needs Turnstile (a browser with a valid known-device \
             cookie is not counted there)"
        ),
        Guard::PasskeyOptions => format!(
            "each call writes a challenge row: {OPTIONS_PER_WINDOW} per address per \
             {min}-minute window, inside the site-wide cap of {global_cap}"
        ),
        Guard::PasskeySignIn => format!(
            "D1 counters per address and per credential, as sign-in, inside the site-wide cap \
             of {global_cap}"
        ),
        Guard::Reauth => format!(
            "the current password (or, for passkeys, one of the user's own passkeys) is \
             re-checked and counted like sign-in (Turnstile after {TURNSTILE_AFTER}, locked at \
             {LOCK_AFTER}), outside the site-wide cap"
        ),
        Guard::ReauthCounted => "the write counter, before the body is parsed, then re-auth \
                                 (as above); adding a passkey also needs a fresh challenge from \
                                 `register/options` (also counted)"
            .to_owned(),
        Guard::Comment => format!(
            "Turnstile, then a D1 count of {COMMENTS_PER_WINDOW} per address per {} minutes \
             (only attempts with a valid token count), size caps; a malformed token is refused before any \
             D1 read or fetch; a well-shaped garbage token costs one siteverify fetch (#236), at most \
             {CHECKS_PER_WINDOW} per address (IPv4 /32, IPv6 /64) per {} minutes per isolate \
             (`comments::CHECKS_PER_WINDOW`, counted in memory so a flood still writes no row), then \
             `comments.rate_limited` before the call",
            COMMENTS_WINDOW_MS / 60_000,
            CHECKS_WINDOW_MS / 60_000
        ),
        Guard::Preview => format!(
            "writes nothing: same origin, {PREVIEWS_PER_WINDOW} per address per {} minutes per \
             isolate in memory, then `comments.rate_limited`",
            CHECKS_WINDOW_MS / 60_000
        ),
        Guard::SessionOnly => "a signed-in session writes its own rows; no count, so signing \
                               out always works (a login or password change in \
                               `PATCH /api/auth/me` is re-checked like re-auth)"
            .to_owned(),
        Guard::OncePerToken => "a signed-in session revokes its own unrevoked token, so at most \
                                one write per token it created (counted); not counted itself, so \
                                a token that used up its user's day can still be revoked"
            .to_owned(),
        Guard::SessionRenewal => "at most one D1 write per session per half lifetime \
                                  (`session::needs_renewal`); media and search read sessions \
                                  without renewing"
            .to_owned(),
        Guard::PageStore => "a cache miss of a 200 page with no credentials puts one R2 copy \
                             (key per deployed version, content version, theme and path; no \
                             query string), so writes are bounded by the pages that exist, not \
                             by requests; a failed put adds a system log row"
            .to_owned(),
        Guard::OncePerSite => "the first call creates the site id setting (`ensure_site_id`); \
                               every later one finds it and writes nothing"
            .to_owned(),
        Guard::UpdateCache => format!(
            "an owner session only; rewrites one R2 object (the latest release and its signed \
             files, under `{}`) when it is older than {} minutes or the owner asks again \
             (`refresh`)",
            crate::api::v1::update::STATE_PREFIX,
            crate::api::v1::update::CACHE_MINUTES
        ),
        Guard::SignedLink => "a POST changes only the row its checked token names".to_owned(),
        Guard::TestOnly => "compiled only with the `contract-tests` feature and enabled only \
                            by a variable tools/wrangler.dev.toml sets; never in a release"
            .to_owned(),
    }
}

fn v1_who(r: &api::Route) -> String {
    let who = if r.session_only {
        "session"
    } else {
        "token or session"
    };
    match r.access {
        Access::Read => format!("{who}, signed in"),
        Access::Require(p) => format!("{who}, `{}`", p.as_str()),
    }
}

/// The Markdown between the markers: one row per write, then what each protection means.
/// Every `(method, path pattern)` of a write the router sees under `/api` or `/mcp`: the
/// `/api/v1` table and [`OTHER`] without the reader pages, comment form and test routes. The
/// demo role's refusal test walks it (`api/demo.rs`).
pub fn all_writes() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = OTHER
        .iter()
        .filter(|o| matches!(o.method, "POST" | "PUT" | "PATCH" | "DELETE"))
        .filter(|o| o.path.starts_with("/api/") || o.path == "/mcp")
        .map(|o| (o.method.to_owned(), o.path.to_owned()))
        .collect();
    out.extend(
        api::ROUTES
            .iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| (r.method.as_str().to_owned(), r.path.to_owned())),
    );
    out
}

fn table() -> String {
    let mut rows: Vec<(String, String, String, Guard)> = OTHER
        .iter()
        .map(|o| {
            (
                o.method.to_owned(),
                o.path.to_owned(),
                o.who.to_owned(),
                o.guard,
            )
        })
        .collect();
    for r in api::ROUTES.iter().filter(|r| r.method != Method::Get) {
        // Only these reserve upload bytes (`media::reserve`; the start of an upload in parts
        // reserves the whole file, its parts nothing more); another raw body, such as a site icon
        // PNG at its fixed key, has the write counter alone.
        let guard = if matches!(
            r.id,
            api::RouteId::MediaUpload | api::RouteId::MediaVariant | api::RouteId::MediaUploadStart
        ) {
            Guard::Upload
        } else if r.fields.iter().any(|f| f.name == "current_password") {
            Guard::ReauthCounted
        } else {
            Guard::WriteCounter
        };
        rows.push((
            r.method.as_str().to_owned(),
            r.path.to_owned(),
            v1_who(r),
            guard,
        ));
    }
    let mut out = String::from("| Method | Path | Who | Protection |\n|---|---|---|---|\n");
    for (m, p, who, g) in &rows {
        // Code spans for the paths; a trailing "(...)" is prose.
        let path = p
            .split(", ")
            .map(|p| match p.split_once(" (") {
                Some((path, note)) => format!("`{path}` ({note}"),
                None => format!("`{p}`"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(out, "| {m} | {path} | {who} | {} |", label(*g));
    }
    out.push('\n');
    for g in ALL_GUARDS {
        let _ = writeln!(out, "- {}: {}.", label(*g), describe(*g));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    const BEGIN: &str = "<!-- write-routes:begin: generated by crates/worker/src/writes.rs; \
                         BLESS=1 cargo test -p plumblog-worker writes:: -->\n";
    const END: &str = "<!-- write-routes:end -->";

    #[test]
    fn every_guard_is_described_and_used() {
        for g in super::ALL_GUARDS {
            let used = super::OTHER.iter().any(|o| o.guard == *g)
                || matches!(g, super::Guard::WriteCounter | super::Guard::Upload);
            assert!(used, "{g:?} protects nothing; remove it");
        }
    }

    #[test]
    fn architecture_table_matches_the_code() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/architecture/rate-limits.md");
        let doc = std::fs::read_to_string(&path).unwrap();
        let start = doc
            .find(BEGIN)
            .unwrap_or_else(|| panic!("{} has no line {BEGIN}", path.display()))
            + BEGIN.len();
        let end = start
            + doc[start..].find(END).unwrap_or_else(|| {
                panic!("{} has no {END} after the begin marker", path.display())
            });
        let want = super::table();
        if std::env::var_os("BLESS").is_some() {
            std::fs::write(&path, format!("{}{want}{}", &doc[..start], &doc[end..])).unwrap();
            return;
        }
        assert!(
            doc[start..end] == want,
            "the write table in {} is stale: run `BLESS=1 cargo test -p plumblog-worker writes::`, \
             or paste this between the markers:\n{want}",
            path.display()
        );
    }
}
