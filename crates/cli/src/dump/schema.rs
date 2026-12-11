//! Reads the database's tables and orders them parents first (FOREIGN KEY), for the dump.

use super::{
    ApiError, BATCH, BTreeSet, Database, DumpError, HashMap, Map, Value, ident, is_virtual,
    malformed, text, without_rowid,
};

pub(super) struct Table {
    pub(super) name: String,
    pub(super) sql: String,
    pub(super) virt: bool,
    /// Columns inserted, in order (`rowid` first for a virtual table).
    pub(super) cols: Vec<String>,
    /// Expressions the rows are ordered and paged by.
    pub(super) keys: Vec<String>,
    pub(super) parents: BTreeSet<String>,
    /// Primary key columns, unquoted, in key order.
    pub(super) pk: Vec<String>,
    pub(super) fks: Vec<Fk>,
}

/// One FOREIGN KEY: the child's columns (positions in `cols`) and the parent's (unquoted;
/// the parent's primary key when the schema names none).
pub(super) struct Fk {
    pub(super) parent: String,
    pub(super) from: Vec<usize>,
    pub(super) to: Vec<String>,
}

/// Parents before children (by FOREIGN KEY), otherwise in the database's own order; a cycle
/// keeps that order (`defer_foreign_keys` checks only at the end of the import).
pub(super) fn ordered(tables: Vec<Table>) -> Vec<Table> {
    let names: BTreeSet<String> = tables.iter().map(|t| t.name.clone()).collect();
    let mut left = tables;
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    while !left.is_empty() {
        let ready = left.iter().position(|t| {
            t.parents
                .iter()
                .all(|p| p == &t.name || done.contains(p) || !names.contains(p))
        });
        let t = left.remove(ready.unwrap_or(0));
        done.insert(t.name.clone());
        out.push(t);
    }
    out
}

/// One batch request per [`BATCH`] statements, results in order.
pub(super) fn batched(
    db: &Database,
    sqls: &[String],
) -> Result<Vec<Vec<Map<String, Value>>>, ApiError> {
    let mut out = Vec::new();
    for chunk in sqls.chunks(BATCH) {
        let stmts: Vec<(&str, &[&str])> = chunk.iter().map(|s| (s.as_str(), &[][..])).collect();
        out.extend(db.batch(&stmts)?.into_iter().map(|r| r.results));
    }
    Ok(out)
}

pub(super) fn tables(
    db: &Database,
    objects: &[Map<String, Value>],
) -> Result<Vec<Table>, DumpError> {
    let mut tables: Vec<Table> = objects
        .iter()
        .filter(|o| text(o, "type") == "table")
        .map(|o| Table {
            name: text(o, "name"),
            sql: text(o, "sql"),
            virt: is_virtual(&text(o, "sql")),
            cols: Vec::new(),
            keys: Vec::new(),
            parents: BTreeSet::new(),
            pk: Vec::new(),
            fks: Vec::new(),
        })
        .collect();
    let mut sqls = Vec::new();
    for t in &tables {
        sqls.push(format!("PRAGMA table_info({})", ident(&t.name)));
        sqls.push(format!("PRAGMA foreign_key_list({})", ident(&t.name)));
    }
    let replies = batched(db, &sqls)?;
    for (t, r) in tables.iter_mut().zip(replies.chunks(2)) {
        let mut info = r[0].clone();
        info.sort_by_key(|c| c.get("cid").and_then(Value::as_i64).unwrap_or(0));
        let cols: Vec<String> = info.iter().map(|c| text(c, "name")).collect();
        if cols.is_empty() || cols.iter().any(String::is_empty) {
            return Err(malformed(format!("no columns for table {}", t.name)));
        }
        let mut pk: Vec<(i64, String)> = info
            .iter()
            .filter_map(|c| {
                let n = c.get("pk").and_then(Value::as_i64).unwrap_or(0);
                (n > 0).then(|| (n, text(c, "name")))
            })
            .collect();
        pk.sort();
        let quoted: Vec<String> = cols.iter().map(|c| ident(c)).collect();
        if !t.virt && without_rowid(&t.sql) {
            if pk.is_empty() {
                return Err(malformed(format!("no primary key for table {}", t.name)));
            }
            t.keys = pk.iter().map(|(_, c)| ident(c)).collect();
            t.cols = quoted;
        } else {
            // The first rowid alias no column hides.
            let rowid = ["rowid", "_rowid_", "oid"]
                .into_iter()
                .find(|a| !cols.iter().any(|c| c.eq_ignore_ascii_case(a)))
                .ok_or_else(|| malformed(format!("no rowid name free in table {}", t.name)))?;
            t.keys = vec![rowid.to_string()];
            t.cols = quoted;
            // An INTEGER PRIMARY KEY column is the rowid; without one the rowid is written
            // too, so it survives the import and a split row's UPDATEs find it (FTS rows keep
            // theirs anyway: it is the post's id).
            let alias = pk.len() == 1
                && info.iter().any(|c| {
                    text(c, "name") == pk[0].1 && text(c, "type").eq_ignore_ascii_case("INTEGER")
                });
            if t.virt || !alias {
                t.cols.insert(0, rowid.to_string());
            }
        }
        t.parents = r[1].iter().map(|f| text(f, "table")).collect();
        t.pk = pk.into_iter().map(|(_, c)| c).collect();
        let mut by_id: Vec<(i64, i64, &Map<String, Value>)> = r[1]
            .iter()
            .map(|f| {
                let n = |k: &str| f.get(k).and_then(Value::as_i64).unwrap_or(0);
                (n("id"), n("seq"), f)
            })
            .collect();
        by_id.sort_by_key(|(id, seq, _)| (*id, *seq));
        for group in by_id.chunk_by(|a, b| a.0 == b.0) {
            let from: Option<Vec<usize>> = group
                .iter()
                .map(|(_, _, f)| t.cols.iter().position(|c| *c == ident(&text(f, "from"))))
                .collect();
            // A key the columns cannot show is left to the import to check.
            if let Some(from) = from {
                t.fks.push(Fk {
                    parent: text(group[0].2, "table"),
                    from,
                    to: group.iter().map(|(_, _, f)| text(f, "to")).collect(),
                });
            }
        }
    }
    let pks: HashMap<String, Vec<String>> = tables
        .iter()
        .map(|t| (t.name.clone(), t.pk.clone()))
        .collect();
    for t in &mut tables {
        for fk in &mut t.fks {
            if fk.to.iter().any(String::is_empty) {
                fk.to = pks.get(&fk.parent).cloned().unwrap_or_default();
            }
        }
    }
    let (virt, plain): (Vec<Table>, Vec<Table>) = tables.into_iter().partition(|t| t.virt);
    let mut out = ordered(plain);
    out.extend(virt);
    Ok(out)
}
