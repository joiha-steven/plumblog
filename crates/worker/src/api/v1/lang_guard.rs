//! Site-language changes against the day's D1 write budget. A save of `site_lang`,
//! `site_languages` or `multilang` that adds or drops a listed language makes the settings
//! triggers of migration 0019 build or delete that language's listing in the same statement:
//! thousands of rows on a large site. So before the save, a coarse upper bound of the rows it
//! would write is worked out from the post counts (small reads, never the posts), and a change
//! that does not fit what is left of the day is refused with nothing written. The bound is a
//! per-post factor, not an exact count (decision 2026-12-09-language-change-guard).
//! Turning `multilang` off (or changing `site_lang` while off) is also refused while two live
//! posts or pages of different groups share a slug, in any language, or a live post has a
//! router-owned one (off serves every version at `/<slug>` or `/<lang>/<slug>`).

use plumblog_model::plan::Plan;
use plumblog_model::{Error, ErrorCode, Result, api};
use plumblog_store::LogStore;
use plumblog_syslog::EventKind;

use super::{DAY_MS, Principal, caller_key, daily_rows_setting, day_exempt};
use crate::api::Ctx;
use crate::d1::{DayUsage, LangCounters};
use crate::pages::reader_db::{MULTILANG_KEY, SITE_LANG_KEY, SITE_LANGUAGES_KEY, parse_settings};
use crate::pages::routes::RESERVED;
use plumblog_model::api::Multilang;

/// Rows written per post when a language's listing is built, above what D1 billed (measured
/// in docs/decisions/2026-12-09-language-change-guard.md): a listing row and its index entries
/// (5), its series row (2), a counter row, plus 3 per tag row (the row and its two index
/// entries). `t` is the tags per listing row of the site, never below 1.
const fn add_rows_per_post(t: i64) -> i64 {
    8 + 3 * t
}

/// Rows written per listing row when a language is dropped: the row, its tag rows and the
/// counters, billed once each (measured: 4 per post at 3 tags).
const fn drop_rows_per_post(t: i64) -> i64 {
    2 + t
}

/// Rows written per group when fallback rows are built or deleted (multilang off or on): the
/// listing row and its counters (5), and per tag row its entries and the tag counter it moves
/// (6). Measured 60,707 rows for 2,900 groups at 3 tags (20.9 each).
const fn fallback_rows_per_post(t: i64) -> i64 {
    5 + 6 * t
}

/// The share of the plan's D1 day a language change may be sized against: the bound is the
/// most it could write, but the rest of the day (sign-ins, comments, edits, the system log) has
/// to fit too, so a tenth of it stays out of reach.
pub const DAY_ALLOWANCE_PCT: i64 = 90;

/// Rows every change writes besides its posts: the settings row, the run marks, rounding.
const SLACK_ROWS: i64 = 100;

/// Tags per listing row assumed when a site has no listing yet.
const DEFAULT_TAGS_PER_POST: i64 = 3;

/// Tags per listing row of `c`, rounded up, at least 1.
fn tags_per_post(c: &LangCounters) -> i64 {
    if c.listed > 0 {
        ((c.tag_rows + c.listed - 1) / c.listed).max(1)
    } else {
        DEFAULT_TAGS_PER_POST
    }
}

/// What a change does to the listed languages.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// multilang is off after the save: a removed language is frozen (kept, 0 rows), not
    /// dropped (migration 0021).
    pub freezes: bool,
    /// The save changes `multilang` (on or off).
    pub flips: bool,
    /// multilang before the save.
    pub was: Multilang,
    /// The main language after the save (`site_lang`): while off, every group without a post
    /// in it gets a fallback row.
    pub main: String,
}

/// An upper bound of the D1 rows `ch` writes. By `by_lang` an added language builds a row per
/// post of its own (since migration 0028) and a dropped one deletes its own rows. A frozen
/// language listed again is made right from the groups changed while off (`listing_dirty`;
/// all its rows when that set is not trusted). Turning multilang on or off, or a new main
/// language while off, builds or deletes a fallback row per group. `reference` is the default
/// language's counters (its tags and series scale the rest, and it carries the site-wide post
/// counts), `counters` those of the languages involved.
#[must_use]
pub fn rows_bound(
    ch: &Change,
    reference: &LangCounters,
    counters: &[(String, LangCounters)],
) -> i64 {
    // The added language's own tags per post (its tag links over its posts) when it has posts
    // not built yet, else the default language's: the higher of the two.
    let t_new = if reference.unbuilt_posts > 0 {
        (reference.unbuilt_tag_links + reference.unbuilt_posts - 1) / reference.unbuilt_posts
    } else {
        0
    };
    let t = tags_per_post(reference).max(t_new);
    let k_add = add_rows_per_post(t);
    let of = |l: &String| counters.iter().find(|(c, _)| c == l).map(|(_, c)| c);
    let langs = i64::try_from(ch.added.len()).unwrap_or(i64::MAX).max(1);
    let mut rows = SLACK_ROWS
        .saturating_add(
            langs.saturating_mul(reference.authors + 3 * (reference.series + reference.tags)),
        )
        .saturating_add(reference.unbuilt_posts.saturating_mul(k_add));
    for c in ch.added.iter().filter_map(of).filter(|c| c.built) {
        let groups = if c.tracked { c.dirty_groups } else { c.listed };
        rows = rows.saturating_add(groups.saturating_mul(k_add));
    }
    if ch.freezes || ch.flips || ch.was == Multilang::Off {
        // Only a group with no post in the main language gets a fallback row: those whose
        // posts are all in other languages, at most the posts outside the main one.
        // The main language after the save: a new one has its own posts only if it was counted.
        let main_own = counters
            .iter()
            .find(|(l, _)| *l == ch.main)
            .map_or(0, |(_, c)| c.own_posts);
        let others = (reference.site_posts - main_own).max(0);
        rows = rows.saturating_add(others.saturating_mul(fallback_rows_per_post(t)));
    }
    if !ch.freezes {
        for c in ch.removed.iter().filter_map(of) {
            rows = rows.saturating_add(
                c.listed
                    .saturating_mul(drop_rows_per_post(tags_per_post(c))),
            );
        }
    }
    rows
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
        was,
        main: after_settings.lang,
    }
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

/// Which limit `rows` passes, if any: the plan's D1 day (less [`DAY_ALLOWANCE_PCT`]) minus the rows the counters saw today
/// (every caller), then the caller's own budget (`cap`; `None` for the owner's session).
#[must_use]
pub fn over_on(plan: Plan, rows: i64, usage: &DayUsage, cap: Option<i64>) -> Option<Over> {
    let day = plan.limits().d1_daily_rows;
    let allowance = day * DAY_ALLOWANCE_PCT / 100;
    let d1_left = (allowance - usage.spent).max(0);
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
/// rebuild could write more rows than the day has left ([`rows_bound`]), before any write.
/// Costs 1 read for any `site_lang`/`site_languages` save and 2 more when the listed languages
/// change; an allowed change by a day-capped caller also reserves its bound in one atomic
/// update, traded for its real rows after the request (`settle_writes`).
///
/// # Errors
///
/// `LanguagesOverD1` or `LanguagesOverBudget` (with `estimated_rows`, `limit_rows`,
/// `left_rows`, and `resets_at` when waiting helps); a storage error of the reads.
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
    // A flip with the same language list still builds or deletes the main language's fallback
    // rows for posts in other languages.
    if ch.added.is_empty() && ch.removed.is_empty() && !ch.flips {
        return Ok(());
    }
    let (counters, reference, r) = read_counters(ctx, &ch, &parse_settings(&langs).lang).await?;
    read += r;
    let caller = caller_key(p)?;
    let day = ctx.now.div_euclid(DAY_MS);
    let (usage, r) = ctx.store.day_usage(&caller, day).await?;
    read += r;
    let plan = ctx.plan().await;
    let cap = (!day_exempt(p)).then(|| cap_of(&stored, plan));
    let rows = rows_bound(&ch, &reference, &counters);
    let summary = format!(
        "added={:?} removed={:?} counters={counters:?} reference={reference:?} estimated_rows={rows} spent_today={} caller_today={:?} cap={cap:?} rows_read={read}",
        ch.added, ch.removed, usage.spent, usage.caller
    );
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
    // Tomorrow helps only when the change fits in a whole day's allowance.
    if rows
        <= o.limit
            .min(plan.limits().d1_daily_rows * DAY_ALLOWANCE_PCT / 100)
    {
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
    let limit = match o.code {
        ErrorCode::LanguagesOverD1 => "d1_free_daily_rows",
        _ => api::WRITE_DAILY_ROWS_SETTING,
    };
    ctx.syslog(
        p.event(ctx, EventKind::LimitRefused)
            .error(o.code)
            .field("limit", limit)
            .field("estimated_rows", &rows.to_string())
            .field("limit_rows", &o.limit.to_string())
            .field("left_rows", &o.left.to_string())
            .field("added", &ch.added.join(","))
            .field("removed", &ch.removed.join(",")),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default language's counters for `n` published posts with `tags` tags each, listed
    /// in the main language only; `unbuilt` posts wait in a language being added.
    fn site(n: i64, tags: i64, unbuilt: i64) -> LangCounters {
        LangCounters {
            built: true,
            listed: n,
            tag_rows: n * tags,
            authors: 1,
            series: 1,
            tags: 50,
            site_posts: n + unbuilt,
            own_posts: n,
            unbuilt_posts: unbuilt,
            unbuilt_tag_links: unbuilt * tags,
            ..LangCounters::default()
        }
    }

    fn adding(lang: &str) -> Change {
        Change {
            added: vec![lang.into()],
            removed: vec![],
            freezes: false,
            flips: false,
            was: Multilang::ByLang,
            main: "en".into(),
        }
    }

    /// Rows D1 billed on a copy of the demo shape (docs/decisions/2026-12-09-language-change-
    /// guard.md): a language of `own` posts at 3 tags each, added and dropped. The bound must
    /// sit above them at every size, so the guard never lets through a change that writes more
    /// than it says.
    #[test]
    fn the_bound_is_above_what_d1_billed() {
        for (site_posts, own, billed_add, billed_drop) in [
            (2_000, 1_000, 14_583, 3_975),
            (8_500, 4_250, 61_469, 16_715),
            (15_000, 6_000, 86_717, 23_575),
        ] {
            let reference = site(site_posts - own, 3, own);
            let add = rows_bound(&adding("fr"), &reference, &[]);
            assert!(
                add > billed_add,
                "add at {site_posts}: bound {add} <= billed {billed_add}"
            );
            let fr = LangCounters {
                listed: own,
                tag_rows: own * 3,
                ..site(own, 3, 0)
            };
            let drop = Change {
                added: vec![],
                removed: vec!["fr".into()],
                ..adding("fr")
            };
            let bound = rows_bound(&drop, &reference, &[("fr".into(), fr)]);
            assert!(
                bound > billed_drop,
                "drop at {site_posts}: bound {bound} <= billed {billed_drop}"
            );
        }
    }

    /// More tags per post cost more (22,263 rows billed for 1,000 posts at 6 tags): the bound
    /// follows the site's own tags per post.
    #[test]
    fn the_bound_grows_with_tags_per_post() {
        let six = rows_bound(&adding("fr"), &site(1_000, 6, 1_000), &[]);
        assert!(six > 22_263, "{six}");
        assert!(six > rows_bound(&adding("fr"), &site(1_000, 3, 1_000), &[]));
    }

    /// No change can pass the Free plan's 100,000 rows: at 15,000 posts in the language being
    /// added, an empty day still refuses it, and so does a far smaller change on a spent day.
    #[test]
    fn a_change_over_the_day_is_refused_on_an_empty_day() {
        let day = |spent| DayUsage {
            spent,
            caller: Some(0),
        };
        for (own, spent, refused) in [
            (2_000, 0, false),
            (4_250, 0, false),
            (15_000, 0, true),
            (2_000, 90_000, true),
        ] {
            let rows = rows_bound(&adding("fr"), &site(1_000, 3, own), &[]);
            let o = over_on(Plan::Free, rows, &day(spent), None);
            assert_eq!(
                o.is_some(),
                refused,
                "{own} posts, {spent} spent: {rows} rows, {o:?}"
            );
        }
        let rows = rows_bound(&adding("fr"), &site(1_000, 3, 15_000), &[]);
        let o = over_on(Plan::Free, rows, &day(0), None).unwrap();
        assert_eq!((o.code, o.limit), (ErrorCode::LanguagesOverD1, 100_000));
        assert!(
            rows > o.limit,
            "no tomorrow helps: the change is over a whole day"
        );
    }

    #[test]
    fn a_callers_own_budget_is_held_after_the_day() {
        let usage = DayUsage {
            spent: 0,
            caller: Some(24_000),
        };
        let o = over_on(Plan::Free, 5_000, &usage, Some(25_000)).unwrap();
        assert_eq!(
            (o.code, o.limit, o.left),
            (ErrorCode::LanguagesOverBudget, 25_000, 1_000)
        );
        assert_eq!(
            over_on(Plan::Free, 5_000, &usage, None),
            None,
            "the owner's session has no cap"
        );
    }

    /// Freezing a language (multilang off) writes marks and the main language's fallbacks, not
    /// the frozen language's listing; a frozen language listed again is made right from the
    /// dirty groups only when the set is trusted.
    #[test]
    fn flips_count_fallbacks_and_the_dirty_set() {
        let off = Change {
            added: vec![],
            removed: vec!["fr".into()],
            freezes: true,
            flips: true,
            was: Multilang::ByLang,
            main: "en".into(),
        };
        // 1,000 posts in the main language and 1,000 more in fr.
        let reference = LangCounters {
            site_posts: 2_000,
            ..site(1_000, 3, 0)
        };
        let fr = LangCounters {
            listed: 1_000,
            tag_rows: 3_000,
            ..site(1_000, 3, 0)
        };
        let frozen = rows_bound(
            &off,
            &reference,
            &[("en".into(), reference), ("fr".into(), fr)],
        );
        assert!(frozen < 50_000, "no listing rows are dropped: {frozen}");
        let on = Change {
            added: vec!["fr".into()],
            removed: vec![],
            freezes: false,
            flips: true,
            was: Multilang::Off,
            main: "en".into(),
        };
        let tracked = LangCounters {
            built: true,
            tracked: true,
            dirty_groups: 10,
            ..fr
        };
        let untracked = LangCounters {
            tracked: false,
            ..tracked
        };
        let a = rows_bound(&on, &reference, &[("fr".into(), tracked)]);
        let b = rows_bound(&on, &reference, &[("fr".into(), untracked)]);
        assert!(
            b - a > 15_000,
            "the whole language {b} against 10 groups {a}"
        );
    }

    /// Posts in a language no longer listed still get a fallback row when multilang goes off
    /// (and lose it when it goes on): 8,000 left over from an earlier drop, 1,000 in en.
    #[test]
    fn posts_in_unlisted_languages_are_counted_by_a_flip() {
        let reference = LangCounters {
            site_posts: 9_000,
            ..site(1_000, 3, 0)
        };
        let off = Change {
            added: vec![],
            removed: vec![],
            freezes: true,
            flips: true,
            was: Multilang::ByLang,
            main: "en".into(),
        };
        let on = Change {
            added: vec![],
            removed: vec![],
            freezes: false,
            flips: true,
            was: Multilang::Off,
            main: "en".into(),
        };
        for ch in [off, on] {
            let rows = rows_bound(&ch, &reference, &[("en".into(), reference)]);
            assert!(rows > 80_000, "8,000 other posts at 23 rows each: {rows}");
        }
        // Nothing outside the main language, nothing to build: a single-language site flips freely.
        let alone = site(9_000, 3, 0);
        let on = Change {
            added: vec![],
            removed: vec![],
            freezes: false,
            flips: true,
            was: Multilang::Off,
            main: "en".into(),
        };
        assert!(rows_bound(&on, &alone, &[("en".into(), alone)]) < 1_000);
    }

    /// The added language's own tags per post count: 4,000 fr posts at 6 tags (about 89,000 rows
    /// billed) against a main language at 3.
    #[test]
    fn the_added_languages_tags_per_post_count() {
        let reference = LangCounters {
            unbuilt_posts: 4_000,
            unbuilt_tag_links: 24_000,
            ..site(1_000, 3, 4_000)
        };
        let rows = rows_bound(&adding("fr"), &reference, &[]);
        assert!(rows > 4_000 * 22, "{rows}");
        let like_main = LangCounters {
            unbuilt_tag_links: 12_000,
            ..reference
        };
        assert!(rows > rows_bound(&adding("fr"), &like_main, &[]) + 30_000);
    }

    /// A tenth of the Free day stays out of reach: a change that fits the day but not its 90%
    /// is refused, with no reset time to wait for.
    #[test]
    fn a_tenth_of_the_day_is_kept_back() {
        let usage = DayUsage {
            spent: 0,
            caller: Some(0),
        };
        assert_eq!(over_on(Plan::Free, 90_000, &usage, None), None);
        let o = over_on(Plan::Free, 90_001, &usage, None).unwrap();
        assert_eq!(
            (o.code, o.limit, o.left),
            (ErrorCode::LanguagesOverD1, 100_000, 90_000)
        );
    }
}
