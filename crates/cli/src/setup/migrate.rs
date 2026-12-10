use super::{
    Code, Database, FailedMigration, Failure, ROLLBACK_COMMAND, Run, excerpt_auto, key, listing,
    migration_error, migrations, state, tag_keys, taxon_counts,
};

/// Part of applying migrations: every tag's sort key made equal to its name's, which SQL
/// cannot compute, on every run (one read per tag, no write when all match), so the step ends
/// with every key right, including empty or stale ones an older Worker left.
pub(super) fn sync_tag_keys(
    run: &mut Run,
    db: &Database,
    recorded: &[String],
) -> Result<(), Failure> {
    if !recorded.iter().any(|m| m == tag_keys::MIGRATION) {
        return Ok(());
    }
    let done = tag_keys::sync(db, |_| {}).map_err(|e| run.api(&e))?;
    if done.written > 0 {
        run.line(
            key!("cli.setup.tag_keys_written"),
            &[("count", done.written.to_string())],
        );
    }
    Ok(())
}

/// Part of applying migrations: the per-language tag and series counters (migration 0016)
/// made equal to a recount, on every run (one request per 500 tags or series, no row written
/// when all match). Their triggers missing stops the run before any code is uploaded: the
/// counters would drift on the next write.
pub(super) fn sync_taxon_counts(
    run: &mut Run,
    db: &Database,
    recorded: &[String],
) -> Result<(), Failure> {
    if !recorded.iter().any(|m| m == taxon_counts::MIGRATION) {
        return Ok(());
    }
    let done = taxon_counts::sync(db, |_, _| {}).map_err(|e| match e {
        taxon_counts::Error::Api(e) => run.api(&e),
        taxon_counts::Error::MissingTriggers(names) => Failure::new(
            Code::CountTriggersMissing,
            run.cx.text,
            key!("cli.error.count_triggers_missing"),
            &[("names", names.join(", "))],
        ),
    })?;
    if done.written > 0 {
        run.line(
            key!("cli.setup.taxon_counts_written"),
            &[("count", done.written.to_string())],
        );
    }
    Ok(())
}

/// Part of applying migrations: the reader listings (migration 0019) made equal to their
/// derivation, on every run (two requests per 500 translation groups and one for the counters,
/// no row written when all match). Their triggers missing stops the run before any code is
/// uploaded: the listings would drift on the next write.
pub(super) fn sync_listing(
    run: &mut Run,
    db: &Database,
    recorded: &[String],
) -> Result<(), Failure> {
    if !recorded.iter().any(|m| m == listing::MIGRATION) {
        return Ok(());
    }
    let frozen = recorded.iter().any(|m| m == listing::FROZEN_MIGRATION);
    let strict = recorded.iter().any(|m| m == listing::FALLBACKS_MIGRATION);
    let done = listing::sync(db, frozen, strict, |_| {}).map_err(|e| match e {
        listing::Error::Api(e) => run.api(&e),
        listing::Error::MissingTriggers(names) => Failure::new(
            Code::ListingTriggersMissing,
            run.cx.text,
            key!("cli.error.listing_triggers_missing"),
            &[("names", names.join(", "))],
        ),
    })?;
    if done.written > 0 {
        run.line(
            key!("cli.setup.listing_written"),
            &[("count", done.written.to_string())],
        );
    }
    Ok(())
}

/// Part of applying migrations: every post whose excerpt is not yet known to be written or
/// automatic gets decided from its stored Markdown (`crates/cli/src/excerpt_auto.rs`). Reads only
/// undecided rows, so a run with nothing to do is one read of no row and prints nothing.
pub(super) fn sync_excerpt_auto(
    run: &mut Run,
    db: &Database,
    recorded: &[String],
) -> Result<(), Failure> {
    if !recorded.iter().any(|m| m == excerpt_auto::MIGRATION) {
        return Ok(());
    }
    let done = excerpt_auto::sync(db, |_| {}).map_err(|e| run.api(&e))?;
    if done.written > 0 {
        run.line(
            key!("cli.setup.excerpt_auto_written"),
            &[("count", done.written.to_string())],
        );
    }
    Ok(())
}

pub(crate) fn apply_migrations(
    run: &mut Run,
    db: &Database,
    clear_failed: bool,
) -> Result<(), Failure> {
    apply_migrations_undoing_to(run, db, clear_failed, None)
}

/// [`apply_migrations`], but a failure names `undo` instead of the bookmark taken just before
/// the migrations: `blog restore` passes its own pre-import bookmark, since the one taken
/// after its import holds the old backup, and restoring that would lose newer data again.
pub(crate) fn apply_migrations_undoing_to(
    run: &mut Run,
    db: &Database,
    clear_failed: bool,
    undo: Option<&str>,
) -> Result<(), Failure> {
    // A recorded failure means the database may be half migrated: a new bookmark now would
    // capture that state and replace the clean one, so nothing runs until it is restored.
    if let Some(f) = run.state.migrations.failed.clone() {
        if !clear_failed {
            let restore = ROLLBACK_COMMAND.replace("{bookmark}", &f.bookmark);
            return Err(Failure::new(
                Code::MigrationRestorePending,
                run.cx.text,
                key!("cli.error.migration_restore_pending"),
                &[
                    ("name", f.name),
                    ("bookmark", f.bookmark),
                    ("restore", restore),
                    ("path", state::path(run.cx.dir).display().to_string()),
                ],
            ));
        }
        run.update(|s| s.migrations.failed = None)?;
    }
    match migrations::apply(db, run.client, run.cx.migrations) {
        Ok(report) => {
            run.update(|s| {
                s.migrations.applied.clone_from(&report.recorded);
                if report.bookmark.is_some() {
                    s.migrations.last_bookmark.clone_from(&report.bookmark);
                }
            })?;
            if let Some(b) = &report.bookmark {
                run.line(key!("cli.setup.bookmark"), &[("bookmark", b.clone())]);
                run.line(
                    key!("cli.setup.migrations_applied"),
                    &[("list", report.applied.join(", "))],
                );
            } else {
                let latest = report.recorded.last().cloned().unwrap_or_default();
                run.line(key!("cli.setup.migrations_current"), &[("name", latest)]);
            }
            sync_tag_keys(run, db, &report.recorded)?;
            sync_taxon_counts(run, db, &report.recorded)?;
            sync_listing(run, db, &report.recorded)?;
            sync_excerpt_auto(run, db, &report.recorded)
        }
        Err(e @ (migrations::Error::Before(_) | migrations::Error::Foreign(_))) => {
            Err(migration_error(run, e))
        }
        Err(migrations::Error::Failed {
            name,
            error,
            bookmark,
            applied,
            sql_succeeded,
        }) => {
            // Record what did apply and the bookmark; no step after this runs, so no
            // settings are written on a database in an unknown state.
            let taken = bookmark;
            let bookmark = undo.map_or_else(|| taken.clone(), str::to_string);
            run.update(|s| {
                for a in applied {
                    if !s.migrations.applied.contains(&a) {
                        s.migrations.applied.push(a);
                    }
                }
                s.migrations.last_bookmark = Some(taken.clone());
                s.migrations.failed = Some(FailedMigration {
                    name: name.clone(),
                    bookmark: bookmark.clone(),
                });
            })?;
            let restore = ROLLBACK_COMMAND.replace("{bookmark}", &bookmark);
            // Its SQL ran but `d1_migrations` does not say so: a re-run would apply it
            // again, so the code differs and the restore is the only way on.
            let (code, k) = if sql_succeeded {
                (
                    Code::MigrationUnrecorded,
                    key!("cli.error.migration_unrecorded"),
                )
            } else {
                (Code::MigrationFailed, key!("cli.error.migration_failed"))
            };
            Err(Failure::new(
                code,
                run.cx.text,
                k,
                &[
                    ("name", name),
                    ("error", error.message(run.cx.text)),
                    ("bookmark", bookmark),
                    ("restore", restore),
                ],
            ))
        }
    }
}
