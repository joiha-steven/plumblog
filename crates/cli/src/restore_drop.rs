//! The drop half of `blog restore`: the statements that empty the owner's database before the
//! dump is imported (split out of `restore.rs`, which may not grow).

use crate::cloudflare::ApiError;
use crate::d1::Database;
use serde_json::Value;
use std::fmt::Write as _;

fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Statements that drop every object the owner's database has (never SQLite's `sqlite_*` or
/// D1's `_cf_*`): triggers, views, indexes, virtual tables (which take their shadow tables
/// with them, hence `IF EXISTS` after), then tables. Foreign keys are checked only at the end
/// of the import, after the dump has put the rows back. Also returns the live AUTOINCREMENT
/// high-water marks (dropping a table drops its `sqlite_sequence` row).
pub type Marks = Vec<(String, i64)>;

pub fn drop_sql(db: &Database) -> Result<(String, Marks), ApiError> {
    let rows = db.rows(
        "SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
         AND name NOT LIKE '\\_cf\\_%' ESCAPE '\\' AND type IN ('table', 'view', 'trigger', \
         'index') AND sql IS NOT NULL ORDER BY name",
        &[],
    )?;
    let get = |r: &serde_json::Map<String, Value>, k: &str| {
        r.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let edges = db.rows(
        "SELECT m.name AS child, p.\"table\" AS parent FROM sqlite_master m, \
         pragma_foreign_key_list(m.name) p WHERE m.type = 'table' \
         AND m.name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND m.name NOT LIKE '\\_cf\\_%' ESCAPE '\\'",
        &[],
    )?;
    let edges: Vec<(String, String)> = edges
        .iter()
        .map(|r| {
            let n = |k: &str| {
                r.get(k)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            (n("child"), n("parent"))
        })
        .collect();
    let mut out = String::from("PRAGMA defer_foreign_keys=TRUE;\n");
    let virt = |r: &serde_json::Map<String, Value>| {
        get(r, "sql")
            .trim_start()
            .get(..20)
            .is_some_and(|p| p.eq_ignore_ascii_case("CREATE VIRTUAL TABLE"))
    };
    for (ty, verb, only_virtual) in [
        ("trigger", "TRIGGER", None),
        ("view", "VIEW", None),
        ("index", "INDEX", None),
        ("table", "TABLE", Some(true)),
        ("table", "TABLE", Some(false)),
    ] {
        let mut todo: Vec<&serde_json::Map<String, Value>> = rows
            .iter()
            .filter(|r| get(r, "type") == ty && only_virtual.is_none_or(|v| v == virt(r)))
            .collect();
        while !todo.is_empty() {
            // A table goes before the tables it references, never after: SQLite checks the
            // foreign keys of every child (their schema too) when a parent is dropped, and a
            // child pointing at a table already dropped is "no such table". A cycle keeps
            // the name order.
            let pick = if ty == "table" {
                todo.iter().position(|r| {
                    let me = get(r, "name");
                    !edges.iter().any(|(child, parent)| {
                        *parent == me
                            && *child != me
                            && todo.iter().any(|t| get(t, "name") == *child)
                    })
                })
            } else {
                Some(0)
            };
            let r = todo.remove(pick.unwrap_or(0));
            let _ = writeln!(out, "DROP {verb} IF EXISTS {};", ident(&get(r, "name")));
        }
    }
    Ok((out, crate::dump::sequences(db)?))
}
