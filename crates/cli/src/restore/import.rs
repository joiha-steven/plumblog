//! The import step of a restore: the upload, D1's ingest call, the poll and the count checks after it.

use super::{
    Bundle, CREDENTIAL_RESET, Call, Clock, Code, Database, Dump, Endpoint, Failure, IMPORT_BUDGET,
    Options, POLL_WAIT, Run, SELF_PRUNING, SITE_ID_KEY, Site, Stopped, UPLOAD_TIMEOUT, Value, api,
    base_override_ok, d1, fail, ident, import_failed, json, key, md5_hex, migrations, plain_agent,
    printable, reply_words, setup, stopped, str_at, uncertain, upload_failed, upload_mismatch,
};

/// Why the upload failed; each is a sentence in `locales/` (`cli.restore.reason_upload_*`).
pub(super) enum UploadFailure {
    NotHttps,
    NoReply,
    Status(u16),
    /// The HTTP client's own message (never holding the URL): raw detail, not prose.
    Other(String),
}

impl UploadFailure {
    fn render(&self, run: &Run) -> String {
        match self {
            Self::NotHttps => run.t(key!("cli.restore.reason_upload_not_https"), &[]),
            Self::NoReply => run.t(key!("cli.restore.reason_upload_no_reply"), &[]),
            Self::Status(s) => run.t(
                key!("cli.restore.reason_upload_status"),
                &[("status", s.to_string())],
            ),
            Self::Other(s) => s.clone(),
        }
    }
}

/// `PUT`s the bytes to the presigned URL: no token or other credentials, HTTPS only (plain
/// HTTP only to a loopback test server), no redirects. Returns the reply's `ETag` without
/// quotes. The URL is a bearer link, so errors never include it.
pub(super) fn upload(url: &str, body: &[u8], local: bool) -> Result<Option<String>, UploadFailure> {
    let loopback = base_override_ok(url.split(['?', '#']).next().unwrap_or(""));
    if !(url.starts_with("https://") || local && loopback) {
        return Err(UploadFailure::NotHttps);
    }
    let resp = plain_agent(local, UPLOAD_TIMEOUT, 0)
        .put(url)
        .send(body)
        .map_err(|e| {
            let s = e.to_string();
            if s.contains(url) {
                UploadFailure::NoReply
            } else {
                UploadFailure::Other(s)
            }
        })?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(UploadFailure::Status(status));
    }
    Ok(resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().trim_matches('"').to_string()))
}

/// Upload and import `sql`; returns the final reply. Each failure says whether the database
/// may have changed.
pub(super) fn import_call(site: &Site, body: Value) -> Call {
    Call::new(Endpoint::D1Import)
        .param("database_id", site.db_id.clone())
        .json(body)
}

pub(crate) fn import(
    run: &mut Run,
    site: &Site,
    clock: &dyn Clock,
    sql: &[u8],
    undo: &str,
) -> Result<Value, Stopped> {
    let etag = md5_hex(sql);
    let call = |body: Value| import_call(site, body);
    let init = match run
        .client
        .call(&call(json!({"action": "init", "etag": etag})))
    {
        Ok(r) => r,
        // Without an upload this init may itself have started an import of a file uploaded
        // before (wrangler: "File already uploaded. Processing.").
        Err(e) if e.code() == Code::NetworkWriteUncertain => {
            return Err(uncertain(run, undo, e.message(run.cx.text)));
        }
        Err(e) => return Err(api("failed", run, &e)),
    };
    let mut hide = String::new();
    let reply = if let Some(url) = str_at(&init, "upload_url") {
        hide = url.to_string();
        let filename = str_at(&init, "filename").unwrap_or_default().to_string();
        run.line(
            key!("cli.restore.uploading"),
            &[("bytes", sql.len().to_string())],
        );
        let got = upload(url, sql, run.client.is_local()).map_err(|failure| {
            let reason = failure.render(run);
            upload_failed(run, reason)
        })?;
        if !got
            .as_deref()
            .is_some_and(|g| g.eq_ignore_ascii_case(&etag))
        {
            let shown = printable(got.as_deref().unwrap_or("-"));
            return Err(upload_mismatch(run, &shown, &etag));
        }
        run.line(key!("cli.restore.importing"), &[]);
        // From here the import may be running: every failure is "may have been applied".
        run.client
            .call(&call(
                json!({"action": "ingest", "filename": filename, "etag": etag}),
            ))
            .map_err(|e| uncertain(run, undo, e.message(run.cx.text)))?
    } else {
        run.line(key!("cli.restore.importing"), &[]);
        init
    };
    poll(run, site, clock, reply, &hide, undo)
}

/// Polls until `complete` or `error`, within [`IMPORT_BUDGET`] (wrangler `pollUntilComplete`:
/// `{action: "poll", current_bookmark: at_bookmark}`). `hide`: the upload URL.
pub(super) fn poll(
    run: &mut Run,
    site: &Site,
    clock: &dyn Clock,
    mut reply: Value,
    hide: &str,
    undo: &str,
) -> Result<Value, Stopped> {
    let started = clock.elapsed();
    loop {
        let words = || reply_words(run, &reply, hide);
        if reply.get("success").and_then(Value::as_bool) == Some(false)
            || str_at(&reply, "status") == Some("error")
        {
            return Err(import_failed(run, undo, words()));
        }
        if str_at(&reply, "status") == Some("complete") {
            return Ok(reply);
        }
        if clock.elapsed().saturating_sub(started) > IMPORT_BUDGET {
            let detail = run.t(
                key!("cli.restore.import_timeout"),
                &[("minutes", (IMPORT_BUDGET.as_secs() / 60).to_string())],
            );
            return Err(uncertain(run, undo, detail));
        }
        clock.sleep(POLL_WAIT);
        let at = str_at(&reply, "at_bookmark")
            .unwrap_or_default()
            .to_string();
        reply = run
            .client
            .call(&import_call(
                site,
                json!({"action": "poll", "current_bookmark": at}),
            ))
            .map_err(|e| uncertain(run, undo, e.message(run.cx.text)))?;
    }
}

/// Right after the import: every table holds at least the rows the dump wrote. Fewer (a
/// statement D1 skipped, a cut upload) is a mismatch, reported with the undo command; more
/// is the live site writing meanwhile (comments, sessions, the rate limiter, the log).
pub(super) fn check_counts(
    run: &mut Run,
    db: &Database,
    (counts, reconciled): (&[(String, u64)], &[String]),
    (deleted, other_site): (Option<&[(String, u64)]>, bool),
    undo: &str,
) -> Result<(), Stopped> {
    // The import's own reset deleted rows the dump wrote: subtract them, or, when its log row
    // cannot be read, only warn for the tables it touches (`two_step` only for another site's
    // backup, the one restore that deletes it).
    let extra = if other_site {
        super::reset::OTHER_SITE_RESET
    } else {
        &[]
    };
    let expected = |t: &str, want: u64| match deleted {
        Some(d) => want.saturating_sub(d.iter().find(|(x, _)| x == t).map_or(0, |(_, n)| *n)),
        None => want,
    };
    let lenient = |t: &str| {
        SELF_PRUNING.contains(&t)
            || (deleted.is_none() && CREDENTIAL_RESET.iter().chain(extra).any(|(x, _)| *x == t))
    };
    let (mut pruned, mut dropped) = (Vec::new(), Vec::new());
    for chunk in counts.chunks(50) {
        let cols: Vec<String> = chunk
            .iter()
            .enumerate()
            .map(|(i, (t, _))| format!("(SELECT count(*) FROM {}) AS c{i}", ident(t)))
            .collect();
        let row = db
            .rows(&format!("SELECT {}", cols.join(", ")), &[])
            .map_err(|e| uncertain(run, undo, e.to_string()))?;
        let row = row.first().cloned().unwrap_or_default();
        let mut wrong = Vec::new();
        for (i, (t, want)) in chunk.iter().enumerate() {
            let got = row.get(&format!("c{i}")).and_then(Value::as_u64);
            let want = expected(t, *want);
            if got.is_some_and(|g| g >= want) {
                continue;
            }
            let shown = format!(
                "{t} {want} -> {}",
                got.map_or_else(|| "?".into(), |g| g.to_string())
            );
            if got.is_some() && lenient(t) {
                pruned.push(shown);
            } else if got.is_some() && reconciled.iter().any(|r| r == t) {
                // The plugin's cleanup removed children whose parent was gone (spec #658).
                dropped.push(shown);
            } else {
                wrong.push(shown);
            }
        }
        if !wrong.is_empty() {
            let tables = printable(&wrong.join(", "));
            let failure = fail(
                run,
                Code::RestoreCountMismatch,
                key!("cli.error.restore_count_mismatch"),
                &[("tables", tables.clone()), ("undo", undo.to_string())],
            );
            return Err(stopped("count_mismatch", failure, tables));
        }
    }
    if !pruned.is_empty() {
        run.line(
            key!("cli.restore.counts_pruned"),
            &[("tables", printable(&pruned.join(", ")))],
        );
    }
    if !dropped.is_empty() {
        run.line(
            key!("cli.restore.counts_reconciled"),
            &[("tables", printable(&dropped.join(", ")))],
        );
    }
    run.line(
        key!("cli.restore.counts_ok"),
        &[
            ("tables", counts.len().to_string()),
            ("rows", counts.iter().map(|c| c.1).sum::<u64>().to_string()),
        ],
    );
    Ok(())
}

/// After the import: the bundle's migrations the backup lacks, then the cache version, set
/// above `floor`.
pub(super) fn after_import(
    run: &mut Run,
    db: &Database,
    reply: &Value,
    floor: i64,
    mark: &str,
) -> Result<(), Stopped> {
    let result = reply.get("result").cloned().unwrap_or_default();
    run.line(
        key!("cli.restore.imported"),
        &[
            (
                "queries",
                result
                    .get("num_queries")
                    .map_or_else(|| "?".into(), ToString::to_string),
            ),
            (
                "bookmark",
                printable(str_at(&result, "final_bookmark").unwrap_or("-")),
            ),
        ],
    );
    let as_failed = |f: Failure| {
        let detail = f.message.clone();
        stopped("migration_failed", f, detail)
    };
    // The file replaced a half-migrated database too, so a recorded failure no longer
    // describes it.
    let names = migrations::recorded(db).map_err(|e| api("migration_failed", run, &e))?;
    let failed = run.state.migrations.failed.clone();
    run.update(|s| {
        s.migrations.failed = None;
        s.migrations.applied = names;
    })
    .map_err(as_failed)?;
    if let Some(f) = failed {
        run.line(key!("cli.rollback.failed_cleared"), &[("name", f.name)]);
    }
    setup::apply_migrations_undoing_to(run, db, false, Some(mark)).map_err(as_failed)?;
    d1::bump_content_version_above(db, floor).map_err(|e| api("restored", run, &e))
}

/// Step 2, read only: the database is ours, the backup is this site's (or `--allow-other-site`)
/// and not newer than the code. Returns the bundle's migrations the backup lacks and the
/// content version now.
pub(super) fn check_live(
    run: &mut Run,
    db: &Database,
    dump: &Dump,
    b: &Bundle,
    opts: &Options,
    shown: &str,
) -> Result<(Vec<String>, Option<i64>, bool), Failure> {
    migrations::check_ours(db).map_err(|e| setup::migration_error(run, e))?;
    let live_id = d1::settings(db, &[SITE_ID_KEY])
        .map_err(|e| run.api(&e))?
        .into_iter()
        .next()
        .map(|(_, v)| v);
    let other_site = dump.site_id.is_none() || dump.site_id != live_id;
    if other_site {
        let args = [
            ("path", shown.to_string()),
            ("theirs", printable(dump.site_id.as_deref().unwrap_or("-"))),
            ("ours", printable(live_id.as_deref().unwrap_or("-"))),
        ];
        if !opts.allow_other_site {
            return Err(fail(
                run,
                Code::RestoreOtherSite,
                key!("cli.error.restore_other_site"),
                &args,
            ));
        }
        run.line(key!("cli.restore.other_site_allowed"), &args);
    }
    let unknown: Vec<String> = dump
        .migrations
        .iter()
        .filter(|m| !b.migrations.iter().any(|x| &x.name == *m))
        .map(|m| printable(m))
        .collect();
    if !unknown.is_empty() {
        return Err(fail(
            run,
            Code::RestoreBackupNewer,
            key!("cli.error.restore_backup_newer"),
            &[("path", shown.to_string()), ("list", unknown.join(", "))],
        ));
    }
    let pending: Vec<String> = b
        .migrations
        .iter()
        .filter(|m| !dump.migrations.contains(&m.name))
        .map(|m| m.name.clone())
        .collect();
    let version_before = d1::content_version(db).map_err(|e| run.api(&e))?;
    Ok((pending, version_before, other_site))
}
