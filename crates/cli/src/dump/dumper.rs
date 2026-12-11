//! The dump writer: rows as SQL, parents pulled in by FOREIGN KEY, and values too big for one statement written in pieces.

use super::*;

/// A literal that can be written in pieces: `'text'`, `X'blob'`, or text holding a NUL.
#[derive(Clone, Copy)]
pub(super) enum Piecewise {
    Text,
    Blob,
    NulText,
}

pub(super) const NUL_TEXT_OPEN: &str = "CAST(X'";
pub(super) const NUL_TEXT_CLOSE: &str = "' AS TEXT)";

impl Piecewise {
    fn of(lit: &str) -> Option<Self> {
        if lit.starts_with(NUL_TEXT_OPEN) && lit.ends_with(NUL_TEXT_CLOSE) {
            Some(Self::NulText)
        } else if lit.starts_with("X'") && lit.ends_with('\'') {
            Some(Self::Blob)
        } else if lit.len() >= 2 && lit.starts_with('\'') && lit.ends_with('\'') {
            Some(Self::Text)
        } else {
            None
        }
    }

    /// What the `INSERT` holds until the pieces are appended.
    fn empty(self) -> &'static str {
        match self {
            Self::Blob => "X''",
            Self::Text | Self::NulText => "''",
        }
    }

    /// `c` with `piece` appended. `||` makes TEXT, so a BLOB is cast back; both keep the bytes.
    fn append(self, c: &str, piece: &str) -> String {
        match self {
            Self::Blob => format!("CAST({c} || {piece} AS BLOB)"),
            Self::Text | Self::NulText => format!("{c} || {piece}"),
        }
    }

    /// `lit` as literals of at most `max` bytes each (at least 32), cut between characters:
    /// never inside a doubled quote or a UTF-8 sequence, so each piece is valid text.
    fn pieces(self, lit: &str, max: usize) -> Vec<String> {
        let mut out = Vec::new();
        match self {
            Self::Text => {
                let cap = max - 2;
                let mut cur = String::new();
                let mut chars = lit[1..lit.len() - 1].chars();
                while let Some(c) = chars.next() {
                    let mut unit = String::from(c);
                    if c == '\'' {
                        unit.extend(chars.next());
                    }
                    if !cur.is_empty() && cur.len() + unit.len() > cap {
                        out.push(format!("'{cur}'"));
                        cur.clear();
                    }
                    cur.push_str(&unit);
                }
                if !cur.is_empty() {
                    out.push(format!("'{cur}'"));
                }
            }
            Self::Blob => {
                let hex = &lit[2..lit.len() - 1];
                let cap = (max - 3) & !1;
                let mut at = 0;
                while at < hex.len() {
                    let end = (at + cap).min(hex.len());
                    out.push(format!("X'{}'", &hex[at..end]));
                    at = end;
                }
            }
            Self::NulText => {
                let hex = &lit[NUL_TEXT_OPEN.len()..lit.len() - NUL_TEXT_CLOSE.len()];
                let cap = (max - NUL_TEXT_OPEN.len() - NUL_TEXT_CLOSE.len()) & !1;
                let continues = |i: usize| {
                    u8::from_str_radix(&hex[i..i + 2], 16).is_ok_and(|b| b & 0xc0 == 0x80)
                };
                let mut at = 0;
                while at < hex.len() {
                    let mut end = (at + cap).min(hex.len());
                    while end < hex.len() && end > at + 2 && continues(end) {
                        end -= 2;
                    }
                    if end < hex.len() && continues(end) {
                        // Not UTF-8 there: SQLite joins the bytes as they are anyway.
                        end = (at + cap).min(hex.len());
                    }
                    out.push(format!("{NUL_TEXT_OPEN}{}{NUL_TEXT_CLOSE}", &hex[at..end]));
                    at = end;
                }
            }
        }
        out
    }
}

/// Writes rows as SQL and keeps the dump consistent by FOREIGN KEY: a row whose parent the
/// dump lacks (added after the parent's table was read) brings that parent along, read now,
/// or is left out when the parent is gone.
pub(super) struct Dumper<'a> {
    db: &'a Database<'a>,
    tables: &'a [Table],
    index: HashMap<String, usize>,
    out: &'a mut dyn Write,
    /// Row keys written, for each table some FOREIGN KEY points at.
    written: HashMap<usize, BTreeSet<Vec<String>>>,
    /// Parent column values written, per (parent table, columns).
    referenced: HashMap<(usize, Vec<String>), BTreeSet<Vec<String>>>,
    pub(super) counts: Vec<u64>,
    pub(super) left_out: Vec<u64>,
    /// Base table -> its search table ([`FTS_OF`]), read and written together.
    pub(super) fts: HashMap<usize, usize>,
}

/// `(virtual table, base table)` whose rowids are the base table's: `posts_fts` holds each
/// post's search text under the post's id (`migrations/0001_init.sql`). Read in the same batch
/// as the base table's page, so a post edited while the dump runs keeps matching search text.
pub(super) const FTS_OF: &[(&str, &str)] = &[("posts_fts", "posts")];

impl<'a> Dumper<'a> {
    pub(super) fn new(db: &'a Database<'a>, tables: &'a [Table], out: &'a mut dyn Write) -> Self {
        let index: HashMap<String, usize> = tables
            .iter()
            .enumerate()
            .map(|(i, t)| (t.name.clone(), i))
            .collect();
        let mut written = HashMap::new();
        let mut referenced = HashMap::new();
        for fk in tables.iter().flat_map(|t| &t.fks) {
            if let Some(&p) = index.get(&fk.parent) {
                written.insert(p, BTreeSet::new());
                referenced.insert((p, fk.to.clone()), BTreeSet::new());
            }
        }
        let fts = FTS_OF
            .iter()
            .filter_map(|(v, b)| {
                let (vi, bi) = (*index.get(*v)?, *index.get(*b)?);
                let ok = tables[vi].virt
                    && !tables[bi].virt
                    && tables[bi].keys.len() == 1
                    && tables[vi].keys.len() == 1;
                ok.then_some((bi, vi))
            })
            .collect();
        Self {
            fts,
            db,
            tables,
            index,
            out,
            written,
            referenced,
            counts: vec![0; tables.len()],
            left_out: vec![0; tables.len()],
        }
    }

    /// The rows of table `ti`, page by page; returns nothing, counts are kept.
    pub(super) fn table(&mut self, ti: usize) -> Result<(), DumpError> {
        let tables = self.tables;
        let t = &tables[ti];
        let mut stmt = String::new();
        let mut fts_stmt = String::new();
        let fts = self.fts.get(&ti).copied();
        let mut cursor: Option<Vec<String>> = None;
        let mut n = FIRST_PAGE_ROWS;
        loop {
            let ((rows, end), fts_rows) =
                page(self.db, t, cursor.as_deref(), n, fts.map(|v| &tables[v]))?;
            let got = rows.len() as u64;
            let mut emitted = BTreeSet::new();
            for (keys, vals) in rows {
                if cursor.as_ref() == Some(&keys) {
                    return Err(malformed(format!("table {} repeats a key", t.name)));
                }
                cursor = Some(keys.clone());
                // Brought along earlier as a parent.
                if self.written.get(&ti).is_some_and(|w| w.contains(&keys)) {
                    continue;
                }
                if !self.parents(ti, &vals, 0)? {
                    self.left_out[ti] += 1;
                    continue;
                }
                self.emit(ti, &keys, vals, Some(&mut stmt))?;
                emitted.insert(keys);
            }
            // Search rows of the posts just written; the rest come with their own page.
            if let Some(v) = fts {
                for (keys, vals) in fts_rows {
                    if emitted.contains(&keys) {
                        self.emit(v, &keys, vals, Some(&mut fts_stmt))?;
                    }
                }
            }
            if end {
                break;
            }
            // Cut by bytes: ask for about as many rows as fitted; else grow towards the cap.
            n = if got < n {
                got.max(1)
            } else {
                (n * 2).min(MAX_PAGE_ROWS)
            };
        }
        for st in [&mut stmt, &mut fts_stmt] {
            if !st.is_empty() {
                st.push_str(";\n");
                self.out.write_all(st.as_bytes())?;
            }
        }
        Ok(())
    }

    /// Whether every parent the row `vals` of table `ti` names is in the dump, adding the
    /// missing ones; `false` when one is gone.
    fn parents(&mut self, ti: usize, vals: &[String], depth: usize) -> Result<bool, DumpError> {
        let tables = self.tables;
        for fk in &tables[ti].fks {
            let Some(&p) = self.index.get(&fk.parent) else {
                continue;
            };
            let tuple: Vec<String> = fk.from.iter().map(|&i| vals[i].clone()).collect();
            // A NULL in the key: SQLite checks nothing.
            if tuple.iter().any(|v| v.eq_ignore_ascii_case("NULL"))
                || fk.to.len() != tuple.len()
                || self
                    .referenced
                    .get(&(p, fk.to.clone()))
                    .is_some_and(|s| s.contains(&tuple))
            {
                continue;
            }
            if !self.bring(p, &fk.to, &tuple, depth)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Reads now the row of table `p` whose `to` columns hold `tuple` and adds it, with its
    /// own missing parents; `false` when there is none.
    fn bring(
        &mut self,
        p: usize,
        to: &[String],
        tuple: &[String],
        depth: usize,
    ) -> Result<bool, DumpError> {
        // A chain of rows each added after its parent was read: deeper means a loop.
        if depth > 64 {
            return Ok(false);
        }
        let tables = self.tables;
        let t = &tables[p];
        let (keys, vals) = literal_columns(t);
        let cols: Vec<String> = to.iter().map(|c| ident(c)).collect();
        let sql = format!(
            "SELECT {}, {} FROM {} WHERE ({}) = ({}) LIMIT 1",
            keys.join(", "),
            vals.join(", "),
            ident(&t.name),
            cols.join(", "),
            tuple.join(", ")
        );
        let fts = self.fts.get(&p).copied();
        let (found, fts_rows) = match fts {
            None => (self.db.rows(&sql, &[])?, Vec::new()),
            Some(v) => {
                let vt = &tables[v];
                let (vk, vv) = literal_columns(vt);
                let fts_sql = format!(
                    "SELECT {}, {} FROM {} WHERE {} IN (SELECT {} FROM {} WHERE ({}) = ({}) LIMIT 1)",
                    vk.join(", "),
                    vv.join(", "),
                    ident(&vt.name),
                    vt.keys[0],
                    t.keys[0],
                    ident(&t.name),
                    cols.join(", "),
                    tuple.join(", ")
                );
                let mut r = self
                    .db
                    .batch(&[(sql.as_str(), &[][..]), (fts_sql.as_str(), &[][..])])?;
                let second = r.pop().map(|x| x.results).unwrap_or_default();
                let fts_rows = second
                    .iter()
                    .map(|x| row_of(vt, x).map(|row| (v, row)))
                    .collect::<Result<Vec<_>, _>>()?;
                (r.pop().map(|x| x.results).unwrap_or_default(), fts_rows)
            }
        };
        let Some(r) = found.into_iter().next() else {
            return Ok(false);
        };
        let (keys, vals) = row_of(t, &r)?;
        let seen = self.written.entry(p).or_default();
        if !seen.insert(keys.clone()) {
            // Written already, its value spelled differently (a collation, an affinity).
            if let Some(s) = self.referenced.get_mut(&(p, to.to_vec())) {
                s.insert(tuple.to_vec());
            }
            return Ok(true);
        }
        if !self.parents(p, &vals, depth + 1)? {
            if let Some(w) = self.written.get_mut(&p) {
                w.remove(&keys);
            }
            return Ok(false);
        }
        self.emit(p, &keys, vals, None)?;
        for (v, (k, vals)) in fts_rows {
            self.emit(v, &k, vals, None)?;
        }
        Ok(true)
    }

    /// Records the row as written and writes it: into `stmt` (a multi-row `INSERT` being
    /// built for table `ti`) or as statements of its own.
    fn emit(
        &mut self,
        ti: usize,
        keys: &[String],
        vals: Vec<String>,
        stmt: Option<&mut String>,
    ) -> Result<(), DumpError> {
        let tables = self.tables;
        let t = &tables[ti];
        for ((p, to), set) in &mut self.referenced {
            if *p == ti {
                let tuple: Option<Vec<String>> = to
                    .iter()
                    .map(|c| {
                        t.cols
                            .iter()
                            .position(|x| *x == ident(c))
                            .map(|i| vals[i].clone())
                    })
                    .collect();
                set.extend(tuple);
            }
        }
        self.counts[ti] += 1;
        let prefix = format!(
            "INSERT INTO {} ({}) VALUES\n",
            ident(&t.name),
            t.cols.join(", ")
        );
        let row = format!("({})", vals.join(","));
        let fits = prefix.len() + row.len() + 1 < MAX_STATEMENT;
        if let Some(w) = self.written.get_mut(&ti) {
            w.insert(keys.to_vec());
        }
        match stmt {
            Some(stmt) if fits => {
                // `,\n` before the row and `;` after it.
                if !stmt.is_empty() && stmt.len() + 2 + row.len() + 1 >= MAX_STATEMENT {
                    stmt.push_str(";\n");
                    self.out.write_all(stmt.as_bytes())?;
                    stmt.clear();
                }
                if stmt.is_empty() {
                    stmt.push_str(&prefix);
                } else {
                    stmt.push_str(",\n");
                }
                stmt.push_str(&row);
                Ok(())
            }
            None if fits => {
                self.out.write_all(format!("{prefix}{row};\n").as_bytes())?;
                Ok(())
            }
            _ => self.split(t, &prefix, keys, vals),
        }
    }

    /// A row over [`MAX_STATEMENT`]: its largest TEXT and BLOB values are inserted empty and
    /// appended piece by piece with `UPDATE`s on its key, each statement under the limit.
    fn split(
        &mut self,
        t: &Table,
        prefix: &str,
        keys: &[String],
        mut vals: Vec<String>,
    ) -> Result<(), DumpError> {
        let total = |v: &[String]| prefix.len() + 2 + v.iter().map(|s| s.len() + 1).sum::<usize>();
        let too_large = |bytes| DumpError::RowTooLarge {
            table: t.name.clone(),
            key: shown_key(keys),
            bytes,
        };
        let full = total(&vals);
        let mut order: Vec<usize> = (0..vals.len())
            .filter(|&i| Piecewise::of(&vals[i]).is_some() && !t.keys.contains(&t.cols[i]))
            .collect();
        order.sort_by_key(|&i| std::cmp::Reverse(vals[i].len()));
        let mut later = Vec::new();
        for i in order {
            if total(&vals) < MAX_STATEMENT {
                break;
            }
            let kind = Piecewise::of(&vals[i]).unwrap_or(Piecewise::Text);
            let lit = std::mem::replace(&mut vals[i], kind.empty().to_string());
            later.push((i, kind, lit));
        }
        // Only the key and short values are left: a key this long cannot be split.
        if total(&vals) >= MAX_STATEMENT {
            return Err(too_large(full));
        }
        let target = if t.keys.len() == 1 {
            format!("{} = {}", t.keys[0], keys[0])
        } else {
            format!("({}) = ({})", t.keys.join(", "), keys.join(", "))
        };
        let mut sql = format!("{prefix}({});\n", vals.join(","));
        for (i, kind, lit) in later {
            let c = &t.cols[i];
            let shell = format!(
                "UPDATE {} SET {c} = {} WHERE {target};",
                ident(&t.name),
                kind.append(c, "")
            );
            let max = MAX_STATEMENT.saturating_sub(shell.len() + 1);
            if max < 1024 {
                return Err(too_large(full));
            }
            for piece in kind.pieces(&lit, max) {
                let _ = writeln!(
                    sql,
                    "UPDATE {} SET {c} = {} WHERE {target};",
                    ident(&t.name),
                    kind.append(c, &piece)
                );
            }
        }
        self.out.write_all(sql.as_bytes())?;
        Ok(())
    }
}
