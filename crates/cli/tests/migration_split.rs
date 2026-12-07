//! The admin updater runs each migration as `D1.batch` of the statements
//! `plumblog_release::sql::split` finds. Split and run one by one, every real migration must
//! leave the same schema as SQLite running the whole file.

use plumblog_cli::migrations::bundled;
use plumblog_release::sql::split;
use rusqlite::Connection;

type Schema = Vec<(String, String, String, Option<String>)>;

fn schema(db: &Connection) -> Schema {
    let mut st = db
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name")
        .unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn split_migrations_build_the_same_schema_as_whole_files() {
    let all = bundled();
    assert!(all.len() > 25, "{}", all.len());
    let whole = Connection::open_in_memory().unwrap();
    let split_db = Connection::open_in_memory().unwrap();
    let mut statements = 0;
    for m in &all {
        whole
            .execute_batch(&m.sql)
            .unwrap_or_else(|e| panic!("{}: {e}", m.name));
        let parts = split(&m.sql).unwrap_or_else(|e| panic!("{}: {e:?}", m.name));
        assert!(!parts.is_empty(), "{}", m.name);
        for s in &parts {
            // D1 prepares one statement per batch entry: nothing may hide after the first.
            split_db
                .execute_batch(s)
                .unwrap_or_else(|e| panic!("{}: {e}\n{s}", m.name));
            assert_eq!(split(s).unwrap(), [*s], "{}: not one statement", m.name);
        }
        statements += parts.len();
        assert_eq!(schema(&whole), schema(&split_db), "after {}", m.name);
    }
    // Sanity against the drill (31 files, 213 statements): the files did split.
    assert!(statements > all.len() * 3, "{statements}");
}

#[test]
fn tricky_statements_run_as_split() {
    let sql = "-- a; comment\nCREATE TABLE t (a TEXT DEFAULT 'x;y', \"b;c\" INT);\n\
               /* ; */ CREATE TABLE log (msg TEXT);\n\
               CREATE TRIGGER t_ai AFTER INSERT ON t BEGIN\n\
                 INSERT INTO log VALUES ('END;');\n\
                 INSERT INTO log VALUES (CASE WHEN new.a = 'x' THEN 'a' ELSE 'b' END);\n\
               END;\n\
               INSERT INTO t (a) VALUES ('it''s; fine'); -- trailing; comment";
    let parts = split(sql).unwrap();
    assert_eq!(parts.len(), 4, "{parts:?}");
    let db = Connection::open_in_memory().unwrap();
    for s in &parts {
        db.execute_batch(s).unwrap();
    }
    let rows: Vec<String> = db
        .prepare("SELECT msg FROM log ORDER BY rowid")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows, ["END;", "b"]);
    let a: String = db.query_row("SELECT a FROM t", [], |r| r.get(0)).unwrap();
    assert_eq!(a, "it's; fine");
}
