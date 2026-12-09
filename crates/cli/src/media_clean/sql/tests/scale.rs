//! The commit batch at scale: the rows one batch reads, from SQLite's plans, against the cost
//! read, and the measurement the decision's table comes from.

use super::super::*;
use super::{Item, commit, db};
use rusqlite::{Connection, params_from_iter};

/// The measurement's table, for the decision (test output, not user text).
fn out(line: &str) {
    println!("{line}");
}

#[test]
fn cost_matches_the_rows_a_commit_scans() {
    // Below a few hundred rows SQLite's planner scans the small `media` table in the revert
    // statement instead of reading it by key, which the measured table never does.
    let c = scale_db(400, 1, 2);
    let (scans, refs): (i64, i64) = c
        .query_row(&cost_sql(), [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    // The fixture's post 1 showing item 7, and two items of 8 sizes, each shown by three posts
    // (the posts' own images are not in `post_media`).
    assert_eq!(refs, 1 + 2 * 3);
    // The plan of a real commit reads those tables in full plus a few rows per item by key.
    for k in [1_usize, 2] {
        let est = rows_read(
            &c,
            &commit_sql(&commit("run", &scale_items(k, 8))),
            k,
            false,
        );
        let extra = est - scans;
        let k = i64::try_from(k).unwrap();
        assert!((0..=30 * k).contains(&extra), "plan {est}, cost {scans}");
    }
}

/// `count` items from id 1000 on, each an original and `sizes` sizes.
fn scale_items(count: usize, sizes: usize) -> Vec<Item> {
    (0..count)
        .map(|j| {
            let id = 1000 + i64::try_from(j).unwrap();
            let stem = format!("{j:016x}");
            let widths: Vec<usize> = (1..=sizes).map(|s| 100 * s).collect();
            let old_sizes: Vec<String> = widths
                .iter()
                .map(|w| format!("{{\"key\":\"media/r{j}/item{j}-{w}-aa.avif\"}}"))
                .collect();
            let mut names = vec![(format!("item{j}.jpg"), format!("{stem}.jpg"))];
            names.extend(widths.iter().map(|w| {
                (
                    format!("item{j}-{w}-aa.avif"),
                    format!("{stem}-{w}-bb.avif"),
                )
            }));
            let mut trash = vec![format!("media/r{j}/item{j}.jpg")];
            trash.extend(
                widths
                    .iter()
                    .map(|w| format!("media/r{j}/item{j}-{w}-aa.avif")),
            );
            Item {
                id,
                old_key: format!("media/r{j}/item{j}.jpg"),
                old_variants_json: format!("[{}]", old_sizes.join(",")),
                old_bytes: 10,
                old_sha256: None,
                old_run: None,
                old_stripped: false,
                new_key: format!("media-clean/n/{stem}.jpg"),
                bytes: 9,
                variants_json: "[]".into(),
                names,
                trash,
            }
        })
        .collect()
}

/// The database of `commit_at_scale`: `n` posts and `most` items of 8 sizes.
fn scale_db(n: i64, repeat: usize, most: usize) -> Connection {
    let c = db();
    c.execute_batch("BEGIN").unwrap();
    for i in 100..100 + n {
        // Every post shows an image of its own, so a text never skips the per-item
        // searches by naming no media at all (the worst case for a batch).
        let own = 50_000 + i;
        let md = format!(
            "Post {i} body text {} ![p](/media/{own}/photo-{i}.jpg)",
            "lorem ipsum ".repeat(repeat)
        );
        c.execute(
        "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) \
         VALUES (?1, 'post', ?1, 'en', 's' || ?1, 'published', 1, 1, 't', ?2, ?2, 0, 0)",
        rusqlite::params![i, md],
    )
    .unwrap();
        c.execute(
        "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at) \
         VALUES (?1, 'media/p/photo-' || ?2 || '.jpg', 'image/jpeg', 10, 64, 48, '[]', 1, 0)",
        rusqlite::params![own, i],
    )
    .unwrap();
        for _ in 0..2 {
            c.execute("INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (?1, 't', ?2, 0)", rusqlite::params![i, md]).unwrap();
        }
        c.execute(
            "INSERT INTO posts_fts (rowid, title, body) VALUES (?1, 't', ?2)",
            rusqlite::params![i, md],
        )
        .unwrap();
        c.execute(
            plumblog_comments::sql::SEED_APPROVED,
            rusqlite::params![None::<i64>, i, "a", "nice post", "<p>nice post</p>"],
        )
        .unwrap();
    }
    for it in scale_items(most, 8) {
        c.execute(
        "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at) \
         VALUES (?1, ?2, 'image/jpeg', 10, 64, 48, ?3, 1, 0)",
        rusqlite::params![it.id, it.old_key, it.old_variants_json],
    )
    .unwrap();
        let j = it.id - 1000;
        let name = &it.names[0].0;
        for k in 0..3 {
            let post = 100 + j * 6 + k;
            c.execute("UPDATE posts SET markdown = markdown || ' ![x](/media/' || ?2 || '/' || ?3 || ')', html = html || '<img src=\"/media/' || ?2 || '/' || ?3 || '\">' WHERE id = ?1", rusqlite::params![post, it.id, name]).unwrap();
            c.execute(
                "INSERT INTO post_media (post_id, media_id) VALUES (?1, ?2)",
                rusqlite::params![post, it.id],
            )
            .unwrap();
            // Only linked: no post_media row, still rewritten.
            c.execute("UPDATE posts SET markdown = markdown || ' [o](https://blog.example/media/' || ?2 || '/' || ?3 || ')' WHERE id = ?1", rusqlite::params![post + 3, it.id, name]).unwrap();
        }
    }
    c.execute_batch("COMMIT; ANALYZE").unwrap();
    c
}

/// Rows D1 would read for `stmts`, from their plans: a SCAN reads its whole table, a
/// SEARCH one row per item. Prints the plans when `show`.
fn rows_read(c: &Connection, stmts: &[Sql], k: usize, show: bool) -> i64 {
    let mut est = 0_i64;
    for (sql, params) in stmts {
        let mut q = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let plan: Vec<String> = q
            .query_map(params_from_iter(params), |r| r.get::<_, String>(3))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        for line in &plan {
            let mut words = line.split_whitespace();
            match (words.next(), words.next()) {
                // `SCAN CONSTANT ROW`: the log insert's SELECT of params, no table.
                (Some("SCAN"), Some(t))
                    if t != "j" && t != "CONSTANT" && !t.starts_with("json_each") =>
                {
                    est += c
                        .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| {
                            r.get::<_, i64>(0)
                        })
                        .unwrap();
                }
                (Some("SEARCH"), _) => est += i64::try_from(k).unwrap(),
                _ => {}
            }
        }
        if show {
            out(&format!("plan: {}", plan.join(" | ")));
        }
    }
    est
}
/// migration-drill step 4: one commit batch at 1.7k, 8.5k and 15k posts, each post with two
/// revisions, its search row and one comment; batches of 1 item (an original and 8 sizes),
/// 2 items with 8 sizes each (the most `MAX_CLEAN_COMMIT_OBJECTS` allows) and 6 originals (the
/// most `MAX_CLEAN_COMMIT_ITEMS` allows).
/// Each item is shown by three posts (listed in `post_media`) and only linked by three more;
/// every post also shows an image of its own (one `media` row per post).
/// `PLUMBLOG_BODY_REPEAT` sets the body length (12 bytes a repeat, default 40). Prints the
/// plans once, then per batch its time, the rows D1 would read (each SCAN in the plan reads
/// its whole table; each SEARCH a row per item), SQLite's own full-scan step count (native
/// tables only: FTS5 reads its shadow tables outside it) and the Free plan cost of 1,000
/// images at that batch size.
#[test]
#[ignore = "measurement"]
fn commit_at_scale() {
    use plumblog_model::api::MAX_CLEAN_COMMIT_ITEMS;
    let repeat: usize = std::env::var("PLUMBLOG_BODY_REPEAT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(40);
    let shapes = [(1_usize, 8_usize), (2, 8), (MAX_CLEAN_COMMIT_ITEMS, 0)];
    let most = shapes.iter().map(|s| s.0).max().unwrap();
    out(
        "| posts | items x sizes (objects) | batch ms | rows read per batch | full-scan steps | rows per 1,000 images | days of Free quota (5M/day) |",
    );
    println!("|---|---|---|---|---|---|---|");
    for n in [1_700_i64, 8_500, 15_000] {
        let c = scale_db(n, repeat, most);
        for (k, sizes) in shapes {
            let mut items = scale_items(k, sizes);
            for it in &mut items {
                // The rows hold 8 sizes; a batch of originals commits rows without any.
                if sizes == 0 {
                    c.execute(
                        "UPDATE media SET variants_json = '[]' WHERE id = ?1",
                        [it.id],
                    )
                    .unwrap();
                    it.old_variants_json = "[]".into();
                }
            }
            let stmts = commit_sql(&commit("run", &items));
            let est = rows_read(&c, &stmts, k, n == 1_700 && k == 1);
            c.execute_batch("SAVEPOINT m").unwrap();
            let t = std::time::Instant::now();
            let mut scanned = 0;
            let mut changed = Vec::new();
            for (sql, params) in &stmts {
                let mut st = c.prepare(sql).unwrap();
                changed.push(st.execute(params_from_iter(params)).unwrap());
                scanned += st.get_status(rusqlite::StatementStatus::FullscanStep);
            }
            let ms = t.elapsed().as_secs_f64() * 1e3;
            assert!(changed[..k].iter().all(|n| *n == 1), "{changed:?}");
            c.execute_batch("ROLLBACK TO m; RELEASE m").unwrap();
            let batches = i64::try_from(1000_usize.div_ceil(k)).unwrap();
            let per_1000 = est * batches;
            out(&format!(
                "| {n} | {k} x {sizes} ({}) | {ms:.0} | {est} | {scanned} | {per_1000} | {:.1} |",
                k * (1 + sizes),
                f64::from(u32::try_from(per_1000).unwrap()) / 5e6
            ));
        }
    }
}
