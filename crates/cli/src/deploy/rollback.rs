use super::open::record;
use super::{
    ApiError, Call, Client, Code, Context, Database, Endpoint, Event, EventKind, Failure, Lock,
    OLD_SECRETS, OldKeys, RollbackOptions, RollbackRecord, Run, Runtime, Site, ThemeWant, Value,
    Write, active_version, at_ms, code_of, deploy_version, deploy_with_its_secrets, key,
    log_events, malformed, migrations, open, printable, push_capped, request_id, setup, smoke,
    smoke_url, state, str_at, targets, utc,
};

/// Deployable versions, newest first (wrangler `fetchDeployableVersions`:
/// `GET .../versions?deployable=true`, `result.items[].id`).
pub(crate) fn recent_versions(client: &Client, worker: &str) -> Result<Vec<String>, ApiError> {
    let r = client.call(
        &Call::new(Endpoint::VersionList)
            .param("script_name", worker.to_string())
            .query("deployable", "true"),
    )?;
    Ok(r.get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| str_at(i, "id").map(str::to_string))
                .collect()
        })
        .unwrap_or_default())
}

/// `blog rollback`: a code rollback (`--to`, else the last deploy's previous version) or a
/// database restore (`--db <bookmark> --yes`).
///
/// # Errors
/// [`Failure`] with a stable code.
pub fn rollback(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &RollbackOptions,
    cx: &Context,
    rt: &Runtime,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    if let Some(b) = &opts.db
        && !opts.yes
    {
        return Err(Failure::new(
            Code::RollbackDbUnconfirmed,
            cx.text,
            key!("cli.error.rollback_db_unconfirmed"),
            &[("bookmark", printable(b))],
        ));
    }
    let lock = Lock::take(cx)?;
    let (st, site) = open(client, account_id, cx, out)?;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    let old_keys = match &opts.db {
        Some(b) => restore_db(&mut run, &site, b, opts.clear_failed_migration).map(|()| false),
        None => rollback_code(&mut run, &site, opts, rt),
    }?;
    drop(lock);
    if old_keys {
        // The version's own token may be revoked by now. Cloudflare may take none before the
        // next `blog deploy`: then that is said.
        crate::one_token::sync(client, account_id, cx, out);
    }
    Ok(())
}

/// Records that may be what serves now: their `previous` is the default rollback target.
pub(crate) const CURRENT_OUTCOMES: &[&str] =
    &["deployed", "deployed_cron_failed", "deploy_uncertain"];

/// `--to` (one of the script's recent versions) or the previous version of the newest record
/// that may be serving; never the setup placeholder.
/// With the target, where it keeps its data when that is not where the blog's is now; only an
/// explicit `--to` may go there.
fn rollback_target(
    run: &Run,
    site: &Site,
    to: Option<&str>,
) -> Result<(String, Option<Site>), Failure> {
    let cx = run.cx;
    let client = run.client;
    let target = match to {
        Some(v) => {
            let recent = recent_versions(client, &site.worker).map_err(|e| run.api(&e))?;
            if !recent.iter().any(|r| r == v) {
                let shown: Vec<String> = recent.iter().take(5).cloned().collect();
                return Err(Failure::new(
                    Code::RollbackVersionUnknown,
                    cx.text,
                    key!("cli.error.rollback_version_unknown"),
                    &[("version", printable(v)), ("list", shown.join(", "))],
                ));
            }
            let other = version_data(run, site, v)?;
            return Ok((v.to_string(), other));
        }
        None => run
            .state
            .deploys
            .iter()
            .rev()
            .find(|d| CURRENT_OUTCOMES.contains(&d.outcome.as_str()) && d.previous.is_some())
            .and_then(|d| d.previous.clone())
            .ok_or_else(|| {
                Failure::new(
                    Code::RollbackNoRecord,
                    cx.text,
                    key!("cli.error.rollback_no_record"),
                    &[("path", state::path(cx.dir).display().to_string())],
                )
            })?,
    };
    refuse_placeholder(run, site, &target)?;
    Ok((target, None))
}

/// Never the setup placeholder, nor a version bound to another database or bucket than the
/// blog's: it would show that one's posts, or none, and pass its check.
pub(crate) fn refuse_placeholder(run: &Run, site: &Site, target: &str) -> Result<(), Failure> {
    let Some(other) = version_data(run, site, target)? else {
        return Ok(());
    };
    Err(Failure::new(
        Code::RollbackOtherData,
        run.cx.text,
        key!("cli.error.rollback_other_data"),
        &other_data(site, &other, target),
    ))
}

fn other_data(site: &Site, other: &Site, target: &str) -> [(&'static str, String); 3] {
    let names = |s: &Site| printable(&format!("{}, {}", s.db_id, s.bucket));
    [
        ("version", target.to_string()),
        ("theirs", names(other)),
        ("ours", names(site)),
    ]
}

/// The site with the version's own database and bucket, if they are not the blog's. Refuses the
/// setup placeholder: every secret put or delete makes a new version of its code, so the
/// recorded id is not enough; any version without `DB` is one (`blog deploy` always binds it).
fn version_data(run: &Run, site: &Site, target: &str) -> Result<Option<Site>, Failure> {
    let bindings = version_bindings(run.client, &site.worker, target).map_err(|e| run.api(&e))?;
    let placeholder = run.state.placeholder_version.as_deref() == Some(target);
    let Some(db_id) = setup::d1_binding(&bindings).filter(|_| !placeholder) else {
        return Err(Failure::new(
            Code::RollbackPlaceholder,
            run.cx.text,
            key!("cli.error.rollback_placeholder"),
            &[("version", target.to_string())],
        ));
    };
    let bucket = setup::bucket_binding(&bindings).unwrap_or_else(|| site.bucket.clone());
    if db_id == site.db_id && bucket == site.bucket {
        return Ok(None);
    }
    let mut other = Site {
        bucket,
        ..site.clone()
    };
    if db_id != site.db_id {
        let found = setup::database_by_id(run.client, &db_id).map_err(|e| run.api(&e))?;
        let Some(found) = found else {
            return Err(data_gone(run, target, &db_id));
        };
        other.db_name = found.name;
        other.db_id = db_id;
    }
    if other.bucket != site.bucket && !setup::bucket_exists(run, &other.bucket)? {
        return Err(data_gone(run, target, &other.bucket));
    }
    Ok(Some(other))
}

fn data_gone(run: &Run, target: &str, id: &str) -> Failure {
    Failure::new(
        Code::RollbackOtherData,
        run.cx.text,
        key!("cli.error.rollback_data_gone"),
        &[("version", target.to_string()), ("id", printable(id))],
    )
}

/// A version's bindings (`result.resources.bindings`).
pub(crate) fn version_bindings(
    client: &Client,
    worker: &str,
    version: &str,
) -> Result<Vec<Value>, ApiError> {
    let v = client.call(
        &Call::new(Endpoint::VersionGet)
            .param("script_name", worker.to_string())
            .param("version_id", version.to_string()),
    )?;
    v.get("resources")
        .and_then(|r| r.get("bindings"))
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| malformed(Endpoint::VersionGet, "no resources.bindings"))
}

/// deploy's `--allow-older` guard for a rollback target: the migrations its bundle had (from
/// its deploy record, or of the one whose code it runs) must include every one the database ran. No record: unknown, so
/// refused too. With `allow`, a warning instead.
pub(super) fn check_target_not_older(
    run: &mut Run,
    site: &Site,
    target: &str,
    allow: bool,
) -> Result<(), Failure> {
    let cx = run.cx;
    let known = code_of(run, &site.worker, target)
        .map_err(|e| run.api(&e))?
        .and_then(|d| d.bundle_migrations);
    let (k, args): (_, Vec<(&str, String)>) = match known {
        None => (
            if allow {
                key!("cli.rollback.unknown_allowed")
            } else {
                key!("cli.error.rollback_unrecorded")
            },
            vec![("version", target.to_string())],
        ),
        Some(had) => {
            let db = Database::new(run.client, site.db_id.clone());
            let ran = migrations::recorded(&db).map_err(|e| run.api(&e))?;
            let missing: Vec<String> = ran
                .iter()
                .filter(|m| !had.contains(m))
                .map(|m| printable(m))
                .collect();
            if missing.is_empty() {
                return Ok(());
            }
            (
                if allow {
                    key!("cli.rollback.older_allowed")
                } else {
                    key!("cli.error.rollback_older")
                },
                vec![
                    ("version", target.to_string()),
                    ("list", missing.join(", ")),
                ],
            )
        }
    };
    if allow {
        run.line(k, &args);
        return Ok(());
    }
    Err(Failure::new(Code::RollbackOlder, cx.text, k, &args))
}

pub(super) fn rollback_code(
    run: &mut Run,
    site: &Site,
    opts: &RollbackOptions,
    rt: &Runtime,
) -> Result<bool, Failure> {
    smoke_url(&site.origin, rt, run.cx.text)?;
    let (target, other) = rollback_target(run, site, opts.to.as_deref())?;
    let Some(other) = other else {
        return go_back(run, site, target, opts, rt);
    };
    run.line(
        key!("cli.rollback.other_data_allowed"),
        &other_data(site, &other, &target),
    );
    // Its migrations and its log are in its own database, the blog's from now on.
    let old_keys = go_back(run, &other, target, opts, rt)?;
    record(run, &other)?;
    Ok(old_keys)
}

/// [`go_back`] for a theme's rollback, which never brings old secret values back.
pub(crate) fn rollback_to(
    run: &mut Run,
    site: &Site,
    target: String,
    allow_older: bool,
    rt: &Runtime,
) -> Result<(), Failure> {
    let opts = RollbackOptions {
        allow_older,
        ..RollbackOptions::default()
    };
    go_back(run, site, target, &opts, rt).map(drop)
}

/// Deploys the target of a rollback. True when its secrets have other values than the live
/// ones, which only `--allow-old-keys` accepts.
fn switch_back(
    run: &mut Run,
    site: &Site,
    target: &str,
    current: &str,
    opts: &RollbackOptions,
) -> Result<bool, Failure> {
    let refused = match deploy_version(run.client, &site.worker, target, false) {
        Err(e) if e.has_code(OLD_SECRETS) => e,
        done => return done.map(|()| false).map_err(|e| run.api(&e)),
    };
    if opts.old_keys == OldKeys::Refuse {
        let older = if opts.allow_older {
            " --allow-older"
        } else {
            ""
        };
        let command = format!("blog rollback --to {target} --allow-old-keys{older}");
        return Err(Failure::new(
            Code::RollbackOldKeys,
            run.cx.text,
            key!("cli.error.rollback_old_keys"),
            &[("version", target.to_string()), ("command", command)],
        ));
    }
    let names = |v: &str| {
        let all = version_bindings(run.client, &site.worker, v).map_err(|e| run.api(&e))?;
        let secrets = all.iter().filter(|b| b["type"] == "secret_text");
        Ok(secrets
            .filter_map(|b| str_at(b, "name").map(str::to_string))
            .collect::<Vec<_>>())
    };
    let now = names(current)?;
    let mut both = names(target)?;
    // The token is stored again right after, or said not to be.
    both.retain(|n| now.contains(n) && n != plumblog_model::CLOUDFLARE_TOKEN);
    // Cloudflare may name the ones that differ.
    let said = refused.message(run.cx.text);
    if both.iter().any(|n| said.contains(n.as_str())) {
        both.retain(|n| said.contains(n.as_str()));
    }
    deploy_version(run.client, &site.worker, target, true).map_err(|e| run.api(&e))?;
    let names = both.iter().map(|n| printable(n)).collect::<Vec<_>>();
    if !names.is_empty() {
        run.line(
            key!("cli.rollback.old_keys"),
            &[("version", target.to_string()), ("names", names.join(", "))],
        );
    }
    Ok(true)
}

/// Deploys `target` (an earlier version, not a placeholder) after deploy's migration guard,
/// checks it, and goes back to the version from before if the check fails. True as
/// [`switch_back`].
fn go_back(
    run: &mut Run,
    site: &Site,
    target: String,
    opts: &RollbackOptions,
    rt: &Runtime,
) -> Result<bool, Failure> {
    let cx = run.cx;
    let client = run.client;
    check_target_not_older(run, site, &target, opts.allow_older)?;
    let targets = targets(run, site, rt)?;
    let current = active_version(client, &site.worker).map_err(|e| run.api(&e))?;
    let old_keys = switch_back(run, site, &target, &current, opts)?;
    run.line(
        key!("cli.rollback.deployed"),
        &[("version", target.clone()), ("previous", current.clone())],
    );
    let smoked = smoke(run, &targets, &target, ThemeWant::Any, rt).map(drop);
    // A target that fails its check goes away again: the version from before serves.
    let restored = smoked
        .as_ref()
        .err()
        .map(|_| deploy_with_its_secrets(run, &site.worker, &current));
    let (at, _) = utc(cx.now_ms);
    let record = RollbackRecord {
        at,
        kind: "version".into(),
        to: target.clone(),
        previous: Some(current.clone()),
        smoke: Some(match (&smoked, &restored) {
            (Ok(()), _) => "passed".into(),
            (Err(s), Some(Ok(()))) => format!("{}; back to previous", s.record()),
            (Err(s), _) => s.record(),
        }),
        outcome: None,
    };
    let saved = run.update(|s| push_capped(&mut s.rollbacks, record));
    let db = Database::new(client, site.db_id.clone());
    let event = Event::new(
        EventKind::Deploy,
        request_id("rollback", cx.now_ms),
        at_ms(cx),
    )
    .subject(&format!("rollback to {target} (was {current})"))
    .field("smoke", if smoked.is_ok() { "passed" } else { "failed" });
    log_events(run, &db, &[event]);
    let Err(seen) = smoked else {
        return saved.map(|()| old_keys);
    };
    let words = seen.words(cx.text, &target);
    Err(match restored {
        Some(Ok(())) => Failure::new(
            Code::SmokeFailed,
            cx.text,
            key!("cli.error.rollback_smoke_restored"),
            &[("version", target), ("seen", words), ("previous", current)],
        ),
        Some(Err(e)) => Failure::new(
            Code::SmokeFailed,
            cx.text,
            key!("cli.error.rollback_smoke_failed"),
            &[
                ("version", target),
                ("seen", words),
                ("previous", current),
                ("error", e.message(cx.text)),
            ],
        ),
        // `restored` is None only when the check passed, which returned above.
        None => Failure::new(
            Code::Internal,
            cx.text,
            key!("cli.error.internal"),
            &[("detail", "rollback state".to_string())],
        ),
    })
}

/// Time Travel restore, bookmark as a query parameter (wrangler 4.160.0
/// `d1 time-travel restore`). Overwrites the database and cancels running queries.
/// <https://developers.cloudflare.com/api/resources/d1/subresources/database/subresources/time_travel/methods/restore/>
pub(super) fn restore_db(
    run: &mut Run,
    site: &Site,
    bookmark: &str,
    clear: bool,
) -> Result<(), Failure> {
    let cx = run.cx;
    let client = run.client;
    let call = Call::new(Endpoint::D1Restore)
        .param("database_id", site.db_id.clone())
        .query("bookmark", bookmark.to_string());
    let r = client.call(&call).map_err(|e| run.api(&e))?;
    let previous = str_at(&r, "previous_bookmark").map(str::to_string);
    // Said before anything else can fail: the restore is done and must not be repeated.
    run.line(
        key!("cli.rollback.restored"),
        &[("bookmark", bookmark.to_string())],
    );
    match &previous {
        Some(p) => run.line(key!("cli.rollback.undo"), &[("previous", p.clone())]),
        None => run.line(key!("cli.rollback.undo_unknown"), &[]),
    }
    // Only the failed migration's own bookmark (or an explicit flag) undoes it.
    let mut clear_failed = false;
    if let Some(f) = run.state.migrations.failed.clone() {
        if f.bookmark == bookmark || clear {
            clear_failed = true;
            run.line(key!("cli.rollback.failed_cleared"), &[("name", f.name)]);
        } else {
            run.line(
                key!("cli.rollback.failed_kept"),
                &[("name", f.name), ("bookmark", f.bookmark)],
            );
        }
    }
    let (at, _) = utc(cx.now_ms);
    let record = RollbackRecord {
        at,
        kind: "database".into(),
        to: bookmark.to_string(),
        previous: previous.clone(),
        smoke: None,
        outcome: None,
    };
    let db = Database::new(client, site.db_id.clone());
    // What the restored database records; a failed read keeps the old list (setup and
    // deploy read the database again anyway).
    let names = migrations::recorded(&db).ok();
    let saved = run.update(|s| {
        if clear_failed {
            s.migrations.failed = None;
        }
        push_capped(&mut s.rollbacks, record);
        if let Some(n) = names {
            s.migrations.applied = n;
        }
    });
    if let Err(f) = saved {
        return Err(Failure::new(
            Code::StateUnwritable,
            cx.text,
            key!("cli.error.restore_unsaved"),
            &[("bookmark", bookmark.to_string()), ("error", f.message)],
        ));
    }
    let event = Event::new(
        EventKind::Migration,
        request_id("restore", cx.now_ms),
        at_ms(cx),
    )
    .subject(&format!(
        "database restored to {bookmark} (undo: {})",
        previous.as_deref().unwrap_or("-")
    ));
    log_events(run, &db, &[event]);
    Ok(())
}
