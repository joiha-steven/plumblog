//! plumblog's own SQLite text dump of the site's D1 database, read through the query API.
//!
//! D1's export endpoint refuses any database with a virtual table ("Export is not supported
//! for virtual tables, including databases with virtual tables",
//! <https://developers.cloudflare.com/d1/best-practices/import-export-data/>), and every
//! plumblog database has `posts_fts`. Why and how: docs/ARCHITECTURE.md (Site-specific state).
//!
//! The file is what D1 import runs: no `BEGIN`/`COMMIT`, `PRAGMA defer_foreign_keys` first,
//! every table, then the rows (parents before children) as multi-row `INSERT`s under D1's
//! 100,000-byte statement limit, a longer row as an `INSERT` and `UPDATE`s appending its long
//! values piece by piece, then indexes, views and triggers; `sqlite_sequence` only as `-- sequence`
//! lines, applied by `blog restore` outside the import. Values are SQLite's own
//! literals (`quote()`), except TEXT holding a NUL byte, which `quote()` cuts at the NUL: that
//! is written as `CAST(X'..' AS TEXT)`. The last lines list the rows written per table, which
//! `blog restore` checks after the import.

mod dumper;
use dumper::Dumper;
mod rows;
mod schema;
use schema::{Table, tables};

use crate::cloudflare::{ApiError, ApiErrorKind, Endpoint};
use crate::d1::Database;
use crate::deploy::{Purpose, Site};
use crate::setup::{Failure, Run};
use crate::text::Code;
use plumblog_i18n::key;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::io::Write;
use std::path::Path;

/// D1's limit on one SQL statement (<https://developers.cloudflare.com/d1/platform/limits/>);
/// every statement in the file stays under it.
pub const MAX_STATEMENT: usize = 100_000;
/// SQL literal bytes one page of rows may carry before the rest waits for the next page; a
/// page is cut after the row that crosses it, so a reply holds at most this plus one row. Small enough for any reply, large
/// enough that a blog's tables take few requests.
pub const PAGE_BYTES: u64 = 512 * 1024;
/// Rows a page reads at most; the next page asks for fewer when rows are large, so rows read
/// past the byte cut (and read again next page) stay few.
pub const MAX_PAGE_ROWS: u64 = 1000;
const FIRST_PAGE_ROWS: u64 = 100;
/// The last line of a complete dump.
pub const END: &str = "-- end of plumblog dump";
/// `-- rows "<table>" <count>`: rows written for one table.
pub const ROWS: &str = "-- rows ";
/// FTS5's shadow tables, `<virtual table>_<suffix>`: rebuilt from the virtual table's rows.
const SHADOW: &[&str] = &["data", "idx", "content", "docsize", "config"];
/// PRAGMA statements per batch request.
const BATCH: usize = 50;

/// Why a dump stopped.
#[derive(Debug)]
pub enum DumpError {
    Api(ApiError),
    /// A row whose key alone is too long for a statement D1 import accepts.
    RowTooLarge {
        table: String,
        key: String,
        bytes: usize,
    },
    Write(std::io::Error),
}

impl From<ApiError> for DumpError {
    fn from(e: ApiError) -> Self {
        Self::Api(e)
    }
}

impl From<std::io::Error> for DumpError {
    fn from(e: std::io::Error) -> Self {
        Self::Write(e)
    }
}

fn malformed(detail: String) -> DumpError {
    DumpError::Api(ApiError {
        kind: ApiErrorKind::Malformed,
        endpoint: Some(Endpoint::D1Query),
        status: None,
        errors: Vec::new(),
        detail,
        tries: 1,
    })
}

/// A quoted SQL name.
#[must_use]
pub fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `c` as an exact SQL literal, computed by SQLite, or a finite REAL as itself. `quote()`
/// stops at a NUL inside TEXT, so such a value goes out as its bytes in hex, cast back to
/// TEXT. `quote()` writes a REAL in at most 20 digits, which SQLite parses back exactly only
/// where it has a long double, so a finite REAL comes back as a JSON number (exact: D1 and
/// `float_roundtrip` both round-trip doubles) and [`real`] writes it. Infinities keep
/// `quote()`'s `9.0e+999`, which parses back to them.
fn literal(c: &str) -> String {
    format!(
        "CASE WHEN typeof({c}) = 'real' AND {c} - {c} = 0.0 THEN {c} \
         WHEN typeof({c}) = 'text' AND instr({c}, char(0)) > 0 \
         THEN 'CAST(X''' || hex({c}) || ''' AS TEXT)' ELSE quote({c}) END"
    )
}

/// A finite REAL as SQL that SQLite evaluates to exactly these bits on any platform: an
/// integer mantissa (exact below 2^53) scaled by powers of two (exact, as every step's result
/// is representable). Negative zero becomes zero: SQLite's text and JSON lose its sign too.
#[must_use]
pub fn real(value: f64) -> String {
    if value == 0.0 {
        return "0.0".into();
    }
    let bits = value.to_bits();
    let biased = i32::try_from((bits >> 52) & 0x7ff).unwrap_or(0);
    let frac = bits & ((1 << 52) - 1);
    let (mut mantissa, mut exp) = if biased == 0 {
        (frac, -1074)
    } else {
        (frac | (1 << 52), biased - 1075)
    };
    let zeros = mantissa.trailing_zeros();
    mantissa >>= zeros;
    exp += i32::try_from(zeros).unwrap_or(0);
    let sign = if value < 0.0 { "-" } else { "" };
    let mut sql = format!("CAST({sign}{mantissa} AS REAL)");
    if exp == 0 {
        return sql;
    }
    let op = if exp > 0 { " * " } else { " / " };
    let mut left = exp.unsigned_abs();
    while left > 0 {
        let step = left.min(62);
        let _ = write!(sql, "{op}{}", 1u64 << step);
        left -= step;
    }
    format!("({sql})")
}

/// A literal from a page: SQL text, or a finite REAL as a number.
fn sql_value(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => n.as_f64().map(real),
        _ => None,
    }
}

fn text(r: &Map<String, Value>, k: &str) -> String {
    r.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn is_virtual(sql: &str) -> bool {
    sql.trim_start()
        .get(..20)
        .is_some_and(|p| p.eq_ignore_ascii_case("CREATE VIRTUAL TABLE"))
}

/// `WITHOUT ROWID` comes after the column list's closing parenthesis.
fn without_rowid(sql: &str) -> bool {
    let tail = sql
        .rsplit(')')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let words: Vec<&str> = tail
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect();
    words.windows(2).any(|w| w == ["WITHOUT", "ROWID"])
}

/// One row as literals: `(keys, values)`.
type Row = (Vec<String>, Vec<String>);

/// One page of `t` after `cursor` (key literals): its rows, and whether the table ends with
/// this page.
type Page = (Vec<Row>, bool);

/// The key and value literal columns of a select over `t`.
fn literal_columns(t: &Table) -> (Vec<String>, Vec<String>) {
    let keys = t
        .keys
        .iter()
        .enumerate()
        .map(|(i, k)| format!("{} AS _pb_k{i}", literal(k)))
        .collect();
    let vals = t
        .cols
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{} AS _pb_v{i}", literal(c)))
        .collect();
    (keys, vals)
}

fn row_of(t: &Table, r: &Map<String, Value>) -> Result<Row, DumpError> {
    let get = |k: String| {
        r.get(&k)
            .and_then(sql_value)
            .ok_or_else(|| malformed(format!("{k} of table {} is not a literal", t.name)))
    };
    let keys = (0..t.keys.len())
        .map(|i| get(format!("_pb_k{i}")))
        .collect::<Result<Vec<_>, _>>()?;
    let vals = (0..t.cols.len())
        .map(|i| get(format!("_pb_v{i}")))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((keys, vals))
}

/// [`page`], and with `fts` the rows of that virtual table whose rowid is among the rows the
/// page read, in the same batch (one transaction, so the two agree).
fn page(
    db: &Database,
    t: &Table,
    cursor: Option<&[String]>,
    n: u64,
    fts: Option<&Table>,
) -> Result<(Page, Vec<Row>), DumpError> {
    let (key_lits, vals) = literal_columns(t);
    let raw_keys: Vec<String> = t
        .keys
        .iter()
        .enumerate()
        .map(|(i, k)| format!("{k} AS _pb_o{i}"))
        .collect();
    let size = (0..t.cols.len())
        .map(|i| format!("length(CAST(_pb_v{i} AS BLOB))"))
        .collect::<Vec<_>>()
        .join(" + ");
    let order_raw = t.keys.join(", ");
    let order_out = (0..t.keys.len())
        .map(|i| format!("_pb_o{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let pick: Vec<String> = (0..t.keys.len())
        .map(|i| format!("_pb_k{i}"))
        .chain((0..t.cols.len()).map(|i| format!("_pb_v{i}")))
        .collect();
    let filter = rows::filter(&t.name, &t.keys, cursor);
    // The innermost query reads at most `n` rows in key order; the running sum of their
    // literal sizes cuts the page after the row that crosses PAGE_BYTES (the first row
    // always goes). Window functions run only over those `n` rows.
    let sql = format!(
        "SELECT {pick}, _pb_s, _pb_n FROM (\
           SELECT *, sum(_pb_s) OVER (ORDER BY {order_out} ROWS UNBOUNDED PRECEDING) AS _pb_run, \
             count(*) OVER () AS _pb_n FROM (\
             SELECT *, {size} AS _pb_s FROM (\
               SELECT {keys}, {raw}, {vals} FROM {table} {filter} ORDER BY {order_raw} LIMIT {n}))) \
         WHERE _pb_run - _pb_s < {budget} ORDER BY {order_out}",
        pick = pick.join(", "),
        keys = key_lits.join(", "),
        raw = raw_keys.join(", "),
        vals = vals.join(", "),
        table = ident(&t.name),
        budget = PAGE_BYTES,
    );
    let (rows, fts_rows) = match fts {
        None => (db.rows(&sql, &[])?, Vec::new()),
        Some(v) => {
            let (vk, vv) = literal_columns(v);
            let fts_sql = format!(
                "SELECT {}, {} FROM {} WHERE {} IN (SELECT {} FROM {} {filter} ORDER BY {order_raw} LIMIT {n})",
                vk.join(", "),
                vv.join(", "),
                ident(&v.name),
                v.keys[0],
                t.keys[0],
                ident(&t.name),
            );
            let mut r = db.batch(&[(sql.as_str(), &[][..]), (fts_sql.as_str(), &[][..])])?;
            if r.len() != 2 {
                return Err(malformed(format!(
                    "batch for table {} lost a reply",
                    t.name
                )));
            }
            let second = r.pop().map(|x| x.results).unwrap_or_default();
            (r.pop().map(|x| x.results).unwrap_or_default(), second)
        }
    };
    let fts_rows = match fts {
        Some(v) => fts_rows
            .iter()
            .map(|r| row_of(v, r))
            .collect::<Result<Vec<_>, _>>()?,
        None => Vec::new(),
    };
    let read = rows
        .first()
        .and_then(|r| r.get("_pb_n"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let out = rows
        .iter()
        .map(|r| row_of(t, r))
        .collect::<Result<Vec<_>, _>>()?;
    let end = out.is_empty() || (out.len() as u64 == read && read < n);
    Ok(((out, end), fts_rows))
}

/// A key as shown in an error: short and printable.
fn shown_key(keys: &[String]) -> String {
    let s = keys.join(", ");
    let mut short: String = s.chars().take(80).collect();
    if short.len() < s.len() {
        short.push('\u{2026}');
    }
    short
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// `-- sequence "<table>" <seq>`: an AUTOINCREMENT high-water mark at dump time. Kept as data,
/// not SQL, so the import never writes `sqlite_sequence` (D1 may refuse that); `blog restore`
/// raises the marks in a query of its own after the import.
pub const SEQUENCE: &str = "-- sequence ";

/// `seq` as the AUTOINCREMENT high-water mark of `table`, unless it is higher already, so a
/// deleted id is never handed out again: two statements, the row made only where the table
/// exists.
#[must_use]
pub fn raise_sequence(table: &str, seq: i64) -> [String; 2] {
    let name = format!("'{}'", table.replace('\'', "''"));
    [
        format!(
            "INSERT INTO sqlite_sequence (name, seq) SELECT {name}, 0 WHERE NOT EXISTS \
             (SELECT 1 FROM sqlite_sequence WHERE name = {name}) AND EXISTS \
             (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = {name})"
        ),
        format!("UPDATE sqlite_sequence SET seq = max(seq, {seq}) WHERE name = {name}"),
    ]
}

/// The `-- sequence` lines of a dump.
#[must_use]
pub fn sequence_marks(text: &str) -> Vec<(String, i64)> {
    text.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix(SEQUENCE)?.strip_prefix('"')?;
            let (name, n) = rest.rsplit_once("\" ")?;
            Some((name.replace("\"\"", "\""), n.parse().ok()?))
        })
        .collect()
}

/// `sqlite_sequence` as `(table, seq)`; empty when no table ever used AUTOINCREMENT.
///
/// # Errors
/// As [`Database::rows`].
pub fn sequences(db: &Database) -> Result<Vec<(String, i64)>, ApiError> {
    let exists = db.rows(
        "SELECT 1 AS x FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_sequence'",
        &[],
    )?;
    if exists.is_empty() {
        return Ok(Vec::new());
    }
    Ok(db
        .rows("SELECT name, seq FROM sqlite_sequence ORDER BY name", &[])?
        .iter()
        .filter_map(|r| Some((text(r, "name"), r.get("seq")?.as_i64()?)))
        .collect())
}

/// What a dump wrote: rows per table in file order, and rows left out per table because
/// their parent row was deleted while the dump ran.
#[derive(Debug, Default)]
pub struct Written {
    pub counts: Vec<(String, u64)>,
    pub left_out: Vec<(String, u64)>,
}

/// The rows each table holds now, for every table whose rows a dump reads: what a backup costs
/// in D1 rows read (`blog media clean`'s estimate). Each COUNT reads its table too, so asking
/// costs about as much again.
///
/// # Errors
/// The D1 query API's error.
pub(crate) fn table_rows(db: &Database) -> Result<Vec<(String, u64)>, ApiError> {
    let names: Vec<String> = objects(db)?
        .iter()
        .filter(|o| text(o, "type") == "table")
        .map(|o| text(o, "name"))
        .filter(|n| !rows::NO_ROWS.contains(&n.as_str()))
        .collect();
    let sqls: Vec<String> = names
        .iter()
        .map(|n| format!("SELECT COUNT(*) AS n FROM {}", ident(n)))
        .collect();
    let mut counts = Vec::new();
    for chunk in sqls.chunks(BATCH) {
        let stmts: Vec<(&str, &[&str])> = chunk.iter().map(|s| (s.as_str(), &[][..])).collect();
        counts.extend(db.batch(&stmts)?.into_iter().map(|r| {
            r.results
                .first()
                .and_then(|row| row.get("n"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        }));
    }
    Ok(names.into_iter().zip(counts).collect())
}

/// The schema objects a dump writes: all but SQLite's, D1's and FTS5's shadow tables.
fn objects(db: &Database) -> Result<Vec<Map<String, Value>>, ApiError> {
    let objects = db.rows(
        "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL \
         AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND name NOT LIKE '\\_cf\\_%' ESCAPE '\\' \
         ORDER BY rowid",
        &[],
    )?;
    let virtuals: Vec<String> = objects
        .iter()
        .filter(|o| text(o, "type") == "table" && is_virtual(&text(o, "sql")))
        .map(|o| text(o, "name"))
        .collect();
    let shadows: BTreeSet<String> = virtuals
        .iter()
        .flat_map(|v| SHADOW.iter().map(move |s| format!("{v}_{s}")))
        .collect();
    Ok(objects
        .into_iter()
        .filter(|o| !shadows.contains(&text(o, "name")) && !shadows.contains(&text(o, "tbl_name")))
        .collect())
}

/// Writes the dump of `db` to `out`; `bookmark` is the Time Travel bookmark taken just
/// before, recorded in the header.
///
/// # Errors
/// [`DumpError`]: the API, a row too large for D1 import, or `out`.
pub fn write(db: &Database, bookmark: &str, out: &mut dyn Write) -> Result<Written, DumpError> {
    let objects = objects(db)?;

    let mut head = String::new();
    let _ = writeln!(head, "-- plumblog database dump, format 1");
    let _ = writeln!(
        head,
        "-- Time Travel bookmark taken just before: {bookmark}"
    );
    let _ = writeln!(
        head,
        "-- Read page by page while the site ran, so not one instant: for the exact state at \
         the bookmark, restore it with Time Travel."
    );
    head.push_str("PRAGMA defer_foreign_keys = true;\n");
    out.write_all(head.as_bytes())?;

    let tables = tables(db, &objects)?;
    // Every CREATE TABLE first: a parent row brought along may belong to a later table.
    for t in &tables {
        out.write_all(format!("{};\n", t.sql).as_bytes())?;
    }
    let mut d = Dumper::new(db, &tables, out);
    let paired: BTreeSet<usize> = d.fts.values().copied().collect();
    for ti in (0..tables.len()).filter(|i| !paired.contains(i)) {
        // The table stays (the schema is whole); its rows do not travel.
        if !rows::NO_ROWS.contains(&tables[ti].name.as_str()) {
            d.table(ti)?;
        }
    }
    let (counts, left_out) = (d.counts, d.left_out);
    // Read after the rows, so every id written is at or below it.
    let marks = sequences(db)?;
    let by_type: HashMap<String, Vec<&Map<String, Value>>> =
        objects.iter().fold(HashMap::new(), |mut m, o| {
            m.entry(text(o, "type")).or_default().push(o);
            m
        });
    for ty in ["index", "view", "trigger"] {
        for o in by_type.get(ty).into_iter().flatten() {
            out.write_all(format!("{};\n", text(o, "sql")).as_bytes())?;
        }
    }
    let named = |v: Vec<u64>| -> Vec<(String, u64)> {
        tables.iter().map(|t| t.name.clone()).zip(v).collect()
    };
    let written = Written {
        counts: named(counts),
        left_out: named(left_out).into_iter().filter(|c| c.1 > 0).collect(),
    };
    let mut tail = String::new();
    for (name, seq) in &marks {
        let _ = writeln!(tail, "{SEQUENCE}{} {seq}", ident(name));
    }
    for (name, n) in &written.counts {
        let _ = writeln!(tail, "{ROWS}{} {n}", ident(name));
    }
    tail.push_str(END);
    tail.push('\n');
    out.write_all(tail.as_bytes())?;
    Ok(written)
}

/// Names the rows a dump left out because their parent was deleted while it ran.
fn warn_left_out(run: &mut Run, left_out: &[(String, u64)]) {
    if left_out.is_empty() {
        return;
    }
    let list: Vec<String> = left_out.iter().map(|(t, n)| format!("{t} {n}")).collect();
    let rows: u64 = left_out.iter().map(|c| c.1).sum();
    run.line(
        key!("cli.backup.left_out"),
        &[("rows", rows.to_string()), ("tables", list.join(", "))],
    );
}

/// Creates `path` (0600, its directory 0700), failing if it exists.
fn create(path: &Path) -> std::io::Result<fs::File> {
    if let Some(dir) = path.parent() {
        let mut b = fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.create(dir)?;
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// The dump into `<dir>/<stamp>-<db>.sql` (0600), `dir` relative to the site folder or
/// absolute, through `<file>.blog-part` and a rename, so a file under the final name is
/// always complete. Returns the file as shown to the owner.
pub(crate) fn export(
    run: &mut Run,
    site: &Site,
    db: &Database,
    bookmark: &str,
    stamp: &str,
    dir: &str,
    purpose: Purpose,
) -> Result<String, Failure> {
    let deploy = purpose == Purpose::Deploy;
    if deploy {
        run.line(key!("cli.deploy.exporting"), &[]);
    } else {
        run.line(key!("cli.backup.exporting"), &[("dir", dir.to_string())]);
    }
    // Sealed when the owner made a key, deploy's own copy too; a broken key stops here rather
    // than write the file plain.
    let to = crate::backup::key::configured(run)?;
    // A sealed file's name carries the key's fingerprint, as a weekly run's manifest does, so a
    // restore can say which key it needs (restore/sealed.rs `name_fingerprint`).
    let rel = match &to {
        Some(k) => format!("{dir}/{stamp}-{}.{}.sql.enc", site.db_name, k.fingerprint()),
        None => format!("{dir}/{stamp}-{}.sql", site.db_name),
    };
    let path = run.cx.dir.join(&rel);
    let part = run.cx.dir.join(format!("{rel}.blog-part"));
    let text = run.cx.text;
    let unwritable = |p: &Path, reason: String| {
        Failure::new(
            Code::BackupUnwritable,
            text,
            if deploy {
                key!("cli.error.backup_unwritable")
            } else {
                key!("cli.error.backup_file_unwritable")
            },
            &[("path", p.display().to_string()), ("reason", reason)],
        )
    };
    if path.exists() {
        return Err(unwritable(
            &path,
            text.t(key!("cli.backup.reason_file_exists"), &[]),
        ));
    }
    // A part left by a run that was killed is ours to replace.
    let _ = fs::remove_file(&part);
    let file = create(&part).map_err(|e| unwritable(&part, e.to_string()))?;
    let written = crate::seal::write_file(file, to.as_ref(), |w| write(db, bookmark, w));
    let written = match written {
        Ok(c) => c,
        Err(e) => {
            let _ = fs::remove_file(&part);
            return Err(match e {
                DumpError::Api(e) => run.api(&e),
                DumpError::Write(e) => unwritable(&part, e.to_string()),
                DumpError::RowTooLarge { table, key, bytes } => Failure::new(
                    Code::DumpRowTooLarge,
                    text,
                    if deploy {
                        key!("cli.error.dump_row_too_large")
                    } else {
                        key!("cli.error.backup_row_too_large")
                    },
                    &[
                        ("table", table),
                        ("key", key),
                        ("bytes", bytes.to_string()),
                        ("limit", MAX_STATEMENT.to_string()),
                    ],
                ),
            });
        }
    };
    if path.exists() {
        let _ = fs::remove_file(&part);
        return Err(unwritable(
            &path,
            text.t(key!("cli.backup.reason_file_exists"), &[]),
        ));
    }
    fs::rename(&part, &path).map_err(|e| {
        let _ = fs::remove_file(&part);
        unwritable(&path, e.to_string())
    })?;
    let counts = written.counts;
    warn_left_out(run, &written.left_out);
    run.line(
        if deploy {
            key!("cli.deploy.exported")
        } else {
            key!("cli.backup.exported")
        },
        &[
            ("file", rel.clone()),
            ("tables", counts.len().to_string()),
            ("rows", counts.iter().map(|c| c.1).sum::<u64>().to_string()),
        ],
    );
    match to {
        Some(k) => run.line(
            key!("cli.backup.sealed"),
            &[("fingerprint", k.fingerprint())],
        ),
        None if !deploy => run.line(key!("cli.backup.plain"), &[]),
        None => {}
    }
    Ok(rel)
}

/// The row counts a complete dump ends with, `None` when the end marker or a count line is
/// missing or unreadable (a cut file, or not ours).
#[must_use]
pub fn counts(text: &str) -> Option<Vec<(String, u64)>> {
    let mut lines = text.lines().rev().skip_while(|l| l.trim().is_empty());
    if lines.next()? != END {
        return None;
    }
    let mut out: Vec<(String, u64)> = Vec::new();
    for l in lines {
        let Some(rest) = l.strip_prefix(ROWS) else {
            break;
        };
        let rest = rest.strip_prefix('"')?;
        let (name, n) = rest.rsplit_once("\" ")?;
        out.push((name.replace("\"\"", "\""), n.parse().ok()?));
    }
    out.reverse();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_rowid_is_read_after_the_columns() {
        assert!(without_rowid(
            "CREATE TABLE a (x PRIMARY KEY) WITHOUT ROWID"
        ));
        assert!(without_rowid(
            "CREATE TABLE a (x PRIMARY KEY)\n) without  rowid, STRICT"
        ));
        assert!(!without_rowid(
            "CREATE TABLE a (x TEXT DEFAULT 'WITHOUT ROWID')"
        ));
    }

    #[test]
    fn reals_are_a_mantissa_scaled_by_powers_of_two() {
        assert_eq!(real(0.5), "(CAST(1 AS REAL) / 2)");
        assert_eq!(real(-3.0), "CAST(-3 AS REAL)");
        assert_eq!(real(1024.0), "(CAST(1 AS REAL) * 1024)");
        assert_eq!(
            real(0.1),
            "(CAST(3602879701896397 AS REAL) / 36028797018963968)"
        );
        assert_eq!(real(-0.0), "0.0");
        assert_eq!(real(5e-324).matches(" / ").count(), 18);
    }

    #[test]
    fn counts_need_the_end_marker() {
        let t = format!("x;\n{ROWS}\"a\"\"b\" 3\n{ROWS}\"c\" 0\n{END}\n");
        assert_eq!(counts(&t), Some(vec![("a\"b".into(), 3), ("c".into(), 0)]));
        assert_eq!(counts(&t.replace(END, "")), None);
        assert_eq!(counts(&t.replace(" 3\n", " x\n")), None);
    }
}
