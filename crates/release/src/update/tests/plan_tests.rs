use super::*;

fn hashes(index: &Index, paths: &[&str]) -> Vec<String> {
    paths
        .iter()
        .map(|p| {
            index
                .assets
                .files
                .iter()
                .find(|a| a.path == *p)
                .unwrap()
                .hash
                .clone()
        })
        .collect()
}

fn paths<'a>(b: &Batch<'a>) -> Vec<&'a str> {
    b.files.iter().map(|a| a.path.as_str()).collect()
}

#[test]
fn the_manifest_lists_every_asset_with_hash_and_size() {
    let (index, _) = pack();
    let m = manifest(&index);
    assert_eq!(m["manifest"].as_object().unwrap().len(), 5);
    let a = &index.assets.files[0];
    assert_eq!(
        m["manifest"][&a.path],
        serde_json::json!({"hash": a.hash, "size": a.size})
    );
}

#[test]
fn batches_walk_the_buckets_in_order_and_say_when_they_finish() {
    let (index, _) = pack();
    let buckets = vec![
        hashes(&index, &["/a.css", "/b.css", "/c.js"]),
        vec![],
        hashes(&index, &["/d.js"]),
    ];
    assert_eq!(check_buckets(&index, &buckets), Ok(4));
    // Free plan, 2 files: the first bucket is split, the last part of the last bucket finishes.
    let b1 = plan_batch(&index, &buckets, Some(2)).unwrap();
    assert_eq!((paths(&b1), b1.finishes), (vec!["/a.css", "/b.css"], false));
    let b2 = plan_batch(&index, &b1.rest, Some(2)).unwrap();
    // Never mixes buckets, even with room left.
    assert_eq!((paths(&b2), b2.finishes), (vec!["/c.js"], false));
    let b3 = plan_batch(&index, &b2.rest, Some(2)).unwrap();
    assert_eq!((paths(&b3), b3.finishes), (vec!["/d.js"], true));
    assert!(b3.rest.is_empty());
    // Paid plan: whole buckets.
    let p = plan_batch(&index, &buckets, None).unwrap();
    assert_eq!(
        (paths(&p), p.finishes),
        (vec!["/a.css", "/b.css", "/c.js"], false)
    );
    assert_eq!(p.rest, vec![hashes(&index, &["/d.js"])]);
    // 0 is taken as 1.
    assert_eq!(
        plan_batch(&index, &buckets, Some(0)).unwrap().files.len(),
        1
    );
}

#[test]
fn nothing_missing_finishes_at_once() {
    let (index, _) = pack();
    for buckets in [vec![], vec![vec![], vec![]]] {
        assert_eq!(check_buckets(&index, &buckets), Ok(0));
        let b = plan_batch(&index, &buckets, Some(5)).unwrap();
        assert!(b.files.is_empty() && b.rest.is_empty() && b.finishes);
    }
}

#[test]
fn a_hash_the_index_lacks_is_refused() {
    let (index, _) = pack();
    let bad = vec![vec!["f".repeat(32)]];
    assert_eq!(
        check_buckets(&index, &bad),
        Err(UnknownHash("f".repeat(32)))
    );
    assert_eq!(
        plan_batch(&index, &bad, None),
        Err(UnknownHash("f".repeat(32)))
    );
}

#[test]
fn migrations_run_in_file_order_and_never_twice() {
    let (index, _) = pack();
    let names = |v: Vec<&pack::Migration>| v.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
    assert_eq!(
        names(pending(&index, &[])),
        ["0001_init.sql", "0002_more.sql", "0035_update.sql"]
    );
    // An older site: a migration this release no longer ships is fine; out of order applied
    // names still never run again.
    let applied = vec![
        "0002_more.sql".to_string(),
        "0001_init.sql".into(),
        "0010_gone.sql".into(),
    ];
    assert_eq!(names(pending(&index, &applied)), ["0035_update.sql"]);
    assert_eq!(
        next_migration(&index, &applied).unwrap().name,
        "0035_update.sql"
    );
    let all: Vec<String> = index.migrations.iter().map(|m| m.name.clone()).collect();
    assert!(next_migration(&index, &all).is_none());
}

#[test]
fn a_migration_part_splits_into_statements() {
    let (index, blob) = pack();
    let m = next_migration(&index, &[]).unwrap();
    let sql = std::str::from_utf8(Index::part(&blob, m.offset, m.length)).unwrap();
    assert_eq!(crate::sql::split(sql).unwrap(), ["CREATE TABLE a(x)"]);
    assert!(RECORD_SQL.starts_with("INSERT INTO \"d1_migrations\""));
}
