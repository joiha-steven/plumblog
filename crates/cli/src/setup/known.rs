//! What a blog already has: the one lookup `blog setup`, `blog deploy` and every other command
//! make before their first write (docs/decisions/2026-12-31-adopt-a-button-blog.md). Found by
//! name alone, a renamed database would be missed and an empty one put in its place.

use super::resources::{Existing, ours, script_foreign, str_of};
use super::{
    ApiError, Call, Client, Code, D1State, Endpoint, Failure, MARKER_BINDING, NamedD1, R2State,
    Run, SCRIPT_NOT_FOUND, WEBHOOK_KEY, printable,
};
use crate::names::{Names, PLUGIN_WORKER_BINDING, TAG_PREFIX};
use plumblog_i18n::{Key, key};
use serde_json::Value;

/// Cloudflare's "database not found"; a 404 with any other code proves nothing.
const NO_SUCH_DATABASE: i64 = 7404;

/// `None`: the blog never had one.
#[derive(Default)]
pub(super) struct Known {
    pub(super) d1: Option<D1State>,
    pub(super) jobs_d1: Option<D1State>,
    pub(super) bucket: Option<String>,
}

/// Each by what the Worker is bound to, else by what this folder recorded. One that Cloudflare
/// says is gone stops the run: an empty one in its place would look like a lost blog. Reads only.
pub(super) fn known(run: &Run, names: &Names, script: Option<&Existing>) -> Result<Known, Failure> {
    let worker = &names.worker;
    let bucket = known_bucket(run, worker, script.and_then(|s| s.bucket.clone()))?;
    let d1 = known_d1(run, worker, script.and_then(|s| s.db_id.clone()))?;
    Ok(Known {
        d1,
        jobs_d1: known_jobs(run, names)?,
        bucket,
    })
}

fn known_bucket(run: &Run, worker: &str, bound: Option<String>) -> Result<Option<String>, Failure> {
    let Some(name) = bound.or_else(|| run.state.r2.as_ref().map(|r| r.bucket.clone())) else {
        return Ok(None);
    };
    if bucket_exists(run, &name)? {
        return Ok(Some(name));
    }
    let k = key!("cli.error.bucket_missing");
    Err(missing(run, k, worker, &name))
}

fn known_d1(run: &Run, worker: &str, bound: Option<String>) -> Result<Option<D1State>, Failure> {
    let recorded = run.state.d1.as_ref();
    let k = key!("cli.error.database_missing");
    by_id(
        run,
        k,
        worker,
        bound.or_else(|| recorded.map(|d| d.id.clone())),
    )
}

fn by_id(
    run: &Run,
    gone: Key,
    worker: &str,
    id: Option<String>,
) -> Result<Option<D1State>, Failure> {
    let Some(id) = id else {
        return Ok(None);
    };
    match database_by_id(run.client, &id).map_err(|e| run.api(&e))? {
        None => Err(missing(run, gone, worker, &id)),
        found => Ok(found),
    }
}

/// The database and bucket a deployed blog uses, for every command but setup. A binding other
/// than the record is followed only when the Worker is this folder's. Reads only. The database
/// is `None` unless `needs_db`.
pub(crate) fn live_stores(
    run: &Run,
    worker: &str,
    needs_db: bool,
) -> Result<(Option<D1State>, String), Failure> {
    let settings = settings(run, worker)?;
    let bindings = bindings(&settings);
    let (db, bucket) = (d1_binding(bindings), bucket_binding(bindings));
    let st = &run.state;
    let differs =
        |bound: Option<&String>, saved: Option<&String>| bound.is_some_and(|b| Some(b) != saved);
    let other = differs(db.as_ref(), st.d1.as_ref().map(|d| &d.id))
        || differs(bucket.as_ref(), st.r2.as_ref().map(|r| &r.bucket));
    let recorded = st.placeholder_version.is_some() || !st.deploys.is_empty();
    if other && !ours(run, marker_binding(bindings).as_deref(), recorded) {
        return Err(script_foreign(run, worker));
    }
    let bucket = known_bucket(run, worker, bucket)?.unwrap_or_default();
    if !needs_db {
        return Ok((None, bucket));
    }
    Ok((known_d1(run, worker, db)?, bucket))
}

/// Corrects this folder's record of the blog's database and bucket, saying so.
pub(crate) fn correct(run: &mut Run, d1: &D1State, bucket: &str) -> Result<(), Failure> {
    if let Some(old) = run.state.d1.clone().filter(|d| d.id != d1.id) {
        run.update(|s| s.d1 = Some(d1.clone()))?;
        corrected(run, "d1", &old.id, &d1.id);
    }
    if let Some(old) = run.state.r2.clone().filter(|r| r.bucket != bucket) {
        run.update(|s| {
            s.r2 = Some(R2State {
                bucket: bucket.to_string(),
            });
        })?;
        corrected(run, "r2", &old.bucket, bucket);
    }
    Ok(())
}

fn corrected(run: &mut Run, section: &str, old: &str, new: &str) {
    run.line(
        key!("cli.deploy.record_corrected"),
        &[
            ("section", format!("[{section}]")),
            ("file", crate::state::FILE.to_string()),
            ("old", printable(old)),
            ("new", printable(new)),
        ],
    );
}

/// [`known_jobs`] before `blog deploy` writes anything, saved as this folder's record: the step
/// that needs it runs after the migrations.
pub(crate) fn settle_jobs(run: &mut Run, names: &Names) -> Result<(), Failure> {
    let Some(found) = known_jobs(run, names)? else {
        return Ok(());
    };
    let old = run.state.jobs_d1.clone();
    if old.as_ref().is_some_and(|d| d.id == found.id) {
        return Ok(());
    }
    let id = found.id.clone();
    run.update(|s| s.jobs_d1 = Some(found))?;
    if let Some(old) = old {
        corrected(run, "jobs_d1", &old.id, &id);
    }
    Ok(())
}

/// The settings of the plugin Worker, `null` when there is none. `<name>-jobs` proves nothing
/// (setup would switch that Worker's address off, and the blog send its plugins there): it is
/// this blog's by its tag, by the live blog's binding to it, or, for a setup that stopped
/// before there was a blog Worker, by being bound to the database this folder recorded first.
/// Another blog's tag outweighs the last two. Reads only.
pub(super) fn plugin_worker(run: &Run, names: &Names) -> Result<Value, Failure> {
    let found = settings(run, &names.jobs_worker)?;
    if found.is_null() || tagged(&found, names) {
        return Ok(found);
    }
    let others = tags(&found).any(|t| t.starts_with(TAG_PREFIX));
    let db = d1_binding(bindings(&found));
    let recorded = db.is_some() && db.as_ref() == run.state.jobs_d1.as_ref().map(|d| &d.id);
    if !others && (recorded || serves(&settings(run, &names.worker)?, names)) {
        return Ok(found);
    }
    Err(Failure::new(
        Code::JobsTaken,
        run.cx.text,
        key!("cli.error.jobs_taken"),
        &[
            ("name", names.worker.clone()),
            ("jobs", names.jobs_worker.clone()),
        ],
    ))
}

/// Whether the blog Worker with these settings sends its plugins to `<name>-jobs`.
fn serves(blog: &Value, names: &Names) -> bool {
    binding(bindings(blog), "service", PLUGIN_WORKER_BINDING)
        .is_some_and(|b| str_of(b, "service") == Some(names.jobs_worker.as_str()))
}

fn bindings(settings: &Value) -> &[Value] {
    settings["bindings"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
}

fn tags(settings: &Value) -> impl Iterator<Item = &str> {
    let all = settings["tags"].as_array().into_iter().flatten();
    all.filter_map(Value::as_str)
}

/// The plugin Worker's D1, found as the blog's is.
fn known_jobs(run: &Run, names: &Names) -> Result<Option<D1State>, Failure> {
    let bound = d1_binding(bindings(&plugin_worker(run, names)?));
    let id = bound.or_else(|| run.state.jobs_d1.as_ref().map(|d| d.id.clone()));
    let k = key!("cli.error.jobs_database_missing");
    by_id(run, k, &names.worker, id)
}

/// `null` when there is no Worker of that name.
fn settings(run: &Run, worker: &str) -> Result<Value, Failure> {
    let call = Call::new(Endpoint::ScriptSettingsGet).param("script_name", worker.to_string());
    match run.client.call(&call) {
        Ok(v) => Ok(v),
        Err(e) if e.has_code(SCRIPT_NOT_FOUND) => Ok(Value::Null),
        Err(e) => Err(run.api(&e)),
    }
}

/// The database as Cloudflare has it now, asked for by its id: a listing that lacks one is no
/// proof that it is gone.
pub(crate) fn database_by_id(c: &Client, id: &str) -> Result<Option<D1State>, ApiError> {
    let call = Call::new(Endpoint::D1Get).param("database_id", id.to_string());
    match c.call_as::<NamedD1>(&call) {
        Ok(d) => Ok(Some(D1State {
            name: d.name,
            id: d.uuid,
        })),
        Err(e) if e.has_code(NO_SUCH_DATABASE) => Ok(None),
        Err(e) => Err(e),
    }
}

/// As [`database_by_id`]. A bucket under a jurisdiction ([`bucket_binding`]) is there, but not
/// for the calls `blog` makes: an error of its own, so nobody makes an empty one instead.
pub(crate) fn bucket_exists(run: &Run, name: &str) -> Result<bool, Failure> {
    if name.contains(' ') {
        return Err(Failure::new(
            Code::BucketJurisdiction,
            run.cx.text,
            key!("cli.error.bucket_jurisdiction"),
            &[("id", printable(name))],
        ));
    }
    let call = Call::new(Endpoint::R2BucketGet).param("bucket_name", name.to_string());
    match run.client.call(&call) {
        Ok(_) => Ok(true),
        Err(e) if e.has_code(crate::cloudflare::NO_SUCH_BUCKET) => Ok(false),
        Err(e) => Err(run.api(&e)),
    }
}

fn missing(run: &Run, k: Key, worker: &str, id: &str) -> Failure {
    Failure::new(
        Code::ResourceMissing,
        run.cx.text,
        k,
        &[
            ("id", printable(id)),
            ("worker", worker.to_string()),
            ("jobs", Names::of(worker).jobs_worker),
            ("secret", WEBHOOK_KEY.to_string()),
            ("file", crate::state::FILE.to_string()),
        ],
    )
}

/// Whether a Worker with these settings carries the blog's tag.
fn tagged(settings: &Value, names: &Names) -> bool {
    tags(settings).any(|t| t == names.tag)
}

fn binding<'v>(bindings: &'v [Value], kind: &str, name: &str) -> Option<&'v Value> {
    bindings
        .iter()
        .find(|b| str_of(b, "type") == Some(kind) && str_of(b, "name") == Some(name))
}

/// The database a Worker is bound to as `DB`.
pub(crate) fn d1_binding(bindings: &[Value]) -> Option<String> {
    let b = binding(bindings, "d1", "DB")?;
    str_of(b, "id")
        .or_else(|| str_of(b, "database_id"))
        .map(str::to_string)
}

/// The bucket a Worker is bound to as `MEDIA`. One under a jurisdiction is another bucket than
/// the one of that name `blog` can reach: named so that none matches it.
pub(crate) fn bucket_binding(bindings: &[Value]) -> Option<String> {
    let b = binding(bindings, "r2_bucket", "MEDIA")?;
    let name = str_of(b, "bucket_name")?;
    Some(match str_of(b, "jurisdiction") {
        Some(j) => format!("{name} ({j})"),
        None => name.to_string(),
    })
}

pub(super) fn marker_binding(bindings: &[Value]) -> Option<String> {
    binding(bindings, "plain_text", MARKER_BINDING)
        .and_then(|b| str_of(b, "text"))
        .map(str::to_string)
}
