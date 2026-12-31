//! Taking over a blog `blog` did not make: one from the Deploy to Cloudflare button has no
//! marker, and this folder no record of it (docs/decisions/2026-12-31-adopt-a-button-blog.md).
//! Everything here only reads and asks; [`super::run`] writes after it.

use super::known::{bucket_exists, database_by_id, plugin_worker, serves};
use super::live::live;
use super::resources::{Existing, databases, script_foreign};
use super::whose::{Whose, refused};
use super::{
    Code, D1State, Database, Failure, ORIGIN_KEY, Options, R2State, Run, SITE_ID_KEY, SiteState,
    d1, migrations, printable,
};
use crate::names::{Names, PLUGIN_WORKER_SUFFIX};
use crate::text::Text;
use plumblog_i18n::key;
use std::io::{BufRead, Write};

/// Asks the person to type the Worker's name: `(out, text, worker)`, true when they did.
pub type Confirm = fn(&mut dyn Write, &Text, &str) -> bool;

/// Longest Worker name to take over: `<name>-jobs` must stay a valid name (63).
pub(crate) const MAX_ADOPTED: usize = 63 - PLUGIN_WORKER_SUFFIX.len();

/// The button shipped with this migration: a database without it and all before it was not
/// made by a plumblog the button could install.
const BUTTON_MIGRATION: &str = "0035_generated_keys.sql";
/// Tables every plumblog database has since its first migration.
pub(super) const TABLES: [&str; 4] = ["posts", "settings", "site", "users"];

/// The database, bucket and address the Worker already uses.
pub(super) struct Adopted {
    pub(super) d1: D1State,
    pub(super) bucket: String,
    pub(super) domain: Option<String>,
}

/// A name to take over: wider than [`super::valid_name`] (Cloudflare also takes `_` and longer
/// names), as long as the plugin Worker and its D1, `<name>-jobs`, still get a valid one.
#[must_use]
pub fn adoptable_name(name: &str) -> bool {
    (1..=MAX_ADOPTED).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.ends_with(PLUGIN_WORKER_SUFFIX)
}

/// `--adopt`'s name, before anything is called.
pub(super) fn check_name(name: &str, text: &Text) -> Result<(), Failure> {
    if adoptable_name(name) {
        return Ok(());
    }
    Err(Failure::new(
        Code::NameInvalid,
        text,
        key!("cli.error.adopt_name"),
        &[
            ("name", printable(name)),
            ("jobs", printable(&Names::of(name).jobs_worker)),
            ("max", MAX_ADOPTED.to_string()),
        ],
    ))
}

/// [`Confirm`] on a terminal.
pub fn ask_stdin(out: &mut dyn Write, text: &Text, worker: &str) -> bool {
    ask(&mut std::io::stdin().lock(), out, text, worker)
}

/// Three tries; an end of input is a no.
pub fn ask(input: &mut dyn BufRead, out: &mut dyn Write, text: &Text, worker: &str) -> bool {
    for _ in 0..3 {
        let prompt = text.t(
            key!("cli.setup.adopt_prompt"),
            &[("worker", worker.to_string())],
        );
        let _ = write!(out, "{prompt} ");
        let _ = out.flush();
        let mut line = String::new();
        if input.read_line(&mut line).unwrap_or(0) == 0 {
            return false;
        }
        if line.trim() == worker {
            return true;
        }
        let _ = writeln!(out, "{}", text.t(key!("cli.setup.adopt_again"), &[]));
    }
    false
}

/// `--adopt` names a Worker that must exist: it never makes a blog.
fn not_found(run: &Run, name: &str) -> Failure {
    Failure::new(
        Code::AdoptNotFound,
        run.cx.text,
        key!("cli.error.adopt_not_found"),
        &[("name", name.to_string())],
    )
}

impl Adopted {
    /// In one write, before any on Cloudflare: a run that stops after it is recognised by the
    /// next one, which then asks nothing.
    pub(super) fn save(self, s: &mut SiteState, marker: String, another: bool) {
        if another {
            *s = std::mem::take(s).for_another_blog();
        }
        s.set_d1(self.d1);
        s.r2 = Some(R2State {
            bucket: self.bucket,
        });
        s.script_marker.get_or_insert(marker);
    }
}

/// What [`adopt`] found when `script` is there and not ours; `None` when there is nothing to
/// take over.
pub(super) fn if_unknown(
    run: &mut Run,
    name: &str,
    opts: &Options,
    script: Option<&Existing>,
    at: (Option<&str>, Option<&str>),
) -> Result<Option<Adopted>, Failure> {
    match script {
        None if opts.adopt.is_some() => Err(not_found(run, name)),
        Some(s) if !s.ours => adopt(run, name, opts, s, at).map(Some),
        _ => Ok(None),
    }
}

/// Whether taking over `script` leaves behind another blog this folder is the record of. Then
/// `run` forgets it before anything is looked up by that record; the file changes only with the
/// yes, in [`Adopted::save`]. Two blogs are one when their databases carry the same site id; an
/// id that is not known proves nothing.
pub(super) fn another_blog(
    run: &mut Run,
    name: &str,
    flag: bool,
    script: Option<&Existing>,
) -> Result<bool, Failure> {
    let theirs = script.filter(|s| !s.ours).and_then(|s| s.db_id.as_deref());
    let had = run.state.d1.clone();
    let had = had.filter(|_| run.state.worker.as_deref() == Some(name));
    let (Some(theirs), Some(had)) = (theirs, had) else {
        return Ok(false);
    };
    let mine = match &run.state.site_id {
        Some(id) => Some(id.clone()),
        None if database_by_id(run.client, &had.id)
            .map_err(|e| run.api(&e))?
            .is_some() =>
        {
            site_id(run, &had.id)?
        }
        None => None,
    };
    if mine.is_some() && mine == site_id(run, theirs)? {
        return Ok(false);
    }
    // Plain `setup` here means the first blog, whose name was taken: it is told both ways out.
    if !flag {
        return Err(refused(run, name, Whose::Unproven));
    }
    // The first blog's plugin Worker has the very name and tag the new one's would have.
    let names = Names::of(name);
    if live(run, &names.jobs_worker)?.is_some() && !serves(live(run, name)?.as_ref(), &names) {
        return Err(jobs_taken(run, name, names));
    }
    let bucket = run.state.r2.as_ref().map_or("-", |r| r.bucket.as_str());
    let kept = [
        ("database", printable(&format!("{} ({})", had.name, had.id))),
        ("bucket", printable(bucket)),
    ];
    run.line(key!("cli.setup.adopt_another"), &kept);
    run.state = std::mem::take(&mut run.state).for_another_blog();
    Ok(true)
}

/// The site id a blog's database stores; `None` when it has none.
fn site_id(run: &Run, database: &str) -> Result<Option<String>, Failure> {
    let db = Database::new(run.client, database.to_string());
    let tables = migrations::user_tables(&db).map_err(|e| run.api(&e))?;
    if !tables.iter().any(|t| t == "settings") {
        return Ok(None);
    }
    let rows = d1::settings(&db, &[SITE_ID_KEY]).map_err(|e| run.api(&e))?;
    let raw = rows.into_iter().next().map(|(_, v)| v);
    Ok(raw.and_then(|v| serde_json::from_str(&v).ok()))
}

/// Proves that the unmarked Worker `name` is a whole plumblog blog, shows it, and asks. The
/// database and bucket are the ones it is bound to: a name proves nothing, and the button
/// lets the owner choose both.
fn adopt(
    run: &mut Run,
    name: &str,
    opts: &Options,
    found: &Existing,
    (domain, subdomain): (Option<&str>, Option<&str>),
) -> Result<Adopted, Failure> {
    let Some(id) = &found.db_id else {
        return Err(script_foreign(run, name));
    };
    check_name(name, run.cx.text)?;
    let Some(d1) = database_by_id(run.client, id).map_err(|e| run.api(&e))? else {
        return Err(binding_unusable(run, name, "DB"));
    };
    let db = Database::new(run.client, id.clone());
    check_schema(run, name, &db, &d1.name)?;
    let bucket = match &found.bucket {
        Some(b) if bucket_exists(run, b)? => b.clone(),
        _ => return Err(binding_unusable(run, name, "MEDIA")),
    };
    let (domain, address) = address(run, name, opts, &db, domain, subdomain)?;
    check_jobs(run, name)?;

    let shown = [
        ("worker", name.to_string()),
        ("address", printable(&address)),
        ("database", printable(&d1.name)),
        ("bucket", printable(&bucket)),
    ];
    run.line(key!("cli.setup.adopt_found"), &shown);
    let yes = match opts.confirm {
        Some(confirm) => confirm(run.out, run.cx.text, name),
        None => opts.adopt.is_some(),
    };
    if !yes {
        return Err(Failure::new(
            Code::AdoptUnconfirmed,
            run.cx.text,
            key!("cli.error.adopt_unconfirmed"),
            &shown,
        ));
    }
    Ok(Adopted { d1, bucket, domain })
}

fn binding_unusable(run: &Run, name: &str, binding: &str) -> Failure {
    Failure::new(
        Code::AdoptBinding,
        run.cx.text,
        key!("cli.error.adopt_binding"),
        &[("name", name.to_string()), ("binding", binding.to_string())],
    )
}

/// An empty database or another project's passes no part of this; one from a newer plumblog
/// is ours but not for this `blog` to migrate.
fn check_schema(run: &Run, name: &str, db: &Database, db_name: &str) -> Result<(), Failure> {
    let tables = migrations::user_tables(db).map_err(|e| run.api(&e))?;
    let applied = migrations::recorded(db).map_err(|e| run.api(&e))?;
    let bundled = migrations::bundled();
    let whole = TABLES.iter().all(|t| tables.iter().any(|x| x == t))
        && bundled
            .iter()
            .filter(|m| m.name.as_str() <= BUTTON_MIGRATION)
            .all(|m| applied.contains(&m.name));
    if !whole {
        return Err(script_foreign(run, name));
    }
    let unknown: Vec<String> = applied
        .into_iter()
        .filter(|a| !run.cx.migrations.iter().any(|m| m.name == *a))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    Err(Failure::new(
        Code::DatabaseNewer,
        run.cx.text,
        key!("cli.error.database_newer"),
        &[
            ("database", printable(db_name)),
            ("list", printable(&unknown.join(", "))),
        ],
    ))
}

/// The custom domain to record and the address to show. A stored address that is not the
/// workers.dev one is kept only when Cloudflare has that host on this very Worker; else the
/// owner says what they want, as for any site (`--domain`, `--change-origin`).
fn address(
    run: &Run,
    name: &str,
    opts: &Options,
    db: &Database,
    domain: Option<&str>,
    subdomain: Option<&str>,
) -> Result<(Option<String>, String), Failure> {
    let dev = subdomain.map(|s| format!("https://{name}.{s}.workers.dev"));
    let stored: Option<String> = d1::settings(db, &[ORIGIN_KEY])
        .map_err(|e| run.api(&e))?
        .into_iter()
        .next()
        .map(|(_, raw)| serde_json::from_str(&raw).unwrap_or(raw));
    // Shown is where the blog is now, not where this run would put it.
    let shown = stored.clone().or(dev.clone()).unwrap_or_default();
    if let Some(d) = domain {
        return Ok((Some(d.to_string()), shown));
    }
    let Some(old) = stored.filter(|s| Some(s) != dev.as_ref() && !opts.change_origin) else {
        return Ok((None, shown));
    };
    let host = old.strip_prefix("https://").unwrap_or_default();
    if crate::domains::serves(run.client, name, host).map_err(|e| run.api(&e))? {
        return Ok((Some(host.to_string()), shown));
    }
    Err(Failure::new(
        Code::OriginChangeUnconfirmed,
        run.cx.text,
        key!("cli.error.origin_change_unconfirmed"),
        &[
            ("old", printable(&old)),
            ("new", dev.unwrap_or_else(|| "workers.dev".to_string())),
        ],
    ))
}

/// Before the question what [`super::known::known`] would refuse after it. Without a plugin Worker, a database of that name must be empty.
fn check_jobs(run: &Run, name: &str) -> Result<(), Failure> {
    let names = Names::of(name);
    let free = if plugin_worker(run, &names)?.is_some() {
        true
    } else if let Some(d) = databases(run.client)
        .map_err(|e| run.api(&e))?
        .iter()
        .find(|d| d.name == names.jobs_d1)
    {
        migrations::user_tables(&Database::new(run.client, d.id.clone()))
            .map_err(|e| run.api(&e))?
            .is_empty()
    } else {
        true
    };
    if free {
        return Ok(());
    }
    Err(jobs_taken(run, name, names))
}

fn jobs_taken(run: &Run, name: &str, names: Names) -> Failure {
    Failure::new(
        Code::JobsTaken,
        run.cx.text,
        key!("cli.error.adopt_jobs_taken"),
        &[("name", name.to_string()), ("jobs", names.jobs_worker)],
    )
}
