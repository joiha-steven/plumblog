//! The sections list on real SQLite with every migration: read through `tags_section` with no
//! sort, however many tags the site has.

use rusqlite::Connection;

const MIGRATIONS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");

fn migrated() -> Connection {
    let mut files: Vec<_> = std::fs::read_dir(MIGRATIONS)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sql"))
        .collect();
    files.sort();
    let c = Connection::open_in_memory().unwrap();
    for f in files {
        c.execute_batch(&std::fs::read_to_string(&f).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
    }
    c
}

#[test]
fn the_sections_list_reads_the_partial_index_with_no_sort() {
    let c = migrated();
    let plan: Vec<String> = c
        .prepare(&format!(
            "EXPLAIN QUERY PLAN {}",
            super::sections::list_sql()
        ))
        .unwrap()
        .query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let plan = plan.join(" / ");
    assert!(plan.contains("tags_section"), "{plan}");
    assert!(!plan.contains("TEMP B-TREE"), "{plan}");
}
