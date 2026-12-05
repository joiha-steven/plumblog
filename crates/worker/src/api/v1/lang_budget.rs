//! Site-language changes against the day's D1 write budget. A save of `site_lang`,
//! `site_languages` or `multilang` that adds or drops a listed language makes the settings triggers of
//! migration 0019 build or delete that language's listing in the same statement: thousands of
//! rows on a large site, more than a caller's daily budget or the Free plan's day can hold. So
//! before the save, the rows it would write are estimated from the listing counters (small
//! reads, never the posts; a frozen language listed again also by one read of its diff,
//! `d1::frozen_diff`), and a change that does not fit is refused with nothing written.
//! Turning `multilang` off (or changing `site_lang` while off) is also refused while two live
//! posts or pages of different groups share a slug, in any language, or a live post has a
//! router-owned one (off serves every version at `/<slug>` or `/<lang>/<slug>`).

use plumblog_model::plan::Plan;
use plumblog_model::{Error, ErrorCode, Result, api};
use plumblog_store::LogStore;
use plumblog_syslog::EventKind;

use super::{DAY_MS, Principal, caller_key, daily_rows_setting, day_exempt};
use crate::api::Ctx;
use crate::d1::{DayUsage, Fallbacks, FrozenDiff, LangCounters, SAVE_ROWS};
use crate::pages::reader_db::{MULTILANG_KEY, SITE_LANG_KEY, SITE_LANGUAGES_KEY, parse_settings};
use crate::pages::routes::RESERVED;
use plumblog_model::api::Multilang;

/// D1 rows that building one language's listing writes (the triggers' `INSERT ... SELECT`s,
/// migration 0019), from the counters of a language already listed (`c`) and the new
/// language's published posts (`native`). Since migration 0028 `by_lang` builds a row only for
/// a group with a post in the language (`native` rows); while off (`off`: a new main language)
/// every group of `c` gets one, the others as fallbacks. D1 bills an inserted row once plus
/// once per index entry it adds:
/// - a native `listing` row: the row, its `listing_home` and `listing_author` entries and
///   their native partial entries (0025) (5), plus 2 when in a series; a fallback row 3, plus 1;
/// - a native `tag_listing` row: the row, its `tag_listing_page` and `tag_listing_native`
///   entries (3); a fallback tag row 2;
/// - the recount's counter rows: home and author rows 1, series and tag rows 3 (their partial
///   index entries).
///
/// The new language's tags and series are scaled from `c`'s per row, so those terms are
/// estimates; with several languages added at once each is given every unbuilt post (an upper
/// bound).
#[must_use]
pub fn add_rows(c: &LangCounters, native: i64, off: bool) -> i64 {
    let (rows, nat) = add_shape(c, native, off);
    let scale = |x: i64, n: i64| if c.listed > 0 { x * n / c.listed } else { 0 };
    let tenths = W_ADD_ROW_NATIVE * nat
        + W_ADD_ROW_FALLBACK * (rows - nat)
        + W_ADD_SERIES_NATIVE * scale(c.in_series, nat)
        + W_ADD_SERIES_FALLBACK * scale(c.in_series, rows - nat)
        + W_ADD_TAG_NATIVE * scale(c.tag_rows, nat)
        + W_ADD_TAG_FALLBACK * scale(c.tag_rows, rows - nat);
    (tenths + 9) / 10 + 1 + c.authors + 3 * c.series + 3 * c.tags
}

/// The rows an added language gets and how many of them are native: `by_lang`, its own posts;
/// off, every group `c` lists.
fn add_shape(c: &LangCounters, native: i64, off: bool) -> (i64, i64) {
    let native = native.max(0);
    if off {
        (c.listed.max(native), native.min(c.listed.max(native)))
    } else {
        (native, native)
    }
}

// Per-row factors of [`add_rows`] in tenths: the index entries above, checked against D1's
// `rows_written` (tools/worker-test/lang-budget.test.mjs).
const W_ADD_ROW_NATIVE: i64 = 50;
const W_ADD_ROW_FALLBACK: i64 = 30;
const W_ADD_SERIES_NATIVE: i64 = 20;
const W_ADD_SERIES_FALLBACK: i64 = 10;
const W_ADD_TAG_NATIVE: i64 = 30;
const W_ADD_TAG_FALLBACK: i64 = 20;

/// D1 rows that building one language's listing reads, from a built language's counters (the
/// settings trigger's plan, asserted in crates/cli/tests/listing/plan.rs; every term linear):
/// - the published posts once for the groups (`posts_by_date`), then per group the post in
///   the language and the group's smallest id (`posts_group_lang`, an index entry and its row
///   per post of the group): 3 per published post (`site_posts`) and 2 per group;
/// - per new `listing` row its post's tags and the counter probes of its triggers, then the
///   recount of the language (home twice, author, series): 4 per row, 1 per row in a series;
/// - per new `tag_listing` row the link read, its upsert probe and the recount: 3;
/// - the counter rows the statement's first deletes scan.
///
/// The rows and tag rows as [`add_rows`] has them. Measured against D1's `rows_read` in
/// tools/worker-test/lang-budget.test.mjs.
#[must_use]
pub fn add_reads(c: &LangCounters, native: i64, off: bool) -> i64 {
    let (rows, _) = add_shape(c, native, off);
    let scale = |x: i64| if c.listed > 0 { x * rows / c.listed } else { 0 };
    3 * c.site_posts
        + 2 * c.listed
        + 4 * rows
        + scale(c.in_series)
        + 3 * scale(c.tag_rows)
        + 1
        + c.authors
        + c.series
        + c.tags
}

/// D1 rows that dropping a language writes, from its own counters (exact): D1 bills a deleted
/// row once, its index entries included (measured, docs/ARCHITECTURE.md, Write budget), and
/// the counter triggers skip a language no longer listed.
#[must_use]
pub fn remove_rows(c: &LangCounters) -> i64 {
    c.listed + c.tag_rows + 1 + c.authors + c.series + c.tags
}

/// D1 rows that freezing a language reads (multilang off): its home row, mark and run row,
/// never its listing rows (the trigger's drops find no language while off). Measured with the
/// save's own reads ([`FREEZE_SAVE_READS`]): 232 for two languages at 600 posts, 252 for three
/// at 2,000 (tools/worker-test/multilang-switch*.test.mjs), whatever the site's size.
const FREEZE_READS: i64 = 20;

/// What a save that freezes languages reads besides them: the settings, the language list,
/// the dirty set's run and the trigger's other statements.
const FREEZE_SAVE_READS: i64 = 192;

/// Reads of the slug guard (`d1::D1Store::slugs_free_guard`) when the write carries it
/// (`Change::guarded`): `SLUG_GUARD_READS_PER_POST` per published post (the count the budget has, `site_posts`; the guard also scans scheduled posts and pages, a few more in a normal site) plus a fixed
/// `SLUG_GUARD_READS_BASE` (the clash scan builds an automatic index and walks the reserved
/// words in every language). Measured 364 at 60 posts and 3,075 at 600; this gives 340 and 3,040.
/// Part of the settings batch's `rows_read`.
const SLUG_GUARD_READS_PER_POST: i64 = 5;
const SLUG_GUARD_READS_BASE: i64 = 40;

/// The guard's reads for a site of `posts` live posts.
const fn slug_guard_reads(posts: i64) -> i64 {
    SLUG_GUARD_READS_PER_POST * posts + SLUG_GUARD_READS_BASE
}

/// What a save that lists tracked frozen languages again reads besides their dirty groups
/// ([`FrozenDiff::dirty_reads`]): the settings, the language list, the dirty set's run and the
/// trigger's other statements, once. Measured with no edit (tools/worker-test/
/// multilang-switch*.test.mjs): 487 rows for two languages at 600 posts, 615 for three at 2,000.
const THAW_SAVE_READS: i64 = 231;

/// What a change does to the listed languages.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// multilang is off after the save: a removed language is frozen (kept, 0 rows), not
    /// dropped (migration 0021).
    pub freezes: bool,
    /// The save changes `multilang` (on or off): held to [`SaveLimits::FLIP`], whatever else
    /// it changes.
    pub flips: bool,
    /// The write carries the slug guard of issue #304 ([`slug_check`]): turning off, or a new
    /// main language while off. It looks at every live post once, in the same statement.
    pub guarded: bool,
    /// The main language after the save (`site_lang`).
    pub main: String,
    /// multilang before the save: from off, turning on deletes the fallback rows (0028).
    pub was: Multilang,
}

/// The most one save's listing rebuild may read and write (`rows`; `None`: no per-save cap,
/// only the day's and the caller's, [`over`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveLimits {
    pub reads: i64,
    pub rows: Option<i64>,
}

impl SaveLimits {
    /// A `site_lang`/`site_languages` change: the read bound of decision
    /// 2026-12-01-language-change-budget, and writes held only to the day, so adding a
    /// language works up to about 18,000 posts in pairs (`api::LANGUAGE_CHANGE_MAX_READS`).
    pub const LIST: Self = Self {
        reads: api::LANGUAGE_CHANGE_MAX_READS,
        rows: None,
    };
    /// A `multilang` flip lists or freezes every other language in one statement: 40% of the
    /// Free day (`api::MULTILANG_FLIP_MAX_READS`, `api::MULTILANG_FLIP_MAX_ROWS`).
    pub const FLIP: Self = Self {
        reads: api::MULTILANG_FLIP_MAX_READS,
        rows: Some(api::MULTILANG_FLIP_MAX_ROWS),
    };

    /// The limits `ch` is held to.
    #[must_use]
    pub fn of(ch: &Change) -> Self {
        if ch.flips { Self::FLIP } else { Self::LIST }
    }

    /// The write limit the refusal reports: a list change has none per save, so the most any
    /// save may write, the plan's D1 day.
    #[must_use]
    pub fn reported_rows(self, plan: Plan) -> i64 {
        self.rows.unwrap_or(plan.limits().d1_daily_rows)
    }
}

/// The stored rows once `key` becomes `value` (`None`: deleted).
fn after_save(
    stored: &[(String, String)],
    key: &str,
    value: Option<&str>,
) -> Vec<(String, String)> {
    let mut next: Vec<(String, String)> =
        stored.iter().filter(|(k, _)| k != key).cloned().collect();
    if let Some(v) = value {
        next.push((key.to_owned(), v.to_owned()));
    }
    next
}

/// Languages the reader lists before and after `key` becomes `value` (`None`: deleted), as the
/// reader (and the `listing_langs` view) parses them: `site_languages` counts only while
/// `multilang` is `by_lang`, so a flip adds or drops those languages and an edit of the list
/// while off changes nothing.
#[must_use]
pub fn change(stored: &[(String, String)], key: &str, value: Option<&str>) -> Change {
    let langs = |rows: &[(String, String)]| parse_settings(rows).languages;
    let before = langs(stored);
    let next = after_save(stored, key, value);
    let after = langs(&next);
    let after_settings = parse_settings(&next);
    let freezes = after_settings.multilang == Multilang::Off;
    let was = parse_settings(stored).multilang;
    let flips = was != after_settings.multilang;
    Change {
        added: after
            .iter()
            .filter(|l| !before.contains(l))
            .cloned()
            .collect(),
        removed: before
            .iter()
            .filter(|l| !after.contains(l))
            .cloned()
            .collect(),
        freezes,
        flips,
        guarded: slug_check(stored, key, value),
        main: after_settings.lang,
        was,
    }
}

/// The added languages that are frozen (built, kept while multilang was off): listed again,
/// each is made right as a diff, so its cost is its [`FrozenDiff`].
#[must_use]
pub fn frozen_added(change: &Change, counters: &[(String, LangCounters)]) -> Vec<String> {
    change
        .added
        .iter()
        .filter(|l| counters.iter().any(|(c, n)| c == *l && n.built && n.frozen))
        .cloned()
        .collect()
}

/// Rows the change writes: each added language from `reference`'s counters, each dropped one
/// from its own; a language the triggers would skip (already built, or never built) costs 0.
/// A language frozen instead of dropped (multilang off) costs its `listing_frozen` mark and
/// its run (`listing_frozen_since`), plus the run's start once (migration 0022); a frozen
/// language listed again costs its diff (`diffs`, [`FrozenDiff::rows`]; of the dirty groups
/// only when `tracked`, plus its run row), or its bound ([`FrozenDiff::bound_rows`], its rows
/// and the reference's) when its diff was not read, plus once the set's rows (emptied when
/// nothing stays frozen; counted whenever one is listed again, an upper bound).
#[must_use]
pub fn estimate(
    change: &Change,
    reference: &LangCounters,
    counters: &[(String, LangCounters)],
    diffs: &[(String, FrozenDiff)],
) -> i64 {
    let of = |l: &str| counters.iter().find(|(c, _)| c == l).map(|(_, c)| *c);
    let diff = |l: &str| diffs.iter().find(|(c, _)| c == l).map(|(_, d)| *d);
    let added: i64 = change
        .added
        .iter()
        .filter(|l| !of(l).is_some_and(|c| c.built && !c.frozen))
        .map(|l| match (of(l), diff(l)) {
            (Some(c), Some(d)) if c.frozen => d.rows() + i64::from(c.tracked),
            (Some(c), None) if c.frozen => FrozenDiff::bound_rows(
                (c.listed, c.tag_rows),
                (reference.listed, reference.tag_rows),
            ),
            _ => add_rows(reference, reference.unbuilt_posts, change.freezes),
        })
        .sum();
    let removed: i64 = change
        .removed
        .iter()
        .filter_map(|l| of(l).filter(|c| c.built))
        .map(|c| if change.freezes { 2 } else { remove_rows(&c) })
        .sum();
    let run = i64::from(removed > 0 && change.freezes);
    let thawed = frozen_added(change, counters);
    let set = if thawed.is_empty() {
        0
    } else {
        of(&thawed[0]).map_or(0, |c| c.dirty_groups) + 1
    };
    added + removed + run + set + SAVE_ROWS
}

/// Rows the change's one statement reads: a dropped language reads about the rows it deletes,
/// which the write limits already bound, so it is not counted; a frozen one [`FREEZE_READS`]. A
/// frozen language listed again reads its dirty groups when `tracked`
/// ([`FrozenDiff::dirty_reads`]), else its whole language, plus its diff's triggers
/// ([`FrozenDiff::reads`]; [`FrozenDiff::bound_reads`] when its diff was not read). 0 when
/// nothing is built.
#[must_use]
pub fn estimate_reads(
    change: &Change,
    reference: &LangCounters,
    counters: &[(String, LangCounters)],
    diffs: &[(String, FrozenDiff)],
) -> i64 {
    let of = |l: &str| counters.iter().find(|(c, _)| c == l).map(|(_, c)| *c);
    let diff = |l: &str| diffs.iter().find(|(c, _)| c == l).map(|(_, d)| *d);
    let frozen: i64 = change
        .removed
        .iter()
        .filter_map(|l| of(l).filter(|c| c.built && change.freezes))
        .map(|_| FREEZE_READS)
        .reduce(|a, b| a + b)
        .map_or(0, |n| n + FREEZE_SAVE_READS);
    let thaws = frozen_added(change, counters)
        .iter()
        .any(|l| of(l).is_some_and(|c| c.tracked));
    let frozen = frozen + if thaws { THAW_SAVE_READS } else { 0 };
    let frozen = if change.guarded {
        frozen.saturating_add(slug_guard_reads(reference.site_posts))
    } else {
        frozen
    };
    change
        .added
        .iter()
        .filter(|l| !of(l).is_some_and(|c| c.built && !c.frozen))
        .map(|l| match of(l) {
            Some(c) if c.built && c.frozen => match diff(l) {
                Some(d) if c.tracked => d.dirty_reads(c.dirty_groups),
                Some(d) => d.reads(reference.site_posts, c.listed, c.tag_rows),
                None => FrozenDiff::bound_reads(
                    reference.site_posts,
                    (c.listed, c.tag_rows),
                    (reference.listed, reference.tag_rows),
                ),
            },
            _ => add_reads(reference, reference.unbuilt_posts, change.freezes),
        })
        .fold(frozen, i64::saturating_add)
}

/// The rebuild's floor: its reads with nothing changed in any frozen language (every statement
/// reads its whole language, or its dirty groups when tracked) and no fallback row to build
/// (the build still walks the published posts), so no diff or count can make it read less.
#[must_use]
pub fn floor_reads(
    change: &Change,
    reference: &LangCounters,
    counters: &[(String, LangCounters)],
) -> i64 {
    let none: Vec<(String, FrozenDiff)> = frozen_added(change, counters)
        .into_iter()
        .map(|l| (l, FrozenDiff::default()))
        .collect();
    let fallbacks = fallback_cost(change, reference, counters, None).1;
    estimate_reads(change, reference, counters, &none).saturating_add(fallbacks)
}

/// The language whose fallback rows the save builds (migration 0028: while off, the main
/// language once, unless marked built), with its counters and whether `listing_dirty`'s groups
/// are left out of the count (a tracked frozen language: its thaw builds them). `None` when no
/// fallback step runs, or when the language's build or full thaw already makes them (an added
/// language not built yet, [`add_rows`]; an untracked frozen one, its diff).
#[must_use]
pub fn fallback_target(
    change: &Change,
    counters: &[(String, LangCounters)],
) -> Option<(String, LangCounters, bool)> {
    if !change.freezes {
        return None;
    }
    let c = counters
        .iter()
        .find(|(l, _)| *l == change.main)
        .map(|(_, c)| *c)?;
    if !c.built || c.fallbacks.is_some() {
        return None;
    }
    match (c.frozen, c.tracked) {
        (false, _) => Some((change.main.clone(), c, false)),
        (true, true) => Some((change.main.clone(), c, true)),
        (true, false) => None,
    }
}

/// The fallback rows turning multilang on deletes (0028: every `native = 0` row of each marked
/// language), from the counters of the languages read (the main one, and those listed again);
/// a frozen language rebuilt whole is left out, since its diff counts them gone.
#[must_use]
pub fn purged(change: &Change, counters: &[(String, LangCounters)]) -> Vec<(i64, Fallbacks)> {
    if change.freezes || change.was != Multilang::Off {
        return Vec::new();
    }
    counters
        .iter()
        .filter(|(_, c)| c.built && (!c.frozen || c.tracked))
        .filter_map(|(_, c)| Some((c.listed, c.fallbacks?)))
        .collect()
}

/// What the fallback count (`D1Store::fallback_count`) gives: the rows [`fallback_target`]'s build makes, and
/// the published posts of every language (the walk; the counters know listed ones only).
pub type Counted = (Fallbacks, i64);

/// Rows written and read by the save's fallback steps (migration 0028): the build of
/// [`fallback_target`] from its count (`counted`; `None`, nothing to build: the floor) and the
/// purge of [`purged`]. No bound from the counters stands in for the count: posts of a language
/// no longer listed have no counter, yet turning off builds a row for each of their groups. Those
/// posts are walked by the build and by the slug guard of the same save, so they are added to
/// its reads too.
#[must_use]
pub fn fallback_cost(
    change: &Change,
    reference: &LangCounters,
    counters: &[(String, LangCounters)],
    counted: Option<Counted>,
) -> (i64, i64) {
    let build = fallback_target(change, counters).map_or((0, 0), |_| {
        let (f, published) = counted.unwrap_or_default();
        let walk = published.max(reference.site_posts);
        let unlisted = walk - reference.site_posts;
        let guard = if change.guarded {
            SLUG_GUARD_READS_PER_POST * unlisted
        } else {
            0
        };
        (f.build_rows(), f.build_reads(walk).saturating_add(guard))
    });
    purged(change, counters)
        .iter()
        .fold(build, |(w, r), (lang_rows, f)| {
            (
                w + f.purge_rows(),
                r.saturating_add(f.purge_reads(*lang_rows)),
            )
        })
}

/// Whether the frozen languages' diffs must be read: only when their bounds (`rows`, `reads`,
/// from [`estimate`] and [`estimate_reads`] without diffs) do not fit. When they fit, the bound
/// is reserved and settled to the real rows after the request, so the diff (a read about as
/// large as the rebuild's) would buy nothing.
#[must_use]
pub fn needs_diff_on(
    plan: Plan,
    rows: i64,
    reads: i64,
    limits: SaveLimits,
    usage: &DayUsage,
    cap: Option<i64>,
) -> bool {
    over_save(rows, reads, limits) || over_on(plan, rows, usage, cap).is_some()
}

/// [`needs_diff_on`] for the free plan, the numbers the unit tests are written in.
#[cfg(test)]
#[must_use]
pub fn needs_diff(
    rows: i64,
    reads: i64,
    limits: SaveLimits,
    usage: &DayUsage,
    cap: Option<i64>,
) -> bool {
    needs_diff_on(Plan::Free, rows, reads, limits, usage, cap)
}

/// Whether one save would read or write more than `limits` ([`SaveLimits::of`]), whatever is
/// left today.
#[must_use]
pub fn over_save(rows: i64, reads: i64, limits: SaveLimits) -> bool {
    reads > limits.reads || limits.rows.is_some_and(|max| rows > max)
}

/// The settings one check reads in its single query.
const BUDGET_KEYS: [&str; 4] = [
    SITE_LANG_KEY,
    SITE_LANGUAGES_KEY,
    MULTILANG_KEY,
    api::WRITE_DAILY_ROWS_SETTING,
];

/// The limit a change passed, with its numbers.
#[derive(Debug, PartialEq, Eq)]
pub struct Over {
    pub code: ErrorCode,
    pub limit: i64,
    pub left: i64,
}

/// [`over_on`] for the free plan, the numbers the unit tests are written in.
#[cfg(test)]
#[must_use]
pub fn over(rows: i64, usage: &DayUsage, cap: Option<i64>) -> Option<Over> {
    over_on(Plan::Free, rows, usage, cap)
}

/// Which limit `rows` passes, if any: the plan's D1 day minus the rows the counters saw today
/// (every caller), then the caller's own budget (`cap`; `None` for the owner's session).
#[must_use]
pub fn over_on(plan: Plan, rows: i64, usage: &DayUsage, cap: Option<i64>) -> Option<Over> {
    let day = plan.limits().d1_daily_rows;
    let d1_left = (day - usage.spent).max(0);
    if rows > d1_left {
        return Some(Over {
            code: ErrorCode::LanguagesOverD1,
            limit: day,
            left: d1_left,
        });
    }
    let cap = cap?;
    let left = (cap - usage.caller.unwrap_or_default()).max(0);
    (rows > left).then_some(Over {
        code: ErrorCode::LanguagesOverBudget,
        limit: cap,
        left,
    })
}

/// The `write_daily_rows` cap as the counter reads it: the stored integer when in range, else
/// the default (`CAP_SQL`, crates/worker/src/d1/log.rs).
fn cap_of(stored: &[(String, String)], plan: Plan) -> i64 {
    let d = daily_rows_setting(plan);
    stored
        .iter()
        .find(|(k, _)| k == d.key)
        .filter(|(_, v)| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|(_, v)| v.parse::<i64>().ok())
        .filter(|n| (d.min..=d.max).contains(n))
        .unwrap_or(d.default)
}

/// Before `key` becomes `value` (`None`: deleted): refuses a site-language change whose
/// listing rebuild would not fit in what one save may ([`SaveLimits`]) or in what is left today,
/// before any write. Costs 1 read for any `site_lang`/`site_languages` save and 2 more when the
/// listed languages change, plus one per frozen language listed again (its diff: of its dirty
/// groups when tracked, else about as large as its rebuild's reads); an allowed change by a
/// day-capped caller also reserves its estimate in one atomic update, traded for its real rows
/// after the request (`settle_writes`).
///
/// # Errors
///
/// `LanguagesOverSave` (with `estimated_reads`, `limit_reads`, `estimated_rows`, `limit_rows`)
/// when the rebuild would read or write more than [`SaveLimits::of`] the change;
/// `LanguagesOverD1` or `LanguagesOverBudget` (with
/// `estimated_rows`, `limit_rows`, `left_rows`, and `resets_at` when waiting helps); a storage
/// error of the reads.
pub async fn check(ctx: &Ctx, p: &Principal, key: &str, value: Option<&str>) -> Result<()> {
    if key != SITE_LANG_KEY && key != SITE_LANGUAGES_KEY && key != MULTILANG_KEY {
        return Ok(());
    }
    let rid = ctx.request_id.as_str();
    let (stored, mut read) = ctx.store.budget_settings(&BUDGET_KEYS).await?;
    let langs: Vec<(String, String)> = stored
        .iter()
        .filter(|(k, _)| k != api::WRITE_DAILY_ROWS_SETTING)
        .cloned()
        .collect();
    if slug_check(&langs, key, value) {
        read += refuse_slugs_off_cannot_serve(ctx).await?;
    }
    let ch = change(&langs, key, value);
    if ch.added.is_empty() && ch.removed.is_empty() {
        return Ok(());
    }
    let (counters, reference, r) = read_counters(ctx, &ch, &parse_settings(&langs).lang).await?;
    read += r;
    let caller = caller_key(p)?;
    let limits = SaveLimits::of(&ch);
    // Reads first: no day helps, and nothing is reserved yet. An untracked frozen language's
    // rebuild reads its whole language whatever changed, so its diff (a read about as large)
    // is read only when that floor fits: the estimate's own read stays under the limit too.
    let floor = floor_reads(&ch, &reference, &counters);
    if floor > limits.reads {
        let summary = format!(
            "added={:?} removed={:?} estimated_reads={floor} (before the diff) rows_read={read}",
            ch.added, ch.removed
        );
        return Err(save_refused(ctx, p, (&caller, key, &summary), (0, floor), limits, &ch).await);
    }
    let day = ctx.now.div_euclid(DAY_MS);
    let (usage, r) = ctx.store.day_usage(&caller, day).await?;
    read += r;
    let plan = ctx.plan().await;
    let cap = (!day_exempt(p)).then(|| cap_of(&stored, plan));
    let (rows, reads, diffs, fallbacks, r) =
        estimates(ctx, &ch, (&reference, &counters), &usage, cap).await?;
    read += r;
    let summary = format!(
        "added={:?} removed={:?} counters={counters:?} {} estimated_rows={rows} estimated_reads={reads} spent_today={} caller_today={:?} cap={cap:?} rows_read={read}",
        ch.added,
        ch.removed,
        inputs(&ch, &counters, &diffs, fallbacks),
        usage.spent,
        usage.caller
    );
    if over_save(rows, reads, limits) {
        return Err(
            save_refused(ctx, p, (&caller, key, &summary), (rows, reads), limits, &ch).await,
        );
    }
    let mut refused = over_on(plan, rows, &usage, cap);
    if refused.is_none()
        && let (Some(cap), Some(_)) = (cap, usage.caller)
        && !ctx.store.reserve_day_rows(&caller, day, rows, cap).await?
    {
        // Another write spent the rows between the read and the reservation.
        refused = Some(Over {
            code: ErrorCode::LanguagesOverBudget,
            limit: cap,
            left: 0,
        });
    }
    let Some(o) = refused else {
        if cap.is_some() && usage.caller.is_some() {
            if let Some((_, _, reserved)) = ctx.write_day.borrow_mut().as_mut() {
                *reserved = reserved.saturating_add(rows);
            }
        } else if cap.is_some() {
            // The write counter failed earlier in this request (it allows then): nothing to
            // reserve on, so settle adds the real rows.
            worker::console_error!(
                "[{rid}] lang_budget {caller}: no counter row today, not reserved"
            );
        }
        worker::console_log!("[{rid}] lang_budget allowed {summary}");
        return Ok(());
    };
    worker::console_log!("[{rid}] lang_budget refused {} {summary}", o.code.as_str());
    log(ctx, p, &caller, &o, rows, &ch).await;
    let mut e = Error::new(
        o.code,
        format!(
            "{key}: the listing change writes about {rows} D1 rows, {} left of {} today",
            o.left, o.limit
        ),
    )
    .with_number("estimated_rows", rows)
    .with_number("limit_rows", o.limit)
    .with_number("left_rows", o.left);
    // Tomorrow helps only when the change fits in a whole day.
    if rows <= o.limit {
        e = e.with_number("resets_at", (day + 1).saturating_mul(DAY_MS));
    }
    Err(e)
}

/// The counters of the languages `ch` adds or drops and of `reference_lang` (the current
/// default, always built: an added language's reference), that one's, and the rows read.
async fn read_counters(
    ctx: &Ctx,
    ch: &Change,
    reference_lang: &str,
) -> Result<(Vec<(String, LangCounters)>, LangCounters, u64)> {
    let mut wanted = ch.added.clone();
    wanted.extend(ch.removed.iter().cloned());
    wanted.push(reference_lang.to_owned());
    let (counters, read) = ctx.store.lang_counters(&wanted).await?;
    let reference = counters
        .iter()
        .find(|(l, _)| *l == reference_lang)
        .map(|(_, c)| *c)
        .unwrap_or_default();
    Ok((counters, reference, read))
}

/// The estimate of `ch`'s rows written and read: the fallback build is always counted (one read
/// linear in the published posts, [`fallback_cost`]); a tracked frozen language's diff of its
/// dirty groups is always read (linear in them; none read when the set is empty); an untracked
/// one's bound is used, or, when that does not fit ([`needs_diff`]), its diff, read here. The
/// diffs, the fallback count, and the rows read.
async fn estimates(
    ctx: &Ctx,
    ch: &Change,
    (reference, counters): (&LangCounters, &[(String, LangCounters)]),
    usage: &DayUsage,
    cap: Option<i64>,
) -> Result<(i64, i64, Vec<(String, FrozenDiff)>, Option<Counted>, u64)> {
    let limits = SaveLimits::of(ch);
    let total = |diffs: &[(String, FrozenDiff)], fb: Option<Counted>| {
        let (w, r) = fallback_cost(ch, reference, counters, fb);
        (
            estimate(ch, reference, counters, diffs) + w,
            estimate_reads(ch, reference, counters, diffs).saturating_add(r),
        )
    };
    let (mut diffs, mut read) = read_diffs(ctx, ch, counters, true).await?;
    let mut fallbacks = None;
    if let Some((lang, _, skip_dirty)) = fallback_target(ch, counters) {
        let (f, published, r) = ctx.store.fallback_count(&lang, skip_dirty).await?;
        read += r;
        fallbacks = Some((f, published));
    }
    let (rows, reads) = total(&diffs, fallbacks);
    if untracked_added(ch, counters).is_empty()
        || !needs_diff_on(ctx.plan().await, rows, reads, limits, usage, cap)
    {
        return Ok((rows, reads, diffs, fallbacks, read));
    }
    let (full, r) = read_diffs(ctx, ch, counters, false).await?;
    diffs.extend(full);
    read += r;
    let (rows, reads) = total(&diffs, fallbacks);
    Ok((rows, reads, diffs, fallbacks, read))
}

/// For the log, before `diff=`: each frozen language's diff, the fallback build, the purge, and
/// how the frozen languages were estimated ([`diff_label`]).
fn inputs(
    ch: &Change,
    counters: &[(String, LangCounters)],
    diffs: &[(String, FrozenDiff)],
    fallbacks: Option<Counted>,
) -> String {
    format!(
        "frozen_diffs={:?} fallback={} purge={:?} diff={}",
        diffs
            .iter()
            .map(|(l, d)| (l, d.columns()))
            .collect::<Vec<_>>(),
        fallback_label(ch, counters, fallbacks),
        purged(ch, counters),
        diff_label(ch, counters, diffs)
    )
}

/// For the log: the fallback build counted (`read:`, the language, the count and the published
/// posts walked), or none.
fn fallback_label(
    ch: &Change,
    counters: &[(String, LangCounters)],
    fallbacks: Option<Counted>,
) -> String {
    match (fallback_target(ch, counters), fallbacks) {
        (Some((l, _, _)), Some((f, published))) => format!("read:{l}:{f:?}:posts={published}"),
        _ => "none".to_owned(),
    }
}

/// The frozen languages `ch` lists again whose changes are not all in `listing_dirty`: rebuilt
/// whole.
fn untracked_added(ch: &Change, counters: &[(String, LangCounters)]) -> Vec<String> {
    frozen_added(ch, counters)
        .into_iter()
        .filter(|l| !counters.iter().any(|(c, n)| c == l && n.tracked))
        .collect()
}

/// For the log: how the frozen languages listed again are estimated: from the dirty set
/// (`dirty`), their whole diffs read (`read`) or skipped (their bounds), or there were none.
fn diff_label(
    ch: &Change,
    counters: &[(String, LangCounters)],
    diffs: &[(String, FrozenDiff)],
) -> &'static str {
    let untracked = untracked_added(ch, counters);
    if frozen_added(ch, counters).is_empty() {
        "none"
    } else if untracked.is_empty() {
        "dirty"
    } else if diffs.iter().any(|(l, _)| untracked.contains(l)) {
        "read"
    } else {
        "skipped"
    }
}

/// The diff of each frozen language `ch` lists again, the tracked ones (`dirty`: of the dirty
/// groups, none read when there are none) or the others (whole), one read each, and the rows
/// read.
async fn read_diffs(
    ctx: &Ctx,
    ch: &Change,
    counters: &[(String, LangCounters)],
    dirty: bool,
) -> Result<(Vec<(String, FrozenDiff)>, u64)> {
    let untracked = untracked_added(ch, counters);
    let mut diffs = Vec::new();
    let mut read = 0;
    for l in frozen_added(ch, counters) {
        if untracked.contains(&l) == dirty {
            continue;
        }
        let groups = counters
            .iter()
            .find(|(c, _)| *c == l)
            .map_or(0, |(_, n)| n.dirty_groups);
        if dirty && groups == 0 {
            diffs.push((l, FrozenDiff::default()));
            continue;
        }
        let (d, r) = ctx.store.frozen_diff(&l, dirty, !ch.freezes).await?;
        read += r;
        diffs.push((l, d));
    }
    Ok((diffs, read))
}

/// Whether the save turns `multilang` from `by_lang` to off (a bad value or a delete is off).
#[must_use]
pub fn turns_off(stored: &[(String, String)], key: &str, value: Option<&str>) -> bool {
    key == MULTILANG_KEY
        && parse_settings(stored).multilang == Multilang::ByLang
        && parse_settings(&after_save(stored, key, value)).multilang == Multilang::Off
}

/// Whether the save changes which posts off serves at `/<slug>`: turning off, or a new main
/// language while off (`site_lang` set or deleted). Then every live post is checked (any
/// language), so the language itself is not needed.
#[must_use]
pub fn slug_check(stored: &[(String, String)], key: &str, value: Option<&str>) -> bool {
    let before = parse_settings(stored);
    if turns_off(stored, key, value) {
        return true;
    }
    let after = parse_settings(&after_save(stored, key, value));
    before.multilang == Multilang::Off
        && after.multilang == Multilang::Off
        && after.lang != before.lang
}

/// Off serves a post at `/<slug>` as soon as the others of its group are taken down: refuses
/// the save while two live posts of different groups share a slug, in any language, naming the
/// pairs and the posts in them. The rows read.
async fn refuse_slug_clashes(ctx: &Ctx) -> Result<u64> {
    let (pairs, read) = ctx.store.slug_clashes().await?;
    if pairs.is_empty() {
        return Ok(read);
    }
    // One more read, by primary key, of at most twice `MAX_CLASHES` posts.
    let (posts, read2) = ctx.store.clash_posts(&pairs).await?;
    let read = read + read2;
    worker::console_log!(
        "[{}] multilang off refused {}: {} pairs of live posts share a slug {pairs:?} rows_read={read}",
        ctx.request_id.as_str(),
        ErrorCode::MultilangSlugClash.as_str(),
        pairs.len()
    );
    Err(Error::new(
        ErrorCode::MultilangSlugClash,
        format!(
            "multilang off: {} pairs of live posts share a slug (first {:?})",
            pairs.len(),
            pairs[0]
        ),
    )
    .with_pairs("clashes", pairs)
    .with_clash_posts(posts))
}

/// [`refuse_slug_clashes`] and [`refuse_reserved_slugs`]: what turning off, or a new main
/// language while off, may not leave behind. The rows read.
async fn refuse_slugs_off_cannot_serve(ctx: &Ctx) -> Result<u64> {
    let read = refuse_slug_clashes(ctx).await?;
    Ok(read + refuse_reserved_slugs(ctx).await?)
}

/// Turning off, or a new main language while off: refuses while a live post or page has a slug
/// the router owns (`RESERVED`), which off would serve at `/<slug>` where the
/// router answers first. 409 `settings.multilang_slug_clash` with that post's `post_id`. The
/// rows read.
async fn refuse_reserved_slugs(ctx: &Ctx) -> Result<u64> {
    let (found, read) = ctx.store.reserved_slug_post(RESERVED).await?;
    let Some(id) = found else {
        return Ok(read);
    };
    worker::console_log!(
        "[{}] multilang off refused {}: post {id} has a router-owned slug rows_read={read}",
        ctx.request_id.as_str(),
        ErrorCode::MultilangSlugClash.as_str()
    );
    Err(Error::new(
        ErrorCode::MultilangSlugClash,
        format!(
            "post {id} has a slug the site uses for something else, so it would be unreachable"
        ),
    )
    .with_number("post_id", id))
}

/// The refusal of a change whose rebuild reads or writes more than `limits` (`rows`,
/// `reads`: the estimate; `rows` 0 when refused on the reads' floor, before the diff), logged
/// like the others (`summary`: the numbers for the Worker log).
async fn save_refused(
    ctx: &Ctx,
    p: &Principal,
    (caller, key, summary): (&str, &str, &str),
    (rows, reads): (i64, i64),
    limits: SaveLimits,
    ch: &Change,
) -> Error {
    worker::console_log!(
        "[{}] lang_budget refused {} {summary}",
        ctx.request_id.as_str(),
        ErrorCode::LanguagesOverSave.as_str()
    );
    let o = Over {
        code: ErrorCode::LanguagesOverSave,
        limit: limits.reads,
        left: limits.reads,
    };
    log(ctx, p, caller, &o, reads, ch).await;
    over_save_error(key, (rows, reads), limits, ctx.plan().await)
}

/// The `LanguagesOverSave` error of a change estimated at `rows` written and `reads` read.
fn over_save_error(key: &str, (rows, reads): (i64, i64), limits: SaveLimits, plan: Plan) -> Error {
    Error::new(
        ErrorCode::LanguagesOverSave,
        format!(
            "{key}: the listing rebuild reads about {reads} and writes about {rows} D1 rows, more \
             than one save may ({} reads, {} rows)",
            limits.reads,
            limits.reported_rows(plan)
        ),
    )
    .with_number("estimated_reads", reads)
    .with_number("limit_reads", limits.reads)
    .with_number("estimated_rows", rows)
    .with_number("limit_rows", limits.reported_rows(plan))
}

/// One `api.limit_refused` entry with the numbers, at most once a minute per caller (like
/// `log_refusal`): an agent retrying the same save must not turn each refusal into a row.
async fn log(ctx: &Ctx, p: &Principal, caller: &str, o: &Over, rows: i64, ch: &Change) {
    let minute = ctx.now.div_euclid(60_000);
    let claimed = match ctx.store.claim_log_minute(caller, minute).await {
        Ok(c) => c,
        Err(e) => {
            worker::console_error!(
                "[{}] refusal log claim for {caller}: {e}; not logged",
                ctx.request_id.as_str()
            );
            false
        }
    };
    if !claimed {
        return;
    }
    // `rows`: reads for the read limit, writes for the others.
    let (limit, unit) = match o.code {
        ErrorCode::LanguagesOverD1 => ("d1_free_daily_rows", "rows"),
        ErrorCode::LanguagesOverSave if ch.flips => ("multilang_flip_max_reads", "reads"),
        ErrorCode::LanguagesOverSave => ("language_change_max_reads", "reads"),
        _ => (api::WRITE_DAILY_ROWS_SETTING, "rows"),
    };
    let mut event = p
        .event(ctx, EventKind::LimitRefused)
        .error(o.code)
        .field("limit", limit)
        .field(&format!("estimated_{unit}"), &rows.to_string())
        .field(&format!("limit_{unit}"), &o.limit.to_string());
    if unit == "rows" {
        event = event.field("left_rows", &o.left.to_string());
    }
    ctx.syslog(
        event
            .field("added", &ch.added.join(","))
            .field("removed", &ch.removed.join(",")),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn langs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn changes_follow_the_reader() {
        let stored = rows(&[
            ("site_languages", r#"["en","vi","fr"]"#),
            ("multilang", r#""by_lang""#),
        ]);
        let c = change(&stored, "site_languages", Some(r#"["en","vi"]"#));
        assert_eq!((c.added, c.removed), (vec![], langs(&["fr"])));
        let c = change(&stored, "site_languages", Some(r#"["en","vi","fr"]"#));
        assert!(c.added.is_empty() && c.removed.is_empty(), "same list");
        // Order and duplicates change nothing; an invalid item is skipped like the reader does.
        let c = change(&stored, "site_languages", Some(r#"["fr","vi","vi","EN!"]"#));
        assert!(c.added.is_empty() && c.removed.is_empty());
        // `site_lang` with no `site_languages`: the only language moves.
        let c = change(&[], "site_lang", Some(r#""vi""#));
        assert_eq!((c.added, c.removed), (langs(&["vi"]), langs(&["en"])));
        // ...but not when the new default was listed already.
        let c = change(&stored, "site_lang", Some(r#""vi""#));
        assert_eq!((c.added, c.removed), (vec![], vec![]));
        // Deleting the list drops all but the default; an invalid `site_lang` reads as en.
        let c = change(&stored, "site_languages", None);
        assert_eq!(c.removed, langs(&["vi", "fr"]));
        let c = change(&rows(&[("site_lang", r#""vi""#)]), "site_lang", Some("42"));
        assert_eq!((c.added, c.removed), (langs(&["en"]), langs(&["vi"])));
    }

    /// multilang decides whether `site_languages` counts: a flip adds or drops the listed
    /// languages but the main one, an edit of the list while off is no change, and anything
    /// but `"by_lang"` (a delete, a bad value) is off.
    #[test]
    fn multilang_flips_change_the_listed_languages() {
        let on = rows(&[
            ("site_lang", r#""vi""#),
            ("site_languages", r#"["en","vi","fr"]"#),
            ("multilang", r#""by_lang""#),
        ]);
        let off = rows(&[
            ("site_lang", r#""vi""#),
            ("site_languages", r#"["en","vi","fr"]"#),
            ("multilang", r#""off""#),
        ]);
        let c = change(&on, "multilang", Some(r#""off""#));
        assert_eq!((c.added, c.removed), (vec![], langs(&["en", "fr"])));
        let c = change(&on, "multilang", None);
        assert_eq!(c.removed, langs(&["en", "fr"]), "deleted is off");
        let c = change(&on, "multilang", Some(r#""by_lang""#));
        assert!(c.added.is_empty() && c.removed.is_empty(), "same mode");
        let c = change(&off, "multilang", Some(r#""by_lang""#));
        assert_eq!((c.added, c.removed), (langs(&["en", "fr"]), vec![]));
        let c = change(&off, "site_languages", Some(r#"["vi","de","ja"]"#));
        assert!(
            c.added.is_empty() && c.removed.is_empty(),
            "kept, not listed"
        );
        let c = change(&off, "site_languages", None);
        assert!(c.added.is_empty() && c.removed.is_empty());
        // The main language still moves while off.
        let c = change(&off, "site_lang", Some(r#""en""#));
        assert_eq!((c.added, c.removed), (langs(&["en"]), langs(&["vi"])));
        // Off freezes those languages: nothing dropped, the save, a mark and a run row each,
        // and the run's start.
        let drop = change(&on, "multilang", Some(r#""off""#));
        assert!(drop.freezes);
        let counters = vec![("en".to_owned(), FR), ("fr".to_owned(), FR)];
        assert_eq!(estimate(&drop, &FR, &counters, &[]), SAVE_ROWS + 2 * 2 + 1);
        assert_eq!(
            estimate_reads(&drop, &FR, &counters, &[]),
            2 * FREEZE_READS + FREEZE_SAVE_READS + slug_guard_reads(FR.site_posts)
        );
        // ...while removing a language stays a drop when by_lang.
        let removed = change(&on, "site_languages", Some(r#"["vi","en"]"#));
        assert!(!removed.freezes);
        assert_eq!(
            estimate(&removed, &FR, &counters, &[]),
            remove_rows(&FR) + SAVE_ROWS
        );
        // Back on: a frozen language costs its diff (here nothing changed: its mark), else
        // its bound (before its diff is read); a never built one a build. Plus the dirty
        // set's rows and run row, emptied (here none but the run row).
        let add = change(&off, "multilang", Some(r#""by_lang""#));
        let frozen = LangCounters { frozen: true, ..FR };
        let counters = vec![("en".to_owned(), frozen), ("fr".to_owned(), frozen)];
        let same = FrozenDiff::default();
        let diffs = vec![("en".to_owned(), same), ("fr".to_owned(), same)];
        assert_eq!(estimate(&add, &FR, &counters, &diffs), 2 + 1 + SAVE_ROWS);
        let sizes = (FR.listed, FR.tag_rows);
        let bound = FrozenDiff::bound_rows(sizes, sizes);
        assert_eq!(
            estimate(&add, &FR, &counters, &[]),
            2 * bound + 1 + SAVE_ROWS
        );
        assert!(
            bound > add_rows(&FR, FR.listed, false),
            "a diff can cost more than a build"
        );
        assert_eq!(
            estimate_reads(&add, &FR, &counters, &diffs),
            2 * same.reads(FR.site_posts, FR.listed, FR.tag_rows)
        );
        assert_eq!(
            floor_reads(&add, &FR, &counters),
            estimate_reads(&add, &FR, &counters, &diffs),
            "the floor is the unchanged diff's"
        );
        assert!(estimate_reads(&add, &FR, &counters, &[]) > floor_reads(&add, &FR, &counters));
        assert_eq!(frozen_added(&add, &counters), langs(&["en", "fr"]));
        assert_eq!(
            estimate(&add, &FR, &[], &[]),
            2 * add_rows(&FR, FR.listed, false) + SAVE_ROWS
        );
        let edit = change(&off, "site_languages", Some(r#"["vi","de"]"#));
        assert_eq!(estimate(&edit, &FR, &[], &[]), SAVE_ROWS, "0 listing rows");
        assert_eq!(estimate_reads(&edit, &FR, &[], &[]), 0);
    }

    /// Turning on costs each frozen language's diff: about nothing after no edit, more with
    /// every edit made while off, and far under a build from nothing for a few.
    #[test]
    fn the_turn_on_estimate_grows_with_the_diff() {
        let off = rows(&[
            ("site_languages", r#"["en","vi","fr"]"#),
            ("multilang", r#""off""#),
        ]);
        let add = change(&off, "multilang", Some(r#""by_lang""#));
        let frozen = LangCounters { frozen: true, ..FR };
        let counters = vec![("vi".to_owned(), frozen), ("fr".to_owned(), frozen)];
        // `n` edits in vi, each a changed listing row with its 3 tag rows, and a new post.
        let diff = |n: i64| FrozenDiff {
            rows_changed: n,
            tags_changed: 3 * n,
            rows_new: n / 10,
            tags_new: 3 * (n / 10),
            ..FrozenDiff::default()
        };
        let at = |n: i64| {
            let diffs = vec![
                ("vi".to_owned(), diff(n)),
                ("fr".to_owned(), FrozenDiff::default()),
            ];
            (
                estimate(&add, &FR, &counters, &diffs),
                estimate_reads(&add, &FR, &counters, &diffs),
            )
        };
        assert_eq!(
            at(0).0,
            SAVE_ROWS + 2 + 1,
            "the save, two marks and the set's run row"
        );
        let mut last = at(0);
        for n in [1, 10, 100, 1_000] {
            let now = at(n);
            assert!(
                now.0 > last.0 && now.1 > last.1,
                "{n}: {now:?} after {last:?}"
            );
            last = now;
        }
        assert!(
            at(10).0 * 50 < 2 * add_rows(&FR, FR.listed, false),
            "{:?}",
            at(10)
        );
        // Reads barely move: the rebuild reads its whole language whatever changed.
        assert!(
            at(10).1 < at(0).1 + at(0).1 / 50,
            "{:?} {:?}",
            at(10),
            at(0)
        );
    }

    /// An untracked frozen language's diff is read only when the bound does not fit: the
    /// owner's session on a fresh day fits a small site's bound and skips it; a token with
    /// little left, or a bound over D1's day or one save's share, reads it.
    #[test]
    fn the_diff_is_read_only_when_the_bound_does_not_fit() {
        let usage = |spent, caller| DayUsage { spent, caller };
        let off = rows(&[
            ("site_languages", r#"["en","fr"]"#),
            ("multilang", r#""off""#),
        ]);
        let add = change(&off, "multilang", Some(r#""by_lang""#));
        // Half the fixture: since 0028 a native row's bound is dearer, and the whole
        // fixture's bound (about 52,000 rows) passes one flip's write cap.
        let half = LangCounters {
            listed: FR.listed / 2,
            in_series: FR.in_series / 2,
            tag_rows: FR.tag_rows / 2,
            site_posts: FR.site_posts / 2,
            ..FR
        };
        let frozen = LangCounters {
            frozen: true,
            ..half
        };
        let counters = vec![("fr".to_owned(), frozen)];
        let rows = estimate(&add, &half, &counters, &[]);
        let reads = estimate_reads(&add, &half, &counters, &[]);
        let flip = SaveLimits::of(&add);
        assert_eq!(flip, SaveLimits::FLIP);
        assert!(!over_save(rows, reads, flip), "{rows} {reads}");
        assert!(
            !needs_diff(rows, reads, flip, &usage(0, None), None),
            "fits: skipped"
        );
        assert!(!needs_diff(
            rows,
            reads,
            flip,
            &usage(0, Some(0)),
            Some(1_000_000)
        ));
        assert!(
            needs_diff(rows, reads, flip, &usage(0, Some(20_000)), Some(25_000)),
            "a token"
        );
        assert!(
            needs_diff(rows, reads, flip, &usage(100_000 - rows + 1, None), None),
            "D1's day"
        );
        assert!(needs_diff(
            1,
            api::MULTILANG_FLIP_MAX_READS + 1,
            flip,
            &usage(0, None),
            None
        ));
        assert!(needs_diff(
            api::MULTILANG_FLIP_MAX_ROWS + 1,
            1,
            flip,
            &usage(0, None),
            None
        ));
    }

    /// A tracked frozen language (migration 0022) costs what its dirty groups change: after no
    /// edit a fixed few reads whatever the site's size; reads and writes grow with the groups
    /// changed, never with the site; untracked, the same language reads all of itself.
    #[test]
    fn a_tracked_turn_on_costs_its_dirty_groups() {
        let off = rows(&[
            ("site_languages", r#"["en","vi","fr"]"#),
            ("multilang", r#""off""#),
        ]);
        let add = change(&off, "multilang", Some(r#""by_lang""#));
        let at = |k: i64, groups: i64| {
            let c = LangCounters {
                listed: FR.listed * k,
                tag_rows: FR.tag_rows * k,
                site_posts: FR.site_posts * k,
                frozen: true,
                tracked: true,
                dirty_groups: groups,
                ..FR
            };
            let counters = vec![("vi".to_owned(), c), ("fr".to_owned(), c)];
            // Each dirty group an edit: a changed row and its 3 tag rows.
            let d = FrozenDiff {
                rows_changed: groups,
                tags_changed: 3 * groups,
                ..FrozenDiff::default()
            };
            let diffs = vec![("vi".to_owned(), d), ("fr".to_owned(), d)];
            let floor = floor_reads(&add, &FR, &counters);
            (
                estimate(&add, &FR, &counters, &diffs),
                estimate_reads(&add, &FR, &counters, &diffs),
                floor,
            )
        };
        assert_eq!(
            at(1, 0),
            at(10, 0),
            "no edit: the site's size does not count"
        );
        assert_eq!(
            at(1, 0).0,
            SAVE_ROWS + 2 * 2 + 1,
            "the save, marks, run rows"
        );
        assert!(at(1, 0).1 < 1_000, "a few reads: {:?}", at(1, 0));
        assert_eq!(at(1, 150), at(10, 150), "{:?}", at(10, 150));
        assert!(at(1, 1_500).0 > at(1, 150).0 && at(1, 1_500).1 > at(1, 150).1);
        assert!(
            at(1, 1_500).2 <= at(1, 1_500).1,
            "the floor is the unchanged diff's"
        );
        let untracked = LangCounters { frozen: true, ..FR };
        let counters = vec![("vi".to_owned(), untracked), ("fr".to_owned(), untracked)];
        assert!(floor_reads(&add, &FR, &counters) > 10 * at(1, 0).1);
    }

    /// While on, only `by_lang` -> off checks slugs: not a save that stays on, not other keys.
    #[test]
    fn only_turning_off_checks_slugs() {
        let on = rows(&[("multilang", r#""by_lang""#)]);
        assert!(turns_off(&on, "multilang", Some(r#""off""#)));
        assert!(turns_off(&on, "multilang", None));
        assert!(!turns_off(&on, "multilang", Some(r#""by_lang""#)));
        assert!(!turns_off(&on, "site_languages", None));
        assert!(!turns_off(&[], "multilang", Some(r#""off""#)));
        assert!(!turns_off(&[], "multilang", None));
        assert!(slug_check(&on, "multilang", Some(r#""off""#)));
        assert!(!slug_check(&on, "site_lang", Some(r#""fr""#)), "on");
    }

    /// While off, a new main language changes which post of each group is served: checked,
    /// from `posts`; the same language, other keys, or a change while on are not.
    #[test]
    fn a_new_main_language_while_off_checks_slugs() {
        let off = rows(&[
            ("site_lang", r#""en""#),
            ("site_languages", r#"["en","fr"]"#),
            ("multilang", r#""off""#),
        ]);
        assert!(slug_check(&off, "site_lang", Some(r#""fr""#)));
        assert!(!slug_check(&off, "site_lang", Some(r#""en""#)));
        assert!(!slug_check(&off, "site_languages", None));
        assert!(!slug_check(&off, "multilang", Some(r#""off""#)));
        assert!(!slug_check(&off, "multilang", Some(r#""by_lang""#)));
        // Deleting `site_lang` makes en the main language again.
        let off_fr = after_save(&off, "site_lang", Some(r#""fr""#));
        assert!(slug_check(&off_fr, "site_lang", None));
    }

    /// The 2,000-post fixture of tools/worker-test/listing-cost.test.mjs (1,000 groups, every
    /// third post in a series, 3 tags of 50 plus one on all): the shape of its counters.
    const FR: LangCounters = LangCounters {
        built: true,
        listed: 1001,
        in_series: 334,
        tag_rows: 3_900,
        authors: 1,
        series: 2,
        tags: 52,
        site_posts: 1_700,
        frozen: false,
        tracked: false,
        dirty_groups: 0,
        unbuilt_posts: 1001,
        fallbacks: None,
    };

    #[test]
    fn the_estimate_follows_the_trigger_shape() {
        assert_eq!(
            add_rows(&FR, FR.listed, false),
            5 * 1001 + 2 * 334 + 3 * 3_900 + 1 + 1 + 3 * 2 + 3 * 52
        );
        assert_eq!(remove_rows(&FR), 1001 + 3_900 + 1 + 1 + 2 + 52);
        let drop = Change {
            added: vec![],
            removed: langs(&["fr"]),
            freezes: false,
            flips: false,
            guarded: false,
            main: "en".to_owned(),
            was: Multilang::ByLang,
        };
        let counters = vec![("fr".to_owned(), FR)];
        assert_eq!(
            estimate(&drop, &FR, &counters, &[]),
            remove_rows(&FR) + SAVE_ROWS
        );
        let add = Change {
            added: langs(&["fr"]),
            removed: vec![],
            freezes: false,
            flips: false,
            guarded: false,
            main: "en".to_owned(),
            was: Multilang::ByLang,
        };
        assert_eq!(
            estimate(&add, &FR, &[], &[]),
            add_rows(&FR, FR.listed, false) + SAVE_ROWS
        );
        // A language the triggers skip costs nothing: built already, or never built.
        assert_eq!(estimate(&add, &FR, &counters, &[]), SAVE_ROWS);
        assert_eq!(estimate(&drop, &FR, &[], &[]), SAVE_ROWS);
    }

    /// A write that carries the slug guard reads every live post once more, in its statement.
    #[test]
    fn a_guarded_change_counts_the_slug_guard_reads() {
        let mut off = Change {
            added: vec![],
            removed: langs(&["fr"]),
            freezes: true,
            flips: true,
            guarded: false,
            main: "en".to_owned(),
            was: Multilang::ByLang,
        };
        let counters = vec![("fr".to_owned(), FR)];
        let plain = estimate_reads(&off, &FR, &counters, &[]);
        off.guarded = true;
        assert_eq!(
            estimate_reads(&off, &FR, &counters, &[]),
            plain + slug_guard_reads(FR.site_posts)
        );
    }

    /// Reads grow with the site, one term per row kind the rebuild touches; only an added
    /// language that is not built yet costs any. A list change's bound refuses a site between
    /// 40 and 50 times the fixture.
    #[test]
    fn the_read_estimate_is_linear_and_bounded() {
        assert_eq!(
            add_reads(&FR, FR.listed, false),
            3 * 1_700 + 6 * 1001 + 334 + 3 * 3_900 + 1 + 1 + 2 + 52
        );
        let add = Change {
            added: langs(&["fr", "de"]),
            removed: langs(&["vi"]),
            freezes: false,
            flips: false,
            guarded: false,
            main: "en".to_owned(),
            was: Multilang::ByLang,
        };
        assert_eq!(
            estimate_reads(&add, &FR, &[], &[]),
            2 * add_reads(&FR, FR.listed, false)
        );
        let built = vec![("fr".to_owned(), FR)];
        assert_eq!(
            estimate_reads(&add, &FR, &built, &[]),
            add_reads(&FR, FR.listed, false)
        );
        let scaled = |k: i64| LangCounters {
            listed: FR.listed * k,
            in_series: FR.in_series * k,
            tag_rows: FR.tag_rows * k,
            site_posts: FR.site_posts * k,
            ..FR
        };
        let list = SaveLimits::LIST;
        assert!(!over_save(
            1,
            add_reads(&scaled(40), 40 * FR.listed, false),
            list
        ));
        assert!(over_save(
            1,
            add_reads(&scaled(50), 50 * FR.listed, false),
            list
        ));
    }

    /// 10,000 posts in pairs (5,000 groups), 3 tags a post.
    const PAIRS_10K: LangCounters = LangCounters {
        built: true,
        listed: 5_000,
        in_series: 1_000,
        tag_rows: 15_000,
        authors: 1,
        series: 2,
        tags: 50,
        site_posts: 10_000,
        frozen: false,
        tracked: false,
        dirty_groups: 0,
        unbuilt_posts: 5_000,
        fallbacks: None,
    };

    /// Adding a language keeps the limits it had before the flip caps (decision
    /// 2026-12-02-multilang-dirty-set): at 10,000 posts in pairs it writes more than a flip
    /// may, and is still allowed on a fresh day; only the day and the caller's cap hold it.
    #[test]
    fn adding_a_language_is_not_held_to_the_flip_caps() {
        let on = rows(&[
            ("site_lang", r#""en""#),
            ("site_languages", r#"["en","vi"]"#),
            ("multilang", r#""by_lang""#),
        ]);
        let built = vec![("en".to_owned(), PAIRS_10K), ("vi".to_owned(), PAIRS_10K)];
        for (key, value) in [
            ("site_languages", r#"["en","vi","fr"]"#),
            ("site_lang", r#""fr""#),
        ] {
            let add = change(&on, key, Some(value));
            assert_eq!((&add.added, add.flips), (&langs(&["fr"]), false), "{key}");
            let limits = SaveLimits::of(&add);
            assert_eq!(limits, SaveLimits::LIST);
            let rows = estimate(&add, &PAIRS_10K, &built, &[]);
            let reads = estimate_reads(&add, &PAIRS_10K, &built, &[]);
            assert!(
                rows > api::MULTILANG_FLIP_MAX_ROWS,
                "{rows}: proves the split"
            );
            assert!(over_save(rows, reads, SaveLimits::FLIP));
            assert!(!over_save(rows, reads, limits), "{rows} {reads}");
            let fresh = DayUsage {
                spent: 0,
                caller: None,
            };
            assert_eq!(over(rows, &fresh, None), None, "the owner on a fresh day");
            assert!(!needs_diff(rows, reads, limits, &fresh, None));
            // The day still holds it.
            let late = DayUsage {
                spent: Plan::Free.limits().d1_daily_rows - rows + 1,
                caller: None,
            };
            assert_eq!(
                over(rows, &late, None).map(|o| o.code),
                Some(ErrorCode::LanguagesOverD1)
            );
        }
        // The old read bound still refuses, with the Free day as the write limit reported.
        assert!(over_save(
            1,
            api::LANGUAGE_CHANGE_MAX_READS + 1,
            SaveLimits::LIST
        ));
        assert!(
            !over_save(i64::MAX, 1, SaveLimits::LIST),
            "no per-save write cap"
        );
        let e = over_save_error(
            "site_languages",
            (1, 1_000_001),
            SaveLimits::LIST,
            Plan::Free,
        );
        assert_eq!(
            e.numbers,
            vec![
                ("estimated_reads", 1_000_001),
                ("limit_reads", 1_000_000),
                ("estimated_rows", 1),
                ("limit_rows", 100_000)
            ]
        );
    }

    /// A flip that would write more than 40% of the Free day is refused with
    /// `settings.languages_over_save`, even when the day has room.
    #[test]
    fn a_flip_over_its_caps_is_refused() {
        let off = rows(&[
            ("site_lang", r#""en""#),
            ("site_languages", r#"["en","fr"]"#),
            ("multilang", r#""off""#),
        ]);
        // On, off and a delete flip; the same mode does not.
        let by_lang = rows(&[
            ("site_languages", r#"["en","fr"]"#),
            ("multilang", r#""by_lang""#),
        ]);
        assert!(change(&by_lang, "multilang", Some(r#""off""#)).flips);
        assert!(change(&by_lang, "multilang", None).flips);
        assert!(!change(&by_lang, "multilang", Some(r#""by_lang""#)).flips);
        let on = change(&off, "multilang", Some(r#""by_lang""#));
        assert!(on.flips);
        let limits = SaveLimits::of(&on);
        assert_eq!(limits, SaveLimits::FLIP);
        assert_eq!(
            (limits.reads, limits.rows),
            (2_000_000, Some(40_000)),
            "40% of the Free day"
        );
        // fr was never built: its build from the reference.
        let built = vec![("en".to_owned(), PAIRS_10K)];
        let rows = estimate(&on, &PAIRS_10K, &built, &[]);
        let reads = estimate_reads(&on, &PAIRS_10K, &built, &[]);
        assert!(rows > 40_000 && reads < 2_000_000, "{rows} {reads}");
        assert!(over_save(rows, reads, limits));
        let fresh = DayUsage {
            spent: 0,
            caller: None,
        };
        assert_eq!(
            over(rows, &fresh, None),
            None,
            "the day alone would allow it"
        );
        let e = over_save_error("multilang", (rows, reads), limits, Plan::Free);
        assert_eq!(e.code.as_str(), "settings.languages_over_save");
        assert_eq!(
            e.numbers,
            vec![
                ("estimated_reads", reads),
                ("limit_reads", 2_000_000),
                ("estimated_rows", rows),
                ("limit_rows", 40_000)
            ]
        );
    }

    #[test]
    fn over_names_the_limit_that_refuses() {
        let usage = |spent, caller| DayUsage { spent, caller };
        // The owner's session: only D1's day.
        assert_eq!(over(100_000, &usage(0, None), None), None);
        let o = over(100_001, &usage(0, None), None).unwrap();
        assert_eq!(
            (o.code, o.limit, o.left),
            (ErrorCode::LanguagesOverD1, 100_000, 100_000)
        );
        let o = over(5_000, &usage(96_000, None), None).unwrap();
        assert_eq!((o.code, o.left), (ErrorCode::LanguagesOverD1, 4_000));
        assert_eq!(over(4_000, &usage(96_000, None), None), None);
        // A token: its own budget too, what it spent today included.
        let o = over(5_001, &usage(20_000, Some(20_000)), Some(25_000)).unwrap();
        assert_eq!(
            (o.code, o.limit, o.left),
            (ErrorCode::LanguagesOverBudget, 25_000, 5_000)
        );
        assert_eq!(
            over(5_000, &usage(20_000, Some(20_000)), Some(25_000)),
            None
        );
        let o = over(1, &usage(30_000, Some(30_000)), Some(25_000)).unwrap();
        assert_eq!(o.left, 0, "never negative");
    }

    #[test]
    fn the_cap_reads_like_the_counter() {
        let d = Plan::Free.limits().write_daily_rows;
        assert_eq!(cap_of(&[], Plan::Free), d);
        assert_eq!(
            cap_of(&[], Plan::Paid),
            Plan::Paid.limits().write_daily_rows
        );
        assert_eq!(
            cap_of(&rows(&[("write_daily_rows", "500")]), Plan::Free),
            500
        );
        assert_eq!(
            cap_of(&rows(&[("write_daily_rows", "\"500\"")]), Plan::Free),
            d
        );
        assert_eq!(cap_of(&rows(&[("write_daily_rows", "-1")]), Plan::Free), d);
        assert_eq!(
            cap_of(&rows(&[("write_daily_rows", " 500")]), Plan::Free),
            d
        );
    }

    /// What the fallback steps of migration 0028 cost, per the measured factors: one row with
    /// three tag rows whose counters have native entries is 21 rows to build (5, 3 x 5, the
    /// mark) and 16 to delete (3, 3 x 4, the mark), as D1 billed them in
    /// tools/worker-test/multilang-switch.test.mjs.
    #[test]
    fn fallback_rows_follow_the_measured_factors() {
        let one = Fallbacks {
            rows: 1,
            in_series: 0,
            tag_rows: 3,
            tags_indexed: 3,
        };
        assert_eq!(one.build_rows(), 21);
        assert_eq!(one.purge_rows(), 16);
        let plain = Fallbacks {
            tags_indexed: 0,
            ..one
        };
        assert!(plain.build_rows() < one.build_rows() && plain.purge_rows() < one.purge_rows());
        assert_eq!(Fallbacks::default().build_rows(), 1, "the mark");
        assert_eq!(Fallbacks::default().purge_rows(), 1, "the mark");
        // Reads: the published posts are walked whatever is missing.
        assert_eq!(Fallbacks::default().build_reads(1_000), 2_000);
        assert!(one.build_reads(1_000) > 2_000);
    }

    /// Turning off builds the main language's fallbacks, always from their count: posts of a
    /// language no longer listed have no counter, yet get a row each, and their walk (the build's
    /// and the slug guard's) is read too. Nothing when the language is marked built, or
    /// when a full thaw makes them; a tracked frozen main language counts without its dirty
    /// groups. Turning on deletes the marked languages', from their counters.
    #[test]
    fn the_fallback_steps_are_in_the_estimate() {
        let on = rows(&[
            ("site_languages", r#"["en","fr"]"#),
            ("multilang", r#""by_lang""#),
        ]);
        let off = change(&on, "multilang", Some(r#""off""#));
        let en = FR;
        let counters = vec![("en".to_owned(), en), ("fr".to_owned(), FR)];
        let (lang, _, skip_dirty) = fallback_target(&off, &counters).unwrap();
        assert_eq!((lang.as_str(), skip_dirty), ("en", false));
        let counted = Fallbacks {
            rows: 300,
            in_series: 100,
            tag_rows: 900,
            tags_indexed: 900,
        };
        let (w, r) = fallback_cost(&off, &en, &counters, Some((counted, en.site_posts)));
        assert_eq!(
            (w, r),
            (counted.build_rows(), counted.build_reads(en.site_posts))
        );
        // Three languages listed minus one: 300 published posts left in a language no longer
        // listed, each its own group. No counter has them; the count does, rows and walk.
        let with_unlisted = Fallbacks {
            rows: counted.rows + 300,
            tag_rows: counted.tag_rows + 600,
            tags_indexed: counted.tags_indexed + 600,
            ..counted
        };
        let walk = en.site_posts + 300;
        let (uw, ur) = fallback_cost(&off, &en, &counters, Some((with_unlisted, walk)));
        assert_eq!(uw, with_unlisted.build_rows());
        assert!(uw > w + 300 * 5, "{uw} vs {w}");
        assert_eq!(
            ur,
            with_unlisted.build_reads(walk) + SLUG_GUARD_READS_PER_POST * 300,
            "the build and the slug guard walk them too"
        );
        // Nothing counted yet: the floor, the walk of the listed posts.
        assert_eq!(
            fallback_cost(&off, &en, &counters, None),
            (1, Fallbacks::default().build_reads(en.site_posts))
        );
        assert!(
            purged(&off, &counters).is_empty(),
            "turning off deletes none"
        );

        let marked = LangCounters {
            fallbacks: Some(counted),
            ..en
        };
        let built = vec![("en".to_owned(), marked)];
        assert_eq!(fallback_target(&off, &built), None, "marked: built already");
        let on_again = change(
            &rows(&[
                ("site_languages", r#"["en","fr"]"#),
                ("multilang", r#""off""#),
            ]),
            "multilang",
            Some(r#""by_lang""#),
        );
        assert_eq!(fallback_target(&on_again, &built), None);
        assert_eq!(purged(&on_again, &built), vec![(marked.listed, counted)]);
        assert_eq!(
            fallback_cost(&on_again, &marked, &built, None),
            (counted.purge_rows(), counted.purge_reads(marked.listed))
        );
        // A frozen language rebuilt whole counts its fallbacks gone in its diff.
        let whole = vec![(
            "fr".to_owned(),
            LangCounters {
                frozen: true,
                ..marked
            },
        )];
        assert!(purged(&on_again, &whole).is_empty());

        // A new main language while off: a tracked frozen one counts without its dirty groups,
        // an untracked one is rebuilt whole with its fallbacks (its diff), so nothing here.
        let off_rows = rows(&[
            ("site_languages", r#"["en","fr"]"#),
            ("multilang", r#""off""#),
        ]);
        let to_fr = change(&off_rows, "site_lang", Some(r#""fr""#));
        let tracked = LangCounters {
            frozen: true,
            tracked: true,
            ..FR
        };
        let (lang, _, skip_dirty) = fallback_target(&to_fr, &[("fr".to_owned(), tracked)]).unwrap();
        assert_eq!((lang.as_str(), skip_dirty), ("fr", true));
        let untracked = LangCounters { frozen: true, ..FR };
        assert_eq!(
            fallback_target(&to_fr, &[("fr".to_owned(), untracked)]),
            None
        );
        // While off a new main language not built yet gets every group, the missing ones as
        // fallbacks: cheaper than as many native rows, dearer than none.
        assert!(add_rows(&FR, 0, true) < add_rows(&FR, FR.listed, true));
        assert_eq!(
            add_rows(&FR, FR.listed, true),
            add_rows(&FR, FR.listed, false)
        );
        assert_eq!(
            add_rows(&FR, 0, false),
            1 + FR.authors + 3 * FR.series + 3 * FR.tags
        );
    }
}
