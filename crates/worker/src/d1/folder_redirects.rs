use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{FolderRedirectStore, MAX_FOLDER_RULES, Redirect};

use super::{D1Store, Failure, bound, bump, bump_if, guard, int, text};

/// The reader's folder lookup: one primary-key probe per folder of the request (at most
/// `MAX_FOLDER_DEPTH`), the deepest folder winning.
fn find_sql(folders: usize) -> String {
    let marks = vec!["?"; folders].join(", ");
    format!(
        "SELECT from_prefix, to_path, created_at FROM redirect_prefixes \
         WHERE from_prefix IN ({marks}) ORDER BY length(from_prefix) DESC LIMIT 1"
    )
}

/// The cap, in the write itself, so two adds cannot pass it together: the rules other than
/// the one written (the deleted `replaces` is gone by then) leave room for it.
const ROOM_SQL: &str = "(SELECT count(*) FROM redirect_prefixes WHERE from_prefix <> ?) < ?";

const PUT_SQL: &str = "INSERT INTO redirect_prefixes (from_prefix, to_path, created_at) \
     VALUES (?, ?, ?) ON CONFLICT (from_prefix) DO UPDATE SET \
     to_path = excluded.to_path, created_at = excluded.created_at";

// The limit's text names the number without `format!` (smaller wasm): keep the two in step.
const _: () = assert!(MAX_FOLDER_RULES == 50);

fn limit() -> Error {
    Error::new(
        ErrorCode::RedirectLimit,
        "the site already has 50 folder redirects, the most it may",
    )
}

fn read(r: &mut super::Row) -> Result<Redirect> {
    Ok(Redirect {
        from_path: r.text()?,
        to_path: r.text()?,
        created_at: r.int()?,
    })
}

fn max_rules() -> worker::wasm_bindgen::JsValue {
    bound(i64::try_from(MAX_FOLDER_RULES).unwrap_or(i64::MAX))
}

impl FolderRedirectStore for D1Store {
    // 1 query, only on a would-be 404 whose exact lookup missed; none for a root path.
    async fn find_folder_redirect(&self, folders: &[&str]) -> Result<Option<Redirect>> {
        if folders.is_empty() {
            return Ok(None);
        }
        let params: Vec<_> = folders.iter().map(|f| text(f)).collect();
        let s = self.stmt("find_folder_redirect", &find_sql(folders.len()), &params)?;
        self.row(s).await?.map(|mut r| read(&mut r)).transpose()
    }

    async fn put_folder_redirect(
        &self,
        replaces: Option<&str>,
        folder: &str,
        to: &str,
        now: i64,
    ) -> Result<()> {
        let mut stmts = Vec::with_capacity(4);
        if let Some(old) = replaces {
            stmts.push(self.stmt(
                "put_folder_redirect_old",
                "DELETE FROM redirect_prefixes WHERE from_prefix = ?",
                &[text(old)],
            )?);
        }
        stmts.push(guard(
            self,
            "put_folder_redirect_room",
            ROOM_SQL,
            &[text(folder), max_rules()],
        )?);
        stmts.push(self.stmt(
            "put_folder_redirect",
            PUT_SQL,
            &[text(folder), text(to), int(now)?],
        )?);
        // Reader 404s depend on the rules.
        stmts.push(bump(self)?);
        match self.batch_guarded("put_folder_redirect", stmts).await {
            Ok(_) => Ok(()),
            Err(Failure::Guard) => Err(limit()),
            Err(Failure::Error(e)) => Err(e),
        }
    }

    async fn delete_folder_redirect(&self, folder: &str) -> Result<()> {
        let bump = bump_if(
            self,
            "EXISTS (SELECT 1 FROM redirect_prefixes WHERE from_prefix = ?)",
            &[text(folder)],
        )?;
        let del = self.stmt(
            "delete_folder_redirect",
            "DELETE FROM redirect_prefixes WHERE from_prefix = ?",
            &[text(folder)],
        )?;
        self.batch("delete_folder_redirect", vec![bump, del])
            .await
            .map(drop)
    }

    // 1 query over at most MAX_FOLDER_RULES rows.
    async fn list_folder_redirects(&self) -> Result<Vec<Redirect>> {
        let s = self.stmt(
            "list_folder_redirects",
            "SELECT from_prefix, to_path, created_at FROM redirect_prefixes \
             ORDER BY from_prefix LIMIT ?",
            &[max_rules()],
        )?;
        self.rows(s).await?.iter_mut().map(read).collect()
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::{PUT_SQL, ROOM_SQL, find_sql};

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "sql"))
            .collect();
        files.sort();
        for f in files {
            c.execute_batch(&std::fs::read_to_string(&f).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        }
        c
    }

    fn plan(c: &Connection, sql: &str, n: usize) -> String {
        let args: Vec<String> = (0..n).map(|i| format!("/f{i}/")).collect();
        let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let rows: Vec<String> = st
            .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.join("\n")
    }

    /// The reader's probe must stay on the primary key whatever the table holds: D1 runs no
    /// ANALYZE, so this plan is D1's.
    #[test]
    fn the_folder_lookup_probes_the_primary_key() {
        let c = db();
        for i in 0..50 {
            c.execute(
                "INSERT INTO redirect_prefixes VALUES (?, '/', 0)",
                [format!("/old{i}/")],
            )
            .unwrap();
        }
        let p = plan(&c, &find_sql(8), 8);
        println!("{p}");
        assert!(
            p.contains("SEARCH redirect_prefixes USING PRIMARY KEY (from_prefix=?)"),
            "{p}"
        );
        assert!(!p.contains("SCAN redirect_prefixes"), "{p}");
    }

    #[test]
    fn the_deepest_folder_wins_and_the_cap_holds() {
        let c = db();
        c.execute_batch(
            "INSERT INTO redirect_prefixes VALUES ('/a/', '/x/*', 0), ('/a/b/', '/y/*', 0)",
        )
        .unwrap();
        let got: String = c
            .query_row(&find_sql(2), ["/a/b/", "/a/"], |r| r.get(0))
            .unwrap();
        assert_eq!(got, "/a/b/");
        let room = |folder: &str, max: i64| -> bool {
            c.query_row(&format!("SELECT {ROOM_SQL}"), (folder, max), |r| r.get(0))
                .unwrap()
        };
        assert!(room("/c/", 3), "a third rule fits under 3");
        assert!(!room("/c/", 2), "a third rule does not fit under 2");
        assert!(room("/a/", 2), "an edit of a stored rule always fits");
        c.execute(PUT_SQL, ("/a/", "/z", 5)).unwrap();
        let (to, at): (String, i64) = c
            .query_row(
                "SELECT to_path, created_at FROM redirect_prefixes WHERE from_prefix = '/a/'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((to.as_str(), at), ("/z", 5));
        let bad = c.execute("INSERT INTO redirect_prefixes VALUES ('/', '/', 0)", []);
        assert!(bad.is_err(), "the root is no folder");
    }
}
