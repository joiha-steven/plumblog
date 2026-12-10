//! Large-blog baseline (issue #656): what the reader pages, the admin list, a write and the cron
//! queries cost at 1.7k, 8.5k and 15k posts, on real SQLite with the migrations and no ANALYZE
//! (D1 has none, so the plans match). Cost is SQLite VM steps (what grows with rows read; a
//! page that reads a bounded number of rows has a flat count) and wall time of the statement.
//!
//! `page_queries_stay_o_page` gates: each query a page makes may not read more at 15k posts
//! than at 1.7k (plus a small slack). `baseline_table` is ignored and prints the table for
//! reading (`scripts/perf` runs it); it never fails on numbers. Run:
//!
//! `cargo test --release -p plumblog-worker baseline_table -- --ignored --nocapture`
//!
//! Queries that are linear in the site on purpose (a full export, a rebuild) are not here: the
//! listing scale test (`crates/cli/tests/listing/scale.rs`) times the migrations and heals.

use super::posts::{Bind, SUMMARY_COLS, listing_shape};
use super::reader_sql::plans::db;
use super::reader_sql::{
    GROUPED_COUNT, TRANSLATIONS, feed, grouped, neighbours, post, post_counts, related, search,
    search_native, sitemap, tag_counts, top_tags, year_counts_native, years,
};
use plumblog_model::{TagId, UserId};
use plumblog_store::{
    PostCursor, PostKind, PostOrder, PostQuery, PostStatus, RELATED_TAGS, ReaderFilter,
};
use rusqlite::{Connection, StatementStatus, params_from_iter, types::Value};
use std::time::Instant;

/// Steps, rows changed, microseconds of one write.
type Write = (i32, u64, u128);
/// The reads and the writes measured at one size.
type Table = (Vec<(&'static str, Cost)>, Vec<(&'static str, Write)>);

const SIZES: [i64; 3] = [1_700, 8_500, 15_000];

/// `n` posts the way years of writing leave a blog: 80% of them in en+vi pairs, the rest
/// single; 5% drafts and 20 scheduled; `n / 30` tags with three on every post; a series of
/// every fifth post; half with a cover; every post findable by the word `common`.
fn site(n: i64) -> Connection {
    let c = db();
    let (pairs, tags) = (n * 8 / 10, (n / 30).max(3));
    c.execute_batch(&format!(
        "DELETE FROM posts; \
         INSERT INTO settings (key, value_json, updated_at) \
           VALUES ('site_languages', '[\"en\",\"vi\"]', 0); \
         INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '\"by_lang\"', 0) \
           ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json; \
         INSERT INTO series (id, slug, title) VALUES (1, 'r', 'R'); \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {tags}) \
           INSERT INTO tags (id, slug, name) SELECT i, 't' || i, 'T' || i FROM n; \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {half}) \
           INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at) \
           SELECT i, 'media/' || i || '/c.jpg', 'image/jpeg', 1, 1200, 800, 0 FROM n; \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) \
           INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
             author_id, title, markdown, html, created_at, updated_at, series_id, series_position, \
             cover_media_id) \
           SELECT i, 'post', CASE WHEN i <= {pairs} THEN (i + 1) / 2 * 2 - 1 ELSE i END, \
             CASE WHEN i <= {pairs} AND i % 2 = 0 THEN 'vi' ELSE 'en' END, 's' || i, \
             CASE WHEN i % 20 = 0 THEN 'draft' WHEN i BETWEEN 3 AND 22 THEN 'scheduled' \
               ELSE 'published' END, \
             (i * 37 % {n}) * 1000 + i, 1, 'walrus ' || i, 'm', 'h', i, i, \
             CASE WHEN i % 5 = 0 THEN 1 END, i, CASE WHEN i % 2 = 1 THEN (i + 1) / 2 END FROM n; \
         INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, id % {tags} + 1 FROM posts; \
         INSERT OR IGNORE INTO post_tags (post_id, tag_id) \
           SELECT id, (id * 7) % {tags} + 1 FROM posts; \
         INSERT OR IGNORE INTO post_tags (post_id, tag_id) \
           SELECT id, (id * 13) % {tags} + 1 FROM posts; \
         INSERT INTO posts_fts (rowid, title, body) SELECT id, 'walrus', CASE WHEN id BETWEEN 1 AND 30 THEN 'common rare' ELSE 'common' END FROM posts;",
        half = n / 2
    ))
    .unwrap();
    c
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

/// One measured statement: rows returned, VM steps, microseconds.
struct Cost {
    rows: usize,
    steps: i32,
    us: u128,
}

fn run(c: &Connection, sql: &str, args: &[Value]) -> Cost {
    let mut st = c.prepare(sql).unwrap_or_else(|e| panic!("{e}: {sql}"));
    let t = Instant::now();
    let rows = st
        .query_map(params_from_iter(args.iter()), |_| Ok(()))
        .unwrap()
        .count();
    Cost {
        rows,
        steps: st.get_status(StatementStatus::VmStep),
        us: t.elapsed().as_micros(),
    }
}

/// Every write of `sql`'s statements run in turn (with their triggers): VM steps and rows
/// changed (`total_changes`, an index entry not counted: D1 bills those too, so it is a floor).
fn write(c: &Connection, stmts: &[(&str, Vec<Value>)]) -> (i32, u64, u128) {
    let before = c.total_changes();
    let (mut steps, t) = (0, Instant::now());
    for (sql, args) in stmts {
        let mut st = c.prepare(sql).unwrap_or_else(|e| panic!("{e}: {sql}"));
        st.execute(params_from_iter(args.iter())).unwrap();
        steps += st.get_status(StatementStatus::VmStep);
    }
    (steps, c.total_changes() - before, t.elapsed().as_micros())
}

/// A listing page of `grouped(f)`: the counter row plus the page.
fn page(c: &Connection, f: ReaderFilter<'_>, key: Option<i64>, offset: i64) -> Cost {
    let g = grouped(f).unwrap();
    let int = Value::Integer;
    let count = run(
        c,
        GROUPED_COUNT,
        &[text(g.kind), text("en"), int(key.unwrap_or(0))],
    );
    let mut args = vec![text("en")];
    args.extend(key.map(int));
    args.extend([int(10), int(offset)]);
    let rows = run(c, &g.rows, &args);
    Cost {
        rows: rows.rows,
        steps: count.steps + rows.steps,
        us: count.us + rows.us,
    }
}

/// Reader pages: each entry is the statements the page makes, summed.
fn reader(c: &Connection, n: i64) -> Vec<(&'static str, Cost)> {
    let int = Value::Integer;
    let mid = (n / 2) | 1; // an odd id: published, en, in a pair
    let sum = |parts: Vec<Cost>| Cost {
        rows: parts.iter().map(|p| p.rows).sum(),
        steps: parts.iter().map(|p| p.steps).sum(),
        us: parts.iter().map(|p| p.us).sum(),
    };
    let mut rel = vec![int(mid); RELATED_TAGS + 1];
    rel.push(int(3));
    let mut hits = vec![text("\"common\"*")];
    hits.extend([text("en"), text("en"), int(21)]);
    let mut rare = hits.clone();
    rare[0] = text("\"rare\"*");
    let (from, to) = plumblog_store::year_bounds(1970).unwrap();
    let mut out = vec![
        ("home p1", page(c, ReaderFilter::Home("en"), None, 0)),
        ("home p5", page(c, ReaderFilter::Home("en"), None, 40)),
        (
            "tag p1",
            page(c, ReaderFilter::Tag(TagId(2), "en"), Some(2), 0),
        ),
        (
            "series p1",
            page(
                c,
                ReaderFilter::Series(plumblog_model::SeriesId(1), "en"),
                Some(1),
                0,
            ),
        ),
        (
            "author p1",
            page(c, ReaderFilter::Author(UserId(1), "en"), Some(1), 0),
        ),
        (
            "post",
            sum(vec![
                run(c, &post(), &[text("en"), text(&format!("s{mid}"))]),
                run(c, TRANSLATIONS, &[int(mid)]),
                run(c, &neighbours(), &[int(mid), int(mid)]),
                run(c, &related(), &rel),
            ]),
        ),
        ("search common", run(c, &search(), &hits)),
        ("search rare", run(c, &search(), &rare)),
        ("feed", run(c, &feed(), &[text("en"), int(20)])),
        ("sitemap", run(c, &sitemap(), &[int(50), int(50)])),
        ("tag index", run(c, &tag_counts(), &[text("en"), int(50)])),
        (
            "archive years",
            run(c, &years(0), &[int(from), int(i64::MAX / 2)]),
        ),
        (
            "archive counts",
            run(c, &year_counts_native(0), &[text("en"), int(from), int(to)]),
        ),
    ];
    // Years ahead of 1970 hold nothing here: keep the archive page the way it reads (a year
    // range of the index), so a year of the site's own dates is read too.
    let year =
        super::reader_sql::listing_from(ReaderFilter::Year(1970, plumblog_model::zone::Zone::UTC))
            .unwrap();
    out.push((
        "archive year p1",
        run(
            c,
            &super::reader_sql::rows(&year),
            &[int(from), int(to), int(10), int(0)],
        ),
    ));
    out
}

/// The admin: the list's first pages (default view, a status pill, a search), the sidebar counts.
fn admin(c: &Connection) -> Vec<(&'static str, Cost)> {
    let list = |q: PostQuery| {
        let (from, tail, binds) = listing_shape(&q).unwrap();
        let args: Vec<Value> = binds
            .into_iter()
            .map(|b| match b {
                Bind::Text(s) => Value::Text(s),
                Bind::Int(n) | Bind::Bound(n) => Value::Integer(n),
                Bind::Flag(f) => Value::Integer(i64::from(f)),
                Bind::Probe(n) => Value::Integer(i64::from(n)),
            })
            .collect();
        let sql = format!("SELECT {SUMMARY_COLS} FROM {from} {tail}");
        if std::env::var("BASELINE_PLANS").is_ok() {
            println!("{}", super::reader_sql::plans::plan(c, &sql).join("\n"));
        }
        run(c, &sql, &args)
    };
    let mut default = PostQuery::new(PostOrder::UpdatedDesc, 21);
    default.kind = Some(PostKind::Post);
    default.groups = true;
    let mut published = PostQuery::new(PostOrder::PublishedDesc, 21);
    published.kind = Some(PostKind::Post);
    published.status = Some(PostStatus::Published);
    published.groups = true;
    let mut drafts = PostQuery::new(PostOrder::UpdatedDesc, 21);
    drafts.kind = Some(PostKind::Post);
    drafts.status = Some(PostStatus::Draft);
    drafts.groups = true;
    let mut found = PostQuery::new(PostOrder::UpdatedDesc, 21);
    found.kind = Some(PostKind::Post);
    found.text = Some("rare".into());
    found.groups = true;
    let kinds = |n: usize| vec![text("post"); n];
    vec![
        ("list: all", list(default)),
        ("list: published", list(published)),
        ("list: drafts", list(drafts)),
        ("list: search", list(found)),
        (
            "status counts",
            run(c, &post_counts(true, false, true), &kinds(7)),
        ),
        ("top tags", run(c, &top_tags(), &[])),
    ]
}

/// Writes of one post, in the order an author does them: publish (the post, its tags, its search
/// row), edit the text, change a tag, delete. The triggers (listing counters, tag counters) run
/// inside each.
fn writes(c: &Connection, n: i64) -> Vec<(&'static str, Write)> {
    let int = Value::Integer;
    let id = n + 100;
    let publish = write(
        c,
        &[
            (
                "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
                 author_id, title, markdown, html, created_at, updated_at) \
                 VALUES (?, 'post', ?, 'en', 'new', 'published', 5000000, 1, 't', 'm', 'h', 1, 1)",
                vec![int(id), int(id)],
            ),
            (
                "INSERT INTO post_tags (post_id, tag_id) VALUES (?, 1), (?, 2), (?, 3)",
                vec![int(id), int(id), int(id)],
            ),
            (
                "INSERT INTO posts_fts (rowid, title, body) VALUES (?, 'new', 'common')",
                vec![int(id)],
            ),
        ],
    );
    let edit = write(
        c,
        &[(
            "UPDATE posts SET title = 'edited', markdown = 'm2', html = 'h2', updated_at = 9 \
             WHERE id = ?",
            vec![int(id)],
        )],
    );
    let retag = write(
        c,
        &[
            (
                "DELETE FROM post_tags WHERE post_id = ? AND tag_id = 1",
                vec![int(id)],
            ),
            (
                "INSERT INTO post_tags (post_id, tag_id) VALUES (?, 4)",
                vec![int(id)],
            ),
        ],
    );
    let del = write(
        c,
        &[
            ("DELETE FROM post_tags WHERE post_id = ?", vec![int(id)]),
            ("DELETE FROM posts WHERE id = ?", vec![int(id)]),
        ],
    );
    vec![
        ("publish", publish),
        ("edit", edit),
        ("retag", retag),
        ("delete", del),
    ]
}

/// The cron's per-run queries that read posts: the scheduled posts due now.
fn cron(c: &Connection) -> Vec<(&'static str, Cost)> {
    vec![(
        "due scheduled posts",
        run(
            c,
            super::posts::DUE_POSTS_SQL,
            &[Value::Integer(i64::MAX / 2), Value::Integer(50)],
        ),
    )]
}

/// Every query a page makes, by name, at each size.
fn measure(n: i64) -> Table {
    let c = site(n);
    let mut reads = reader(&c, n);
    reads.extend(admin(&c));
    reads.extend(cron(&c));
    (reads, writes(&c, n))
}

#[test]
fn page_queries_stay_o_page() {
    let (small, small_w) = measure(SIZES[0]);
    let (big, big_w) = measure(SIZES[2]);
    for ((name, a), (_, b)) in small.iter().zip(&big) {
        println!("{name}: {} -> {} steps", a.steps, b.steps);
        // The archive counts every post of a year:
        // linear by design (counters per year would be a migration: see the PR).
        if matches!(*name, "archive years" | "archive counts") {
            // Pinned instead: linear in the posts (a covering scan), at most 20 steps a post
            // (measured 16 and 11) and under a ceiling at 15k, so it cannot grow unnoticed.
            assert!(
                b.steps <= a.steps * 15_000 / 1_700 * 5 / 4,
                "{name}: worse than linear"
            );
            assert!(b.steps < 400_000, "{name}: {} steps at 15k posts", b.steps);
            continue;
        }
        // 1.25x and a flat slack: a probe's count wobbles with the rowid it lands on.
        assert!(
            b.steps <= a.steps * 5 / 4 + 60,
            "{name}: {} steps at {} posts, {} at {}",
            a.steps,
            SIZES[0],
            b.steps,
            SIZES[2]
        );
        assert_eq!(
            a.rows, b.rows,
            "{name}: a page is the same size on a bigger site"
        );
    }
    for ((name, a), (_, b)) in small_w.iter().zip(&big_w) {
        println!(
            "write {name}: {} -> {} steps, {} -> {} rows",
            a.0, b.0, a.1, b.1
        );
        assert!(
            b.0 <= a.0 * 5 / 4 + 60,
            "write {name}: {} -> {} steps",
            a.0,
            b.0
        );
        assert_eq!(a.1, b.1, "write {name}: rows changed grew");
    }
}

/// The table, for reading: steps, rows returned and microseconds per query at each size.
#[test]
#[ignore = "prints the baseline table; scripts/perf runs it"]
fn baseline_table() {
    let runs: Vec<_> = SIZES.iter().map(|&n| measure(n)).collect();
    println!("perf baseline (SQLite VM steps / rows returned / us; no ANALYZE, like D1)");
    println!("{:<20}{:>26}{:>26}{:>26}", "query", "1.7k", "8.5k", "15k");
    for (i, (name, _)) in runs[0].0.iter().enumerate() {
        let cell = |r: &Table| {
            let c = &r.0[i].1;
            format!("{} / {} / {}", c.steps, c.rows, c.us)
        };
        println!(
            "perf {:<15}{:>26}{:>26}{:>26}",
            name,
            cell(&runs[0]),
            cell(&runs[1]),
            cell(&runs[2])
        );
    }
    for (i, (name, _)) in runs[0].1.iter().enumerate() {
        let cell = |r: &Table| {
            let w = &r.1[i].1;
            format!("{} / {} written / {}", w.0, w.1, w.2)
        };
        println!(
            "perf write {:<9}{:>26}{:>26}{:>26}",
            name,
            cell(&runs[0]),
            cell(&runs[1]),
            cell(&runs[2])
        );
    }
}

/// The admin list with no status (merged per-status reads, `list_arms`) returns exactly the
/// rows of the plain query it replaced, walking every page, with trashed posts (also inside a
/// translation group), many posts sharing one updated time (the id breaks the tie), pages, and
/// each filter alone and together: tag, language, grouping off.
// One scenario read top to bottom: seed, old query, new query, walk.
#[allow(clippy::too_many_lines)]
#[test]
fn list_without_status_matches_the_plain_query() {
    let c = db();
    c.execute_batch(
        "DELETE FROM posts; \
         INSERT INTO tags (id, slug, name) VALUES (1, 'a', 'A'), (2, 'b', 'B'); \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400) \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at, trashed_from) \
         SELECT i, CASE WHEN i % 25 = 0 THEN 'page' ELSE 'post' END, (i + 1) / 2, \
           CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, 's' || i, \
           CASE i % 7 WHEN 0 THEN 'draft' WHEN 1 THEN 'scheduled' WHEN 3 THEN 'trashed' \
             WHEN 6 THEN 'draft' ELSE 'published' END, \
           i, 1, 't', 'm', 'h', i, i / 6, CASE WHEN i % 7 = 3 THEN 'published' END FROM n; \
         INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, 1 FROM posts WHERE id % 3 = 0; \
         INSERT OR IGNORE INTO post_tags (post_id, tag_id) SELECT id, 2 FROM posts WHERE id % 2 = 0;",
    )
    .unwrap();
    let ids = |sql: &str, args: Vec<Value>| -> Vec<i64> {
        c.prepare(sql)
            .unwrap()
            .query_map(params_from_iter(args.iter()), |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    // (tag, language, groups)
    let combos = [
        (None, None, true),
        (Some(1), None, true),
        (None, Some("vi"), true),
        (Some(2), Some("vi"), true),
        (None, None, false),
        (Some(1), Some("vi"), false),
    ];
    for (tag, lang, groups) in combos {
        // The old query: every status together, sorted, a group's live rows once.
        let conds = |a: &str| {
            let tagged = tag.map_or(String::new(), |t| {
                format!(" AND EXISTS (SELECT 1 FROM post_tags pt WHERE pt.post_id = {a}.id AND pt.tag_id = {t})")
            });
            let langed = lang.map_or(String::new(), |l| format!(" AND {a}.lang = '{l}'"));
            format!("{a}.kind = 'post'{tagged}{langed}")
        };
        let (filter, sibling) = (conds("p"), conds("x"));
        let group = if groups {
            format!(
                " AND (p.status = 'trashed' OR NOT EXISTS (SELECT 1 FROM posts x INDEXED BY \
                 posts_group_lang WHERE {sibling} AND x.translation_group = p.translation_group \
                 AND x.id < p.id AND x.status <> 'trashed'))"
            )
        } else {
            String::new()
        };
        let plain = |after: Option<(i64, i64)>| {
            let cursor = after.map_or(String::new(), |(u, i)| {
                format!(" AND (p.updated_at, p.id) < ({u}, {i})")
            });
            ids(
                &format!(
                    "SELECT p.id FROM posts p WHERE {filter}{group}{cursor} \
                     ORDER BY p.updated_at DESC, p.id DESC LIMIT 21"
                ),
                vec![],
            )
        };
        let list = |after: Option<(i64, i64)>| {
            let mut q = PostQuery::new(PostOrder::UpdatedDesc, 21);
            q.kind = Some(PostKind::Post);
            q.groups = groups;
            q.tag = tag.map(TagId);
            q.lang = lang.map(str::to_owned);
            q.after = after.map(|(u, i)| PostCursor {
                key: Some(u),
                id: plumblog_model::PostId(i),
            });
            let (from, tail, binds) = listing_shape(&q).unwrap();
            let args = binds
                .into_iter()
                .map(|b| match b {
                    Bind::Text(s) => Value::Text(s),
                    Bind::Int(n) | Bind::Bound(n) => Value::Integer(n),
                    Bind::Flag(f) => Value::Integer(i64::from(f)),
                    Bind::Probe(n) => Value::Integer(i64::from(n)),
                })
                .collect();
            ids(&format!("SELECT p.id FROM {from} {tail}"), args)
        };
        let (mut after, mut seen) = (None, 0);
        loop {
            let (new, old) = (list(after), plain(after));
            assert_eq!(new, old, "{tag:?} {lang:?} groups={groups} after {after:?}");
            seen += new.len();
            let Some(&tail_id) = new.last().filter(|_| new.len() == 21) else {
                break;
            };
            let updated: i64 = c
                .query_row(
                    "SELECT updated_at FROM posts WHERE id = ?",
                    [tail_id],
                    |r| r.get(0),
                )
                .unwrap();
            after = Some((updated, tail_id));
        }
        assert!(seen > 21, "{tag:?} {lang:?}: the walk covers several pages");
    }
}

/// A word in more than 1,000 posts, most of them not for this reader: 400 old `en` posts, then
/// 1,500 newer `vi` posts, then 700 newer `en` drafts. The cap comes after the filters, so
/// `en` still finds its published posts (a cap before them left `en` with none).
#[test]
fn search_cap_counts_only_posts_that_pass_the_filters() {
    let c = db();
    c.execute_batch(
        "DELETE FROM posts; \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2600) \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
           author_id, title, markdown, html, created_at, updated_at) \
         SELECT i, 'post', i, CASE WHEN i BETWEEN 401 AND 1900 THEN 'vi' ELSE 'en' END, 's' || i, \
           CASE WHEN i > 1900 THEN 'draft' ELSE 'published' END, i * 1000, 1, 't', 'm', 'h', i, i \
         FROM n; \
         INSERT INTO posts_fts (rowid, title, body) SELECT id, 'common', 'common' FROM posts;",
    )
    .unwrap();
    let int = Value::Integer;
    let args = |langs: usize| {
        let mut a = vec![text("\"common\"*")];
        a.extend(std::iter::repeat_n(text("en"), langs));
        a.push(int(21));
        a
    };
    for (name, sql, langs) in [("native", search_native(), 1), ("grouped", search(), 2)] {
        let mut st = c.prepare(&sql).unwrap();
        let ids: Vec<i64> = st
            .query_map(params_from_iter(args(langs).iter()), |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let steps = st.get_status(StatementStatus::VmStep);
        println!("{name}: {} rows, {steps} steps", ids.len());
        assert_eq!(ids.len(), 21, "{name}");
        // Published and (native) written in en: ids 1..=400 only; never a draft or a vi post.
        // The grouped rule may also show a vi post with no en version, but never a draft.
        assert!(ids.iter().all(|&i| i <= 1900), "{name}: a draft: {ids:?}");
        if name == "native" {
            assert!(ids.iter().all(|&i| i <= 400), "{name}: {ids:?}");
        }
        assert!(steps < 60_000, "{name}: {steps} steps");
    }
}
