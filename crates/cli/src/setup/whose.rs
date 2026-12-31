//! Whose Worker has the blog's name. The name proves nothing, nor does an earlier deploy to it:
//! the blog's Worker may have been deleted since and another project's made under that name
//! (docs/decisions/2026-12-31-adopt-a-button-blog.md). Reads only.

use super::adopt::TABLES;
use super::known::{d1_binding, database_by_id, marker_binding};
use super::live::Live;
use super::{Code, Database, Failure, MARKER_BINDING, Run, d1};
use crate::deploy::{CURRENT_OUTCOMES, recent_versions};
use crate::migrations;
use plumblog_i18n::key;
use plumblog_store::SITE_ID_KEY;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Whose {
    /// This folder's: its bindings are followed.
    Blog,
    /// It carries another blog's marker.
    OtherBlog,
    /// A blog with no marker, on a database this folder cannot prove to be its own.
    Unproven,
    /// Not a blog.
    Taken,
}

/// By the marker; without one, by the database: the recorded one, or one that stores the
/// recorded site id. A Worker with no database is the blog's only while it still serves the
/// very version setup recorded as its placeholder.
pub(super) fn whose(run: &Run, worker: &str, live: &Live) -> Result<Whose, Failure> {
    let (st, bindings) = (&run.state, &live.bindings[..]);
    let same_name = st.worker.as_deref() == Some(worker);
    let recorded = st.d1.as_ref().filter(|_| same_name).map(|d| &d.id);
    let marker = marker_binding(bindings);
    let unproven = match (&marker, &st.script_marker) {
        (Some(m), Some(mine)) if m == mine => return Ok(Whose::Blog),
        (Some(_), Some(_)) => return Ok(Whose::OtherBlog),
        // A folder that lost its record: the marker says a `blog` made it.
        (Some(_), None) if recorded.is_none() => return Ok(Whose::Blog),
        (Some(_), None) => Whose::OtherBlog,
        (None, _) => Whose::Unproven,
    };
    let taken = if marker.is_some() {
        Whose::OtherBlog
    } else {
        Whose::Taken
    };
    let Some(id) = d1_binding(bindings) else {
        if same_name && st.placeholder_version.as_ref() == Some(&live.version) {
            return Ok(Whose::Blog);
        }
        return Ok(taken);
    };
    if recorded == Some(&id) {
        return Ok(Whose::Blog);
    }
    if recorded.is_none() {
        // Nothing to compare with: `--adopt` looks into the database itself.
        return Ok(unproven);
    }
    if database_by_id(run.client, &id)
        .map_err(|e| run.api(&e))?
        .is_none()
    {
        return Ok(taken);
    }
    let db = Database::new(run.client, id);
    let tables = migrations::user_tables(&db).map_err(|e| run.api(&e))?;
    if !TABLES.iter().all(|t| tables.iter().any(|x| x == t)) {
        return Ok(taken);
    }
    let stored: Option<String> = d1::settings(&db, &[SITE_ID_KEY])
        .map_err(|e| run.api(&e))?
        .into_iter()
        .next()
        .and_then(|(_, v)| serde_json::from_str(&v).ok());
    if stored.is_some() && stored == st.site_id {
        return Ok(Whose::Blog);
    }
    Ok(unproven)
}

/// The blog's last version, when this Worker still has it: then the name was not taken, only
/// another version deployed. An unread list is no proof of it.
fn own_version(run: &Run, worker: &str) -> Option<String> {
    let mine = (run.state.deploys.iter().rev())
        .filter(|d| CURRENT_OUTCOMES.contains(&d.outcome.as_str()))
        .flat_map(|d| d.same_code.iter().rev().chain(&d.version));
    let all = recent_versions(run.client, worker).ok()?;
    mine.into_iter().find(|v| all.contains(v)).cloned()
}

/// Why a Worker that is not this folder's is left alone, and the way out.
pub(super) fn refused(run: &Run, worker: &str, whose: Whose) -> Failure {
    if whose != Whose::OtherBlog
        && let Some(version) = own_version(run, worker)
    {
        return Failure::new(
            Code::ScriptForeign,
            run.cx.text,
            key!("cli.error.script_stray"),
            &[("name", worker.to_string()), ("version", version)],
        );
    }
    let k = match whose {
        Whose::OtherBlog => key!("cli.error.script_other_blog"),
        Whose::Unproven => key!("cli.error.script_unproven"),
        Whose::Taken | Whose::Blog => key!("cli.error.script_taken"),
    };
    Failure::new(
        Code::ScriptForeign,
        run.cx.text,
        k,
        &[
            ("name", worker.to_string()),
            ("binding", MARKER_BINDING.to_string()),
        ],
    )
}
