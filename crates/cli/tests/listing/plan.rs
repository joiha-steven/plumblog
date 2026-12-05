//! Migration 0019's statements under `EXPLAIN QUERY PLAN`, on real SQLite with every migration
//! applied and no ANALYZE (D1 has none): every group lookup of `posts` seeks
//! `posts_group_lang`, and no correlated subquery scans. Without the index named, the planner
//! takes `posts_by_date (status, kind)` for a group's posts and reads every published post once
//! per group and language: 19.5 s for the migration at 8,572 posts (D1 stops at 30 s).
//! Trigger bodies are planned as plain statements, `NEW.x` and `OLD.x` bound as parameters.
//! The heal's own SQL (`crates/cli/src/listing.rs`) has the same checks in its unit tests.

use super::rule::{db_until, migration_sql};
use rusqlite::{Connection, params_from_iter, types::Value};

/// The statements of `sql`, comments dropped, each with its `;`; a `CREATE TRIGGER` is one
/// statement up to its `END;`. Enough for the migrations (no `;` inside a string there).
pub fn statements(sql: &str) -> Vec<String> {
    let (mut out, mut cur, mut in_str) = (Vec::new(), String::new(), false);
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        if in_str {
            in_str = c != '\'';
            cur.push(c);
        } else if c == '-' && chars.peek() == Some(&'-') {
            for c in chars.by_ref() {
                if c == '\n' {
                    cur.push(c);
                    break;
                }
            }
        } else if c == ';' {
            cur.push(c);
            let trimmed = cur.trim();
            let trigger = trimmed.to_ascii_uppercase().starts_with("CREATE TRIGGER");
            let body_end = trimmed.trim_end_matches(';').trim_end();
            if !trigger || body_end.rsplit(char::is_whitespace).next() == Some("END") {
                out.push(trimmed.to_owned());
                cur.clear();
            }
        } else {
            in_str = c == '\'';
            cur.push(c);
        }
    }
    assert!(cur.trim().is_empty(), "unterminated: {cur}");
    out
}

/// `NEW.x` and `OLD.x` as `?`, so a trigger's statement plans on its own.
fn unbind(sql: &str) -> String {
    let mut out = String::new();
    let mut rest = sql;
    while let Some(i) = rest.find(['N', 'O']) {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        let word = ["NEW.", "OLD."].into_iter().find(|w| tail.starts_with(w));
        let boundary = !head.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        if let (Some(w), true) = (word, boundary) {
            let col = tail[w.len()..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .map_or(tail.len(), |e| w.len() + e);
            out.push('?');
            rest = &tail[col..];
        } else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// One plan line: its `detail`, and whether it sits under a correlated subquery (run once per
/// outer row, so a scan there is a scan per row).
struct Line {
    detail: String,
    correlated: bool,
}

fn plan(c: &Connection, sql: &str) -> Vec<Line> {
    let n = sql.matches('?').count();
    let mut st = c
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap_or_else(|e| panic!("{e}: {sql}"));
    let rows: Vec<(i64, i64, String)> = st
        .query_map(
            params_from_iter(std::iter::repeat_n(Value::Integer(1), n)),
            |r| Ok((r.get(0)?, r.get(1)?, r.get(3)?)),
        )
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut correlated: Vec<i64> = Vec::new();
    rows.into_iter()
        .map(|(id, parent, detail)| {
            let under = correlated.contains(&parent);
            if under || detail.starts_with("CORRELATED") {
                correlated.push(id);
            }
            Line {
                correlated: under,
                detail,
            }
        })
        .collect()
}

/// The statements of 0019 and 0021 to plan, named: each trigger body's statements (0021
/// recreates the settings triggers under the same names), then 0019's backfill and 0021's
/// default (`0021 #n`; its DROPs are not planned).
fn migration_statements() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for file in [
        "0019_listing.sql",
        "0021_multilang.sql",
        "0022_multilang_dirty.sql",
        "0028_listing_no_fallback.sql",
    ] {
        let mut n = 0;
        for s in statements(&migration_sql(file)) {
            let upper = s.to_ascii_uppercase();
            if upper.starts_with("CREATE TRIGGER") {
                let name = s.split_whitespace().nth(5).unwrap().to_owned();
                let body = &s[upper.find("BEGIN").unwrap() + 5..upper.rfind("END").unwrap()];
                // 0021 recreates some under the same names: its own are `0021 <name> #n`.
                let prefix = if file.starts_with("0019") {
                    String::new()
                } else {
                    format!("{} ", &file[..4])
                };
                for (i, one) in statements(body).into_iter().enumerate() {
                    out.push((format!("{prefix}{name} #{}", i + 1), unbind(&one)));
                }
            } else if !upper.starts_with("CREATE") && !upper.starts_with("DROP") {
                n += 1;
                let name = if file.starts_with("0019") {
                    format!("backfill #{n}")
                } else {
                    format!("{} #{n}", &file[..4])
                };
                out.push((name, s));
            }
        }
    }
    out
}

fn db() -> Connection {
    let c = db_until(None);
    super::rule::base(&c);
    c
}

/// Reads that `check` would refuse, allowed by name, with why. Each is one per new language or
/// one row per probe, never a range per row of a table.
const SETTINGS_5: &[&str] = &[
    "listing_langs_insert #5",
    "listing_langs_update #5",
    "listing_langs_delete #5",
    "0021 listing_langs_insert #9",
    "0021 listing_langs_update #9",
    "0021 listing_langs_delete #9",
    "0022 listing_langs_insert #15",
    "0022 listing_langs_update #15",
    "0022 listing_langs_delete #15",
    "0028 listing_langs_insert #15",
    "0028 listing_langs_update #15",
    "0028 listing_langs_delete #15",
];
/// 0021's counter reset of a language listed again (0022's for one rebuilt whole): the
/// backfill's reset (`backfill #8`).
const SETTINGS_10: &[&str] = &[
    "0021 listing_langs_insert #10",
    "0021 listing_langs_update #10",
    "0021 listing_langs_delete #10",
    "0022 listing_langs_insert #16",
    "0022 listing_langs_update #16",
    "0022 listing_langs_delete #16",
    "0028 listing_langs_insert #16",
    "0028 listing_langs_update #16",
    "0028 listing_langs_delete #16",
];
const HOME_COUNT: &str =
    "the new language's home count and native sum: once per language added, over its own rows";
const EXEMPT: [(&[&str], &str, &str); 6] = [
    (
        SETTINGS_5,
        "SEARCH listing USING COVERING INDEX listing_author (lang=?)",
        HOME_COUNT,
    ),
    (
        SETTINGS_5,
        "SEARCH listing USING INDEX listing_author (lang=?)",
        HOME_COUNT,
    ),
    (
        &["backfill #8", "heal counters #4"],
        "SEARCH l USING COVERING INDEX listing_home (lang=?)",
        "the reset's 'home' probe is an EXISTS: it stops at the language's first row",
    ),
    (
        &["backfill #8", "heal counters #4"],
        "SCAN listing_counts",
        "the counter reset visits every counter once; its probes are EXISTS (one row each)",
    ),
    (
        SETTINGS_10,
        "SEARCH l USING COVERING INDEX listing_home (lang=?)",
        "the reset's 'home' probe is an EXISTS: it stops at the language's first row",
    ),
    (
        &["heal counters read #1"],
        "SCAN listing_counts",
        "the heal's counter check and reset visit every counter once, like the backfill",
    ),
];

/// A correlated read that seeks one low-selectivity key (a language, a kind) and so reads a
/// whole range per outer row. A group (`translation_group`) holds a post per language at
/// most, so it does not count.
fn one_key_range(d: &str) -> bool {
    let Some(i) = d.find(" (") else { return false };
    let keys = &d[i + 2..d.len() - 1];
    // `settings` by its primary key is one row (the `multilang` test of migration 0028).
    d.starts_with("SEARCH")
        && !d.contains("INTEGER PRIMARY KEY")
        && d != "SEARCH settings USING PRIMARY KEY (key=?)"
        && !keys.contains(" AND ")
        && keys != "translation_group=?"
}

/// The scans a plan may hold. Bare `SCAN x` (a whole table) only of the site's language list,
/// subqueries, `json_each` and, at the top level, `listing_counts` (the counters, a few rows per
/// taxon and language). A full index scan only in the backfill (it sets every row once), and
/// under a correlated subquery no scan at all: that runs once per outer row. A `posts` group
/// lookup (alias `o`) always seeks `posts_group_lang`.
fn check(name: &str, sql: &str, lines: &[Line]) {
    let all = lines
        .iter()
        .map(|l| format!("{}{}", if l.correlated { "  " } else { "" }, l.detail))
        .collect::<Vec<_>>()
        .join("\n");
    // The language list and 0021's frozen languages: a row per language at most; 0022's set of
    // changed groups, read once by the statements that rebuild from it.
    let mut views: Vec<String> = vec![
        "listing_langs".into(),
        "listing_frozen".into(),
        "listing_frozen_since".into(),
        "listing_dirty".into(),
        "listing_fallbacks".into(),
    ];
    let mut rest = sql;
    while let Some(i) = rest.find("listing_langs ") {
        rest = &rest[i + "listing_langs ".len()..];
        if let Some(alias) = rest.split_whitespace().next() {
            views.push(alias.to_owned());
        }
    }
    // The heal's counters recount whole tables once, as the backfill does.
    let backfill = name.starts_with("backfill") || name.starts_with("heal counters");
    // The heal read's own CTEs, each one batch of groups, materialised once; the frozen
    // diff's, each one language, likewise.
    let ctes: &[&str] = if name.starts_with("heal read") {
        &["k", "b", "w", "s", "wt", "st"]
    } else if name == "frozen diff" {
        &["w", "wt", "r", "t", "g", "gt"]
    } else if name == "dirty diff" {
        &["d", "w", "wt", "r", "t", "g", "gt"]
    } else {
        &[]
    };
    for l in lines {
        let d = l.detail.as_str();
        if d.starts_with("SEARCH o ") || d.starts_with("SCAN o") {
            assert!(
                d.contains("posts_group_lang"),
                "{name}: group lookup {d:?}:\n{all}"
            );
        }
        let exempt = EXEMPT.iter().any(|(n, e, _)| n.contains(&name) && *e == d);
        if l.correlated && !exempt {
            assert!(
                !one_key_range(d),
                "{name}: a range per outer row {d:?}:\n{all}"
            );
        }
        let Some(what) = d.strip_prefix("SCAN ") else {
            continue;
        };
        let harmless = what == "CONSTANT ROW"
            || what.starts_with("(subquery-")
            || what.contains("VIRTUAL TABLE")
            || what == "gs"
            || ctes.contains(&what);
        if harmless {
            continue;
        }
        assert!(!l.correlated, "{name}: scan per outer row {d:?}:\n{all}");
        if what.contains(" USING ") {
            assert!(backfill, "{name}: full index scan {d:?}:\n{all}");
        } else {
            assert!(
                views.iter().any(|v| v == what) || exempt,
                "{name}: full table scan {d:?}:\n{all}"
            );
        }
    }
}

fn planned() -> Vec<(String, String, Vec<Line>)> {
    let c = db();
    migration_statements()
        .into_iter()
        .map(|(name, sql)| {
            let lines = plan(&c, &sql);
            (name, sql, lines)
        })
        .collect()
}

fn has(lines: &[Line], want: &str) -> bool {
    lines.iter().any(|l| l.detail == want)
}

const GROUP: &str = "SEARCH o USING INDEX posts_group_lang (translation_group=?)";
const GROUP_LANG: &str = "SEARCH o USING INDEX posts_group_lang (translation_group=? AND lang=?)";

/// Every trigger statement: no scan of `posts`, `listing` or `tag_listing`; a representative
/// is chosen with two seeks of `posts_group_lang` (the group's post in the language, else its
/// smallest listed id), and "has the group a listed post" is one more.
#[test]
fn triggers_seek_the_group_never_scan() {
    let all = planned();
    let mut fallbacks = 0;
    for (name, sql, lines) in &all {
        check(name, sql, lines);
        if sql.contains("MIN(o.id)") {
            fallbacks += 1;
            assert!(has(lines, GROUP), "{name}: fallback");
            assert!(has(lines, GROUP_LANG), "{name}: post in the language");
        }
        if sql.contains("SELECT 1 FROM posts o") {
            assert!(has(lines, GROUP), "{name}: listed post left");
        }
    }
    // 0019: three posts triggers, three settings triggers, the backfill; 0021: two posts
    // triggers and three settings triggers; 0022: three settings triggers, twice (whole, and
    // from the dirty set); 0028: three posts triggers, three settings triggers three times
    // (whole, dirty set, a language's missing fallbacks).
    assert_eq!(fallbacks, 30);
}

/// A language added or removed (the settings triggers): the groups are one read of the
/// published posts, each group's representative two seeks; the recount reads only the new
/// language's rows.
#[test]
fn settings_rebuild_reads_each_group_once() {
    for (name, _, lines) in planned() {
        let m21 = name.starts_with("0021 listing_langs_");
        // 0028 keeps 0022's statements in place and adds its own after them.
        let m22 =
            name.starts_with("0022 listing_langs_") || name.starts_with("0028 listing_langs_");
        if !name.starts_with("listing_langs_") && !m21 && !m22 {
            continue;
        }
        let (build, recount) = if m22 {
            ("#8", "#15")
        } else if m21 {
            ("#6", "#9")
        } else {
            ("#4", "#5")
        };
        if name.ends_with(build) {
            for want in [
                "SEARCH posts USING INDEX posts_by_date (status=? AND kind=?)",
                "SEARCH p USING INTEGER PRIMARY KEY (rowid=?)",
                GROUP,
                GROUP_LANG,
            ] {
                assert!(has(&lines, want), "{name}: {want}");
            }
        }
        if name.ends_with("#3") {
            // The dropped language's counters: a seek of the primary key per kind.
            let want = "SEARCH listing_counts USING PRIMARY KEY (kind=? AND lang=?)";
            assert!(has(&lines, want), "{name}: {want}");
        }
        if name.ends_with(recount) {
            for want in [
                "SEARCH listing USING INDEX listing_author (lang=?)",
                "SEARCH listing USING INDEX listing_series (lang=? AND series_id>?)",
                "SEARCH tag_listing USING INDEX tag_listing_page (lang=?)",
            ] {
                assert!(has(&lines, want), "{name}: {want}");
            }
        }
    }
}

/// The backfill reads each row once: whole tables in index order, a seek per row, and the
/// counters left over probe the one index of their kind (the OR of kinds read a language of
/// `listing` per tag counter: 5.9 s at 15,000 posts).
#[test]
fn backfill_seeks_per_row() {
    let all = planned();
    let get = |n: &str| &all.iter().find(|(name, ..)| name == n).unwrap().2;
    assert!(has(
        get("backfill #1"),
        "SCAN listing USING INDEX listing_author"
    ));
    assert!(has(get("backfill #2"), GROUP));
    for want in [
        "SEARCH l USING COVERING INDEX listing_home (lang=?)",
        "SEARCH l USING COVERING INDEX listing_author (lang=? AND author_id=?)",
        "SEARCH l USING COVERING INDEX listing_series (lang=? AND series_id=?)",
        "SEARCH t USING COVERING INDEX tag_listing_page (lang=? AND tag_id=?)",
    ] {
        assert!(has(get("backfill #8"), want), "backfill #8: {want}");
    }
    assert_eq!(
        all.iter()
            .filter(|(n, ..)| n.starts_with("backfill"))
            .count(),
        8,
        "a backfill statement was added or removed: plan it here"
    );
}

/// The heal's statements (`crates/cli/src/listing.rs`, run by `blog` on every deploy) under
/// the same check: the same group seeks, no range or scan per outer row. Its counter
/// statements recount whole tables once, like the backfill.
#[test]
fn heal_statements_pass_the_same_check() {
    let c = db();
    let mut n = 0;
    for (what, sql) in plumblog_cli::listing::plan_statements() {
        for (i, one) in statements(&format!("{sql};")).into_iter().enumerate() {
            let name = format!("{what} #{}", i + 1);
            let lines = plan(&c, &one);
            check(&name, &one, &lines);
            n += 1;
        }
    }
    assert_eq!(n, 12, "a heal statement was added or removed: plan it here");
}

/// 0021's default for an existing site: the old language list and four seeks of
/// `posts_listing` (smallest and largest language of published posts and pages), no scan of
/// `posts` and no sort.
#[test]
fn multilang_default_seeks_four_times() {
    let all = planned();
    let defaults: Vec<_> = all
        .iter()
        .filter(|(n, ..)| n.starts_with("0021 #"))
        .collect();
    assert_eq!(
        defaults.len(),
        1,
        "0021 has one statement besides its schema"
    );
    let (name, sql, lines) = defaults[0];
    check(name, sql, lines);
    let seeks = lines
        .iter()
        .filter(|l| {
            l.detail == "SEARCH posts USING COVERING INDEX posts_listing (status=? AND kind=?)"
        })
        .count();
    let detail = lines
        .iter()
        .map(|l| l.detail.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(seeks, 4, "{detail}");
    // SQLite 3.54 runs the view's UNION as a merge with a sort on each side; those sorts are of
    // the few configured language codes, not of posts, so only sorts outside the view count.
    let outside_view = match (
        detail.find("CO-ROUTINE listing_langs"),
        detail.find("SCAN listing_langs"),
    ) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &detail[..a], &detail[b..]),
        _ => detail.clone(),
    };
    assert!(
        !outside_view.contains("TEMP B-TREE FOR ORDER BY"),
        "{detail}"
    );
    assert!(!detail.contains("SCAN posts"), "{detail}");
}

/// The budget guard's read of a frozen language's diff (`crates/worker/src/d1/frozen_diff.rs`,
/// one per language turning on) under the same check: the published posts once, each group by
/// seeks of `posts_group_lang`, each row by its key; no scan or range per outer row.
#[test]
fn frozen_diff_read_passes_the_same_check() {
    let c = db();
    let sql = super::frozen_diff::DIFF_SQL
        .replace("?1", "?")
        .replace("?2", "?");
    let lines = plan(&c, &sql);
    check("frozen diff", &sql, &lines);
    for want in [
        "SEARCH posts USING INDEX posts_by_date (status=? AND kind=?)",
        GROUP,
        GROUP_LANG,
        "SEARCH s USING PRIMARY KEY (grp=? AND lang=?) LEFT-JOIN",
        "SEARCH s USING PRIMARY KEY (grp=? AND lang=? AND tag_id=?) LEFT-JOIN",
        "SEARCH wt USING AUTOMATIC COVERING INDEX (grp=? AND tag_id=?)",
    ] {
        assert!(has(&lines, want), "frozen diff: {want}");
    }
}

const DIRTY_GROUPS: &str = "SEARCH listing_dirty USING INTEGER PRIMARY KEY (rowid>?)";

/// 0022's rebuild of a frozen language from the dirty set: each statement walks the set's
/// groups and seeks each group's rows by primary key (group, language), never a language's
/// range, so it reads in proportion to the groups changed while off.
#[test]
fn dirty_rebuild_reads_only_the_dirty_groups() {
    let all = planned();
    let mut n = 0;
    for (name, sql, lines) in &all {
        if !(name.starts_with("0022 listing_langs_") || name.starts_with("0028 listing_langs_"))
            || !sql.contains("FROM listing_dirty WHERE grp > 0")
        {
            continue;
        }
        n += 1;
        let detail = lines
            .iter()
            .map(|l| l.detail.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(has(lines, DIRTY_GROUPS), "{name}: the set\n{detail}");
        for l in lines {
            let d = l.detail.as_str();
            for t in [
                "listing ",
                "l ",
                "tag_listing ",
                "s ",
                "posts ",
                "p ",
                "pt ",
            ] {
                if let Some(rest) = d.strip_prefix("SEARCH ").and_then(|r| r.strip_prefix(t)) {
                    assert!(
                        rest.contains("PRIMARY KEY (grp=? AND lang=?")
                            || rest.contains("PRIMARY KEY (post_id=?")
                            || rest.contains("INTEGER PRIMARY KEY (rowid=?)")
                            || (t == "s " && rest == "USING PRIMARY KEY (lang=?)"),
                        "{name}: {d:?} is not a seek by group\n{detail}"
                    );
                }
            }
            assert!(
                !d.starts_with("SCAN listing") || d == "SCAN listing_langs",
                "{name}: {d:?}\n{detail}"
            );
        }
    }
    // Four statements in each of the three settings triggers, of 0022 and of 0028.
    assert_eq!(n, 24);
}

/// 0022's capture triggers: the frozen gate reads `listing_frozen` (empty on a `by_lang` site),
/// then one insert into the set, after at most a seek of the post by id.
#[test]
fn dirty_capture_writes_one_row_after_a_seek() {
    let all = planned();
    let mut n = 0;
    for (name, sql, lines) in &all {
        if !name.starts_with("0022 listing_dirty_") {
            continue;
        }
        n += 1;
        check(name, sql, lines);
        assert!(
            sql.starts_with("INSERT INTO listing_dirty (grp)"),
            "{name}: {sql}"
        );
        for l in lines {
            assert!(
                l.detail == "SCAN CONSTANT ROW"
                    || l.detail == "SEARCH posts USING INTEGER PRIMARY KEY (rowid=?)",
                "{name}: {}",
                l.detail
            );
        }
    }
    assert_eq!(
        n, 7,
        "a capture statement was added or removed: plan it here"
    );
}

/// The budget guard's read of a tracked frozen language's diff (`DIRTY_DIFF_SQL`, 0022): the
/// dirty set once, then per group the same seeks as the rebuild: its posts by
/// `posts_group_lang`, its stored row and tag rows by primary key (group, language). Never the
/// published posts or a language's range.
#[test]
fn dirty_diff_read_seeks_only_the_dirty_groups() {
    let c = db();
    let sql = super::frozen_diff::DIRTY_DIFF_SQL
        .replace("?1", "?")
        .replace("?2", "?");
    let lines = plan(&c, &sql);
    check("dirty diff", &sql, &lines);
    for want in [
        DIRTY_GROUPS,
        GROUP,
        GROUP_LANG,
        "SEARCH s USING PRIMARY KEY (grp=? AND lang=?) LEFT-JOIN",
        "SEARCH s USING PRIMARY KEY (grp=? AND lang=? AND tag_id=?) LEFT-JOIN",
        "SEARCH s USING PRIMARY KEY (grp=? AND lang=?)",
    ] {
        assert!(has(&lines, want), "dirty diff: {want}");
    }
    for l in &lines {
        assert!(
            !l.detail.contains("posts_by_date")
                && !l.detail.contains("listing_home")
                && !l.detail.contains("tag_listing_page"),
            "dirty diff: {}",
            l.detail
        );
    }
}

/// Migration 0028's own statements. The purge reads the marked languages' rows by language
/// (none while off: the `by_lang` test is in the language list); the build of a language's
/// missing fallbacks reads the published posts once, probes each group's row by primary key and
/// picks the representative with the two group seeks; the data fix reads each built language by
/// index. Removing `INDEXED BY posts_group_lang` from the build makes `check` refuse it (a
/// `posts_by_date` range per group).
#[test]
fn no_fallback_statements_seek() {
    let all = planned();
    let get = |n: &str| {
        all.iter()
            .find(|(name, ..)| name == n)
            .unwrap_or_else(|| panic!("no {n}"))
    };
    let by_lang = |lines: &[Line], table: &str| {
        lines.iter().any(|l| {
            l.detail.starts_with(&format!("SEARCH {table} USING "))
                && l.detail.ends_with("(lang=?)")
        })
    };
    for t in ["insert", "update", "delete"] {
        let (name, sql, lines) = get(&format!("0028 listing_langs_{t} #20"));
        assert!(
            sql.starts_with("DELETE FROM listing WHERE native = 0"),
            "{name}: {sql}"
        );
        assert!(by_lang(lines, "listing"), "{name}: the marked languages");
        let (name, sql, lines) = get(&format!("0028 listing_langs_{t} #22"));
        assert!(
            sql.contains("ON CONFLICT (grp, lang) DO NOTHING"),
            "{name}: {sql}"
        );
        for want in [
            "SEARCH posts USING INDEX posts_by_date (status=? AND kind=?)",
            "SEARCH x USING PRIMARY KEY (grp=? AND lang=?)",
            GROUP,
            GROUP_LANG,
        ] {
            assert!(has(lines, want), "{name}: {want}");
        }
    }
    assert!(by_lang(&get("0028 #1").2, "listing"));
    assert!(has(
        &get("0028 #2").2,
        "SEARCH tag_listing USING INDEX tag_listing_page (lang=?)"
    ));
    assert_eq!(
        all.iter().filter(|(n, ..)| n.starts_with("0028 #")).count(),
        3,
        "a 0028 data statement was added or removed: plan it here"
    );
}
