//! Reads a dump's own statements (site id, migrations, row counts) without a SQL engine.

use super::{Reason, SITE_ID_KEY, migrations, site_backup};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tok<'a> {
    /// Keyword, bare name or number.
    Word(&'a str),
    /// Quoted name (`"x"`, `` `x` ``, `[x]`): the text inside and its quote.
    Name(&'a str, u8),
    /// String literal: the text inside, `''` not yet undone.
    Str(&'a str),
    Punct(u8),
}

/// SQLite's tokens, enough to find statements and literals; comments are skipped.
pub(super) struct Lexer<'a> {
    s: &'a str,
    i: usize,
}

impl Lexer<'_> {
    /// Index just past the closing `q` of a run where `qq` stands for one `q`.
    fn quoted(&self, from: usize, q: u8) -> Option<usize> {
        let b = self.s.as_bytes();
        let mut j = from;
        while j < b.len() {
            if b[j] == q {
                if b.get(j + 1) == Some(&q) {
                    j += 2;
                    continue;
                }
                return Some(j + 1);
            }
            j += 1;
        }
        None
    }
}

impl<'a> Iterator for Lexer<'a> {
    type Item = Result<Tok<'a>, Reason>;

    fn next(&mut self) -> Option<Self::Item> {
        let b = self.s.as_bytes();
        loop {
            while self.i < b.len() && b[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
            if b[self.i..].starts_with(b"--") {
                self.i = self.s[self.i..].find('\n').map_or(b.len(), |n| self.i + n);
            } else if b[self.i..].starts_with(b"/*") {
                self.i = self.s[self.i + 2..]
                    .find("*/")
                    .map_or(b.len(), |n| self.i + n + 4);
            } else {
                break;
            }
        }
        let start = self.i;
        let c = *b.get(start)?;
        let tok = match c {
            b'\'' | b'"' | b'`' => {
                let Some(end) = self.quoted(start + 1, c) else {
                    self.i = b.len();
                    return Some(Err(Reason::Unterminated));
                };
                self.i = end;
                let inner = &self.s[start + 1..end - 1];
                if c == b'\'' {
                    Tok::Str(inner)
                } else {
                    Tok::Name(inner, c)
                }
            }
            b'[' => {
                let Some(n) = self.s[start..].find(']') else {
                    self.i = b.len();
                    return Some(Err(Reason::Unterminated));
                };
                self.i = start + n + 1;
                Tok::Name(&self.s[start + 1..start + n], b']')
            }
            c if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c >= 0x80 => {
                let mut j = start;
                while j < b.len() && {
                    let d = b[j];
                    d.is_ascii_alphanumeric() || d == b'_' || d == b'$' || d >= 0x80
                } {
                    j += 1;
                }
                self.i = j;
                Tok::Word(&self.s[start..j])
            }
            _ => {
                self.i = start + 1;
                Tok::Punct(c)
            }
        };
        Some(Ok(tok))
    }
}

pub(super) fn is_word(t: Option<&Tok>, w: &str) -> bool {
    matches!(t, Some(Tok::Word(x)) if x.eq_ignore_ascii_case(w))
}

/// A name token's text, quotes undone.
pub(super) fn name_of(t: &Tok) -> Option<String> {
    match *t {
        Tok::Word(w) => Some(w.to_string()),
        Tok::Name(n, b']') => Some(n.to_string()),
        Tok::Name(n, q) => {
            let q = char::from(q).to_string();
            Some(n.replace(&q.repeat(2), &q))
        }
        _ => None,
    }
}

/// `[schema.]name` at `i`: the name and the index after it.
pub(super) fn table_at(toks: &[Tok], i: usize) -> Option<(String, usize)> {
    let first = name_of(toks.get(i)?)?;
    if toks.get(i + 1) == Some(&Tok::Punct(b'.')) {
        return Some((name_of(toks.get(i + 2)?)?, i + 3));
    }
    Some((first, i + 1))
}

/// The parenthesised list starting at `toks[i] == '('`: its comma-separated items (top level)
/// and the index after the `)`.
pub(super) fn group<'t, 'a>(toks: &'t [Tok<'a>], i: usize) -> Option<(Vec<&'t [Tok<'a>]>, usize)> {
    if toks.get(i) != Some(&Tok::Punct(b'(')) {
        return None;
    }
    let mut depth = 0usize;
    let mut items = Vec::new();
    let mut from = i + 1;
    for (j, t) in toks.iter().enumerate().skip(i) {
        match t {
            Tok::Punct(b'(') => depth += 1,
            Tok::Punct(b')') => {
                depth -= 1;
                if depth == 0 {
                    items.push(&toks[from..j]);
                    return Some((items, j + 1));
                }
            }
            Tok::Punct(b',') if depth == 1 => {
                items.push(&toks[from..j]);
                from = j + 1;
            }
            _ => {}
        }
    }
    None
}

/// A value that is one plain string literal.
pub(super) fn string_value(v: &[Tok]) -> Option<String> {
    match v {
        [Tok::Str(s)] => Some(s.replace("''", "'")),
        _ => None,
    }
}

/// Statements, split at `;` except inside a `CREATE TRIGGER ... END`.
pub(super) fn statements(text: &str) -> Result<Vec<Vec<Tok<'_>>>, Reason> {
    let mut out = Vec::new();
    let mut cur: Vec<Tok> = Vec::new();
    for t in (Lexer { s: text, i: 0 }) {
        let t = t?;
        if t == Tok::Punct(b';') {
            let trigger = is_word(cur.first(), "CREATE")
                && (is_word(cur.get(1), "TRIGGER")
                    || (is_word(cur.get(1), "TEMP") || is_word(cur.get(1), "TEMPORARY"))
                        && is_word(cur.get(2), "TRIGGER"));
            if trigger && !is_word(cur.last(), "END") {
                cur.push(t);
                continue;
            }
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        cur.push(t);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// What a dump says about the site it came from.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dump {
    /// `value_json` of the `site_id` setting.
    pub site_id: Option<String>,
    /// Names inserted into `d1_migrations`, in file order.
    pub migrations: Vec<String>,
    /// `(table, rows)` the dump wrote, from its last lines.
    pub counts: Vec<(String, u64)>,
    /// AUTOINCREMENT marks at dump time (`-- sequence` lines).
    pub sequences: Vec<(String, i64)>,
    /// Tables the plugin's orphan cleanup deletes from ([`site_backup::reconciled`]): fewer
    /// rows in these only warn.
    pub reconciled: Vec<String>,
}

/// Column names of a `CREATE TABLE ... (...)`, from the `(` at `i`.
pub(super) fn columns(toks: &[Tok], i: usize) -> Vec<String> {
    let Some((items, _)) = group(toks, i) else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|item| {
            !["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"]
                .iter()
                .any(|k| is_word(item.first(), k))
        })
        .filter_map(|item| item.first().and_then(name_of))
        .collect()
}

/// Reads a dump (SQLite text): it must create `d1_migrations` and `settings`; their rows
/// give the migrations and the site id. Column positions come from the column list of each
/// `INSERT`, else from the dump's own `CREATE TABLE`. It must end with the row counts
/// [`crate::dump::write`] lists, which the restore checks after the import.
///
/// # Errors
/// The [`Reason`] it is not a backup.
pub fn parse(text: &str) -> Result<Dump, Reason> {
    let mut dump = Dump::default();
    let mut migrations_cols: Option<Vec<String>> = None;
    let mut settings_cols: Option<Vec<String>> = None;
    for st in statements(text)? {
        if is_word(st.first(), "CREATE") && is_word(st.get(1), "TABLE") {
            let mut i = 2;
            if is_word(st.get(2), "IF") && is_word(st.get(3), "NOT") && is_word(st.get(4), "EXISTS")
            {
                i = 5;
            }
            let Some((name, next)) = table_at(&st, i) else {
                continue;
            };
            if name.eq_ignore_ascii_case(migrations::TABLE) {
                migrations_cols = Some(columns(&st, next));
            } else if name.eq_ignore_ascii_case("settings") {
                settings_cols = Some(columns(&st, next));
            }
            continue;
        }
        if !(is_word(st.first(), "INSERT") || is_word(st.first(), "REPLACE")) {
            continue;
        }
        let Some(into) = st.iter().take(4).position(|t| is_word(Some(t), "INTO")) else {
            continue;
        };
        let Some((name, mut i)) = table_at(&st, into + 1) else {
            continue;
        };
        let is_migrations = name.eq_ignore_ascii_case(migrations::TABLE);
        if !is_migrations && !name.eq_ignore_ascii_case("settings") {
            continue;
        }
        let listed: Option<Vec<String>> = match group(&st, i) {
            Some((items, next)) => {
                i = next;
                Some(
                    items
                        .iter()
                        .map(|c| c.first().and_then(name_of).unwrap_or_default())
                        .collect(),
                )
            }
            None => None,
        };
        let cols = listed
            .or_else(|| {
                if is_migrations {
                    migrations_cols.clone()
                } else {
                    settings_cols.clone()
                }
            })
            .ok_or(Reason::RowBeforeTable)?;
        let pos = |c: &str| cols.iter().position(|x| x.eq_ignore_ascii_case(c));
        if !is_word(st.get(i), "VALUES") {
            return Err(Reason::RowUnreadable);
        }
        i += 1;
        while let Some((values, next)) = group(&st, i) {
            let at = |c: &str| {
                pos(c)
                    .and_then(|p| values.get(p))
                    .and_then(|v| string_value(v))
            };
            if is_migrations {
                dump.migrations
                    .push(at("name").ok_or(Reason::RowUnreadable)?);
            } else if at("key").ok_or(Reason::RowUnreadable)? == SITE_ID_KEY {
                dump.site_id = Some(at("value_json").ok_or(Reason::RowUnreadable)?);
            }
            i = next;
            if st.get(i) != Some(&Tok::Punct(b',')) {
                break;
            }
            i += 1;
        }
    }
    if migrations_cols.is_none() {
        return Err(Reason::NoMigrationsTable);
    }
    if settings_cols.is_none() {
        return Err(Reason::NoSettingsTable);
    }
    dump.counts = crate::dump::counts(text).ok_or(Reason::NoRowCounts)?;
    dump.sequences = crate::dump::sequence_marks(text);
    dump.reconciled = site_backup::reconciled(text);
    Ok(dump)
}

/// `2026-11-28T10:15:00Z` from a name starting `20261128T101500Z-`, as backups are named.
#[must_use]
pub fn date_from_name(name: &str) -> Option<String> {
    let s = name.get(..17)?;
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    (digits(0..8) && b[8] == b'T' && digits(9..15) && &s[15..17] == "Z-").then(|| {
        format!(
            "{}-{}-{}T{}:{}:{}Z",
            &s[0..4],
            &s[4..6],
            &s[6..8],
            &s[9..11],
            &s[11..13],
            &s[13..15]
        )
    })
}
