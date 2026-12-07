//! Splits a migration file into statements for `D1.batch`: `env.DB.exec` refuses plumblog's
//! files (comments, statements over several lines; decision 2026-12-07-self-update-drill).
//!
//! The end of a statement is found as SQLite's own `sqlite3_complete` finds it (complete.c):
//! a `;` outside quotes and comments ends it, except inside `CREATE [TEMP] TRIGGER ... END;`,
//! whose body only ends at a `;` that follows `END` right after a `;`.

/// A file that cannot be split: a quote opened on `line` (1-based) never closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unterminated {
    pub line: usize,
}

/// `sqlite3_complete`'s token classes (EXPLAIN is not needed: migrations never use it).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
    Semi,
    Ws,
    Other,
    Create,
    Temp,
    Trigger,
    End,
}

/// `sqlite3_complete`'s states, without EXPLAIN.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Between statements.
    Start,
    Normal,
    /// After `CREATE` (and `TEMP`), before anything else.
    Create,
    /// Inside a trigger body.
    Trigger,
    /// In a trigger body, right after a `;`.
    Semi,
    /// In a trigger body, `END` right after a `;`.
    End,
}

fn step(s: State, t: Token) -> State {
    use State as S;
    use Token as T;
    match (s, t) {
        (s, T::Ws) => s,
        (S::Start | S::Normal | S::Create | S::End, T::Semi) => S::Start,
        (S::Start, T::Create) | (S::Create, T::Temp) => S::Create,
        (S::Trigger | S::Semi, T::Semi) => S::Semi,
        (S::Semi, T::End) => S::End,
        (S::Create, T::Trigger) | (S::Trigger | S::Semi | S::End, _) => S::Trigger,
        (S::Start | S::Normal | S::Create, _) => S::Normal,
    }
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// The next token at `i`: its class and end.
fn token(src: &[u8], i: usize) -> Result<(Token, usize), Unterminated> {
    let line = || src[..i].split(|&b| b == b'\n').count();
    let find = |from: usize, close: u8| {
        src[from..]
            .iter()
            .position(|&b| b == close)
            .map(|p| from + p + 1)
    };
    let b = src[i];
    Ok(match b {
        b';' => (Token::Semi, i + 1),
        b if b.is_ascii_whitespace() => (Token::Ws, i + 1),
        b'-' if src.get(i + 1) == Some(&b'-') => {
            let end = find(i, b'\n').unwrap_or(src.len());
            (Token::Ws, end)
        }
        // An unclosed block comment runs to the end, as in SQLite.
        b'/' if src.get(i + 1) == Some(&b'*') => {
            let end = src[i + 2..]
                .windows(2)
                .position(|w| w == b"*/")
                .map_or(src.len(), |p| i + 2 + p + 2);
            (Token::Ws, end)
        }
        // A doubled quote inside closes and reopens: two tokens, same class, same result.
        b'\'' | b'"' | b'`' | b'[' => {
            let close = if b == b'[' { b']' } else { b };
            (
                Token::Other,
                find(i + 1, close).ok_or(Unterminated { line: line() })?,
            )
        }
        b if is_word_byte(b) => {
            let end = src[i..]
                .iter()
                .position(|&c| !is_word_byte(c))
                .map_or(src.len(), |p| i + p);
            let word = &src[i..end];
            let t = if word.eq_ignore_ascii_case(b"create") {
                Token::Create
            } else if word.eq_ignore_ascii_case(b"temp") || word.eq_ignore_ascii_case(b"temporary")
            {
                Token::Temp
            } else if word.eq_ignore_ascii_case(b"trigger") {
                Token::Trigger
            } else if word.eq_ignore_ascii_case(b"end") {
                Token::End
            } else {
                Token::Other
            };
            (t, end)
        }
        _ => (Token::Other, i + 1),
    })
}

/// The statements of `sql` in order, each from its first token to its last (comments before
/// it and the closing `;` left out; comments inside kept). Pieces with no token (blank,
/// comments only) are dropped. A last statement without `;` is kept, as `execute_batch`
/// runs it.
///
/// # Errors
/// [`Unterminated`]: a string or quoted name never closes.
pub fn split(sql: &str) -> Result<Vec<&str>, Unterminated> {
    let src = sql.as_bytes();
    let mut out = Vec::new();
    let mut state = State::Start;
    // Byte range of the current statement's tokens.
    let mut range: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < src.len() {
        let (t, end) = token(src, i)?;
        let next = step(state, t);
        if t == Token::Semi && next == State::Start {
            if let Some((a, b)) = range.take() {
                out.push(&sql[a..b]);
            }
        } else if t != Token::Ws {
            range = Some((range.map_or(i, |(a, _)| a), end));
        }
        state = next;
        i = end;
    }
    if let Some((a, b)) = range {
        out.push(&sql[a..b]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_statements_and_comments() {
        let sql = "-- head; not a statement\nCREATE TABLE a(x);\n\n/* b; */ INSERT INTO a\n\
                   VALUES (1) -- tail;\n;\n-- trailing only\n";
        assert_eq!(
            split(sql).unwrap(),
            ["CREATE TABLE a(x)", "INSERT INTO a\nVALUES (1)"]
        );
    }

    #[test]
    fn semicolons_in_strings_names_and_comments_do_not_split() {
        let sql = "INSERT INTO t VALUES ('a;b', 'it''s; ok');\n\
                   SELECT \"c;d\", `e;f`, [g;h] FROM t /* ; */;\n\
                   SELECT 1 -- ;\n;";
        let got = split(sql).unwrap();
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!(got[0], "INSERT INTO t VALUES ('a;b', 'it''s; ok')");
        assert_eq!(got[1], "SELECT \"c;d\", `e;f`, [g;h] FROM t");
        assert_eq!(got[2], "SELECT 1");
    }

    #[test]
    fn trigger_bodies_keep_their_semicolons() {
        let sql = "CREATE TRIGGER IF NOT EXISTS t AFTER INSERT ON a BEGIN\n  UPDATE b SET n = \
                   CASE WHEN 1 THEN 2 END;\n  INSERT INTO c VALUES ('END;');\nEND;\n\
                   CREATE TEMP TRIGGER u AFTER DELETE ON a BEGIN DELETE FROM b; end ;\
                   SELECT 2";
        let got = split(sql).unwrap();
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got[0].starts_with("CREATE TRIGGER IF NOT EXISTS t"));
        assert!(got[0].ends_with("VALUES ('END;');\nEND"), "{}", got[0]);
        assert_eq!(
            got[1],
            "CREATE TEMP TRIGGER u AFTER DELETE ON a BEGIN DELETE FROM b; end"
        );
        assert_eq!(got[2], "SELECT 2");
    }

    #[test]
    fn create_without_trigger_ends_at_its_semicolon() {
        let got = split("CREATE INDEX end_idx ON a(x); CREATE VIEW v AS SELECT 1;").unwrap();
        assert_eq!(
            got,
            ["CREATE INDEX end_idx ON a(x)", "CREATE VIEW v AS SELECT 1"]
        );
    }

    #[test]
    fn empty_and_comment_only_give_nothing() {
        assert!(split("").unwrap().is_empty());
        assert!(split("  ;; -- x\n/* y */ ;\n").unwrap().is_empty());
        // An unclosed block comment runs to the end.
        assert_eq!(split("SELECT 1; /* open").unwrap(), ["SELECT 1"]);
    }

    #[test]
    fn unclosed_quotes_are_refused_with_their_line() {
        assert_eq!(
            split("SELECT 1;\nSELECT 'x;"),
            Err(Unterminated { line: 2 })
        );
        assert_eq!(split("SELECT [x"), Err(Unterminated { line: 1 }));
        assert_eq!(split("SELECT \"x"), Err(Unterminated { line: 1 }));
    }
}
