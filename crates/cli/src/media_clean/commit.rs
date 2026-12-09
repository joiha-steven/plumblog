//! The commit of a batch of staged items: one D1 batch points every row at its cleaned copies,
//! rewrites the old file names wherever they are named and queues the old keys for the trash,
//! all or nothing ([`super::sql::commit_sql`]). Nothing is deleted here.
//!
//! The order keeps every post showing an image: before the batch every reference names the old
//! objects, which exist; after it the new ones, which were checked to exist first and are
//! checked again after (a discard of another run may have deleted one in between: then the
//! batch is undone and the old objects, still there, are named again).
//!
//! D1's REST docs do not say a batch is atomic (only the Worker binding's `batch()` is), so a
//! batch that failed is not taken as "nothing happened": its log row, written last, says
//! whether it ran to the end, and otherwise [`super::sql::recover_sql`] puts back whatever
//! prefix of it ran.

use super::r2;
use super::sql::{
    self, AFTER_SQL, CLEAN_END, CLEAN_PREFIX, Commit, IN_USE_SQL, Item, id_list, json_list,
    path_clash,
};
use super::stage::{Part, Staged};
use super::{CleanError, Ctx, Row, Variant, last_segment, random, read_rows};
use crate::d1::StatementResult;
use plumblog_auth::base64url;
use plumblog_model::RequestId;
use plumblog_syslog::{Event, EventKind};
use serde_json::{Value, json};
use std::fmt::Write as _;

/// What a commit that landed did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Landed {
    /// Old keys queued for the trash.
    pub old_keys: Vec<String>,
    /// D1's own count of rows read and written by the batch; `None` when its reply was lost.
    pub rows: Option<(u64, u64)>,
}

/// Where the commit's steps can be watched (tests act between them).
pub struct Watch<'a> {
    /// After the batch landed, before its copies are checked again, with every new key.
    pub after_batch: &'a dyn Fn(&[String]),
}

/// `variants_json` with each size's key, bytes and hash replaced, the rest as stored, in the
/// Worker's field order.
fn new_sizes_json(sizes: &[Variant], parts: &[Part]) -> String {
    let items: Vec<Value> = sizes
        .iter()
        .zip(parts)
        .map(|(v, s)| {
            json!({"key": s.key, "width": v.width, "height": v.height, "bytes": s.bytes,
                   "mime": v.mime, "sha256": s.sha256})
        })
        .collect();
    let mut out = String::from("[");
    for (i, v) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        // serde_json's map sorts keys; written by hand to keep the Worker's order.
        let f = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
        let _ = write!(
            out,
            "{{\"key\":{},\"width\":{},\"height\":{},\"bytes\":{},\"mime\":{},\"sha256\":{}}}",
            f("key"),
            f("width"),
            f("height"),
            f("bytes"),
            f("mime"),
            f("sha256")
        );
    }
    out.push(']');
    out
}

/// The batch item of a staged one, from its row as read now: each old file name with its new
/// one, the old keys to queue, the row's state before and after.
fn item_of(now: &Row, s: &Staged) -> Item {
    let mut names = vec![(
        last_segment(&now.r2_key).to_owned(),
        last_segment(&s.original.key).to_owned(),
    )];
    names.extend(s.sizes.iter().zip(&s.parts).map(|(v, p)| {
        (
            last_segment(&v.key).to_owned(),
            last_segment(&p.key).to_owned(),
        )
    }));
    let mut trash = vec![now.r2_key.clone()];
    trash.extend(s.sizes.iter().map(|v| v.key.clone()));
    Item {
        id: now.id,
        old_key: now.r2_key.clone(),
        old_variants_json: now.variants_json.clone(),
        old_bytes: now.bytes,
        old_sha256: now.sha256.clone(),
        old_run: now.clean_run.clone(),
        old_stripped: now.stripped,
        new_key: s.original.key.clone(),
        bytes: s.original.bytes,
        variants_json: new_sizes_json(&s.sizes, &s.parts),
        names,
        trash,
    }
}

/// Every new key with its item.
fn new_keys(staged: &[&Staged]) -> Vec<(i64, String)> {
    staged
        .iter()
        .flat_map(|s| {
            std::iter::once(&s.original)
                .chain(&s.parts)
                .map(|p| (s.row.id, p.key.clone()))
        })
        .collect()
}

/// Each copy exists with the size and etag it was written with.
fn check_copies(cx: &Ctx, s: &Staged) -> Result<(), CleanError> {
    for p in std::iter::once(&s.original).chain(&s.parts) {
        let head = r2::head(cx.client, cx.site, &p.key).map_err(|e| cx.api(e))?;
        let ok = head.is_some_and(|h| {
            i64::try_from(h.size).ok() == Some(p.bytes)
                && (p.etag.is_none() || h.etag.is_none() || h.etag == p.etag)
        });
        if !ok {
            return Err(CleanError::CopyMismatch {
                media_id: s.row.id,
                key: p.key.clone(),
            });
        }
    }
    Ok(())
}

/// Checks the batch against the rows as they are now; the items to commit.
fn plan(cx: &Ctx, staged: &[&Staged]) -> Result<Vec<Item>, CleanError> {
    let ids: Vec<i64> = staged.iter().map(|s| s.row.id).collect();
    let rows = read_rows(cx, &ids)?;
    let mut items = Vec::new();
    for s in staged {
        let id = s.row.id;
        // The row changed since its parts were staged (a size added, another clean, deleted):
        // its parts no longer match it.
        let now = rows
            .iter()
            .find(|r| r.id == id)
            .filter(|r| r.r2_key == s.row.r2_key && r.variants_json == s.row.variants_json)
            .ok_or(CleanError::Conflict { media_id: id })?;
        items.push(item_of(now, s));
    }
    // Stage re-rolls a stem that would clash, so this cannot happen with its copies.
    if let Some(id) = path_clash(&items) {
        return Err(CleanError::Internal(format!(
            "media {id}: an old file name is part of a new one"
        )));
    }
    let keys: Vec<(i64, String)> = new_keys(staged);
    let list: Vec<String> = keys.iter().map(|(_, k)| k.clone()).collect();
    let used = cx.rows(IN_USE_SQL, &[&json_list(&list), CLEAN_PREFIX, CLEAN_END])?;
    if let Some(k) = used
        .first()
        .and_then(|r| r.get("key"))
        .and_then(Value::as_str)
    {
        let id = keys.iter().find(|(_, x)| x == k).map_or(0, |(id, _)| *id);
        return Err(CleanError::Conflict { media_id: id });
    }
    for s in staged {
        check_copies(cx, s)?;
    }
    Ok(items)
}

/// The commit's `system_log` row: the Worker's `content.changed` with action `media.clean` and
/// the ids, the owner and `via: cli` as `blog` logs.
fn log_row(cx: &Ctx, request_id: &str, items: &[Item]) -> [String; 5] {
    let ids: Vec<String> = items.iter().map(|it| it.id.to_string()).collect();
    let now = u64::try_from((cx.now_ms)()).unwrap_or(0);
    let rid = RequestId::parse(request_id).unwrap_or_else(RequestId::unknown);
    let event = Event::new(EventKind::ContentChanged, rid, now)
        .subject(&ids.join(","))
        .field("action", "media.clean")
        .field("user", &cx.owner.to_string())
        .field("via", "cli");
    [
        event.at_ms().to_string(),
        event.request_id().as_str().to_string(),
        event.kind().as_str().to_string(),
        // The owner as the actor, as the Worker's route wrote it, so a filter by user finds it.
        cx.owner.to_string(),
        event.detail(),
    ]
}

/// D1's `rows_read` and `rows_written` summed over the batch's statements.
fn rows_of(results: &[StatementResult]) -> (u64, u64) {
    results.iter().fold((0, 0), |(r, w), s| {
        let n = |k: &str| s.meta.get(k).and_then(Value::as_u64).unwrap_or(0);
        (
            r.saturating_add(n("rows_read")),
            w.saturating_add(n("rows_written")),
        )
    })
}

/// After a batch request failed: whether it ran to the end (its log row is there). If not:
/// no row holding the run means nothing changed (every statement after the row updates needs
/// them all), so the error stands; otherwise, or if that cannot be read, the recovery puts back
/// whatever part of it ran. `Err` with the request's error when nothing is left changed,
/// `Unrecovered` when the recovery failed too.
fn after_failure(cx: &Ctx, c: &Commit, failed: CleanError) -> Result<(), CleanError> {
    let ids: Vec<i64> = c.items.iter().map(|it| it.id).collect();
    let state = cx
        .rows(AFTER_SQL, &[&c.log[1], &id_list(&ids), c.run])
        .ok()
        .and_then(|r| r.into_iter().next())
        .map(|r| {
            let n = |k: &str| r.get(k).and_then(Value::as_i64);
            (n("landed"), n("held"))
        });
    match state {
        Some((Some(1), _)) => return Ok(()),
        Some((Some(0), Some(0))) => return Err(failed),
        _ => {}
    }
    match cx.batch(&sql::recover_sql(c)) {
        Ok(_) => Err(failed),
        Err(e) => Err(unrecovered(c, &format!("{failed}; recovery: {e}"))),
    }
}

fn unrecovered(c: &Commit, error: &str) -> CleanError {
    CleanError::Unrecovered {
        run: c.run.to_owned(),
        ids: c.items.iter().map(|it| it.id).collect(),
        old_keys: c.items.iter().flat_map(|it| it.trash.clone()).collect(),
        error: error.to_owned(),
    }
}

/// The copies were seen before the batch, but a discard of another run may have deleted them
/// since (they were no row's yet). Seen again before any old object goes: if one is missing the
/// whole batch is undone, so every item goes back to its old objects, which still exist.
fn undo_if_gone(cx: &Ctx, c: &Commit, keys: &[(i64, String)]) -> Result<(), CleanError> {
    let mut missing = None;
    for (id, key) in keys {
        if !matches!(r2::head(cx.client, cx.site, key), Ok(Some(_))) {
            missing = Some(*id);
            break;
        }
    }
    let Some(id) = missing else {
        return Ok(());
    };
    match cx.batch(&sql::undo_sql(c)) {
        // Its last statement's RETURNING lists the rows it moved back: all of them, or the
        // rows were no longer this run's (changed since) and nothing moved.
        Ok(r) if r.last().is_some_and(|l| l.results.len() == c.items.len()) => {
            Err(CleanError::Conflict { media_id: id })
        }
        Ok(_) => Err(unrecovered(
            c,
            "cleaned copies went missing and the undo found the items changed",
        )),
        Err(e) => match cx.batch(&sql::recover_sql(c)) {
            Ok(_) => Err(CleanError::Conflict { media_id: id }),
            Err(_) => Err(unrecovered(
                c,
                &format!("cleaned copies went missing; undo: {e}"),
            )),
        },
    }
}

/// Commits `staged` as one batch. `Conflict` names the item that changed or lost: nothing in
/// the batch changed, and the run drops that item and sends the rest again.
///
/// # Errors
/// See [`CleanError`].
pub fn commit(cx: &Ctx, staged: &[&Staged], watch: &Watch) -> Result<Landed, CleanError> {
    let items = plan(cx, staged)?;
    let run = base64url::hex(&random::<16>()?);
    let request_id = format!("cli-media-clean-{run}");
    let log = log_row(cx, &request_id, &items);
    let c = Commit {
        run: &run,
        items: &items,
        now: (cx.now_ms)(),
        log: &log,
    };
    let rows = match cx.batch(&sql::commit_sql(&c)) {
        Ok(results) => {
            // One row by id each; D1's change count adds rows triggers wrote, but 0 is 0.
            if let Some(it) = items
                .iter()
                .zip(&results)
                .find(|(_, r)| r.changes() == 0)
                .map(|(it, _)| it)
            {
                return Err(CleanError::Conflict { media_id: it.id });
            }
            Some(rows_of(&results))
        }
        Err(e) => {
            after_failure(cx, &c, e)?;
            None
        }
    };
    let keys = new_keys(staged);
    let list: Vec<String> = keys.iter().map(|(_, k)| k.clone()).collect();
    (watch.after_batch)(&list);
    undo_if_gone(cx, &c, &keys)?;
    Ok(Landed {
        old_keys: items.iter().flat_map(|it| it.trash.clone()).collect(),
        rows,
    })
}
