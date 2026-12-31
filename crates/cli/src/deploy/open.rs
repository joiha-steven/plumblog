//! How every command but setup opens the site: the token, the account, and the database and
//! bucket the blog uses now ([`setup::live_stores`]), before the command's first write.

use crate::cloudflare::{Client, token};
use crate::setup::{self, Context, Failure, Run, same_or_mismatch, state_failure};
use crate::state::{self, D1State, SiteState};
use crate::text::Code;
use plumblog_i18n::key;
use std::io::Write;

/// The site as `blog setup` left it.
#[derive(Clone)]
pub(crate) struct Site {
    pub(crate) account: String,
    pub(crate) worker: String,
    pub(crate) origin: String,
    pub(crate) db_name: String,
    pub(crate) db_id: String,
    pub(crate) bucket: String,
    pub(crate) turnstile: bool,
    /// Custom domain host, if any.
    pub(crate) domain: Option<String>,
}

fn site(state: Option<&SiteState>, cx: &Context) -> Result<Site, Failure> {
    let not_set_up = || {
        Failure::new(
            Code::NotSetUp,
            cx.text,
            key!("cli.error.not_set_up"),
            &[("path", state::path(cx.dir).display().to_string())],
        )
    };
    let st = state.ok_or_else(not_set_up)?;
    let (Some(account), Some(worker), Some(origin), Some(d1), Some(r2)) =
        (&st.account_id, &st.worker, &st.origin, &st.d1, &st.r2)
    else {
        return Err(not_set_up());
    };
    Ok(Site {
        account: account.clone(),
        worker: worker.clone(),
        origin: origin.clone(),
        db_name: d1.name.clone(),
        db_id: d1.id.clone(),
        bucket: r2.bucket.clone(),
        turnstile: st.turnstile_site_key.is_some(),
        domain: st.domain.clone(),
    })
}

/// Loads the state, verifies the token, checks the account is the site's, and finds its
/// database and bucket. Writes nothing: for a command that only reads, or holds no lock.
pub(crate) fn start(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
) -> Result<(SiteState, Site), Failure> {
    look_up(client, account_id, cx, true)
}

/// [`start`] without asking for the database: `blog backup check` is how the owner of a lost
/// one learns which copy still restores.
pub(crate) fn start_bucket_only(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
) -> Result<(SiteState, Site), Failure> {
    look_up(client, account_id, cx, false)
}

fn look_up(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    needs_db: bool,
) -> Result<(SiteState, Site), Failure> {
    let saved = state::load(cx.dir).map_err(|e| state_failure(&e, cx.text))?;
    let mut site = site(saved.as_ref(), cx)?;
    let verified = token::verify(client, account_id.or(Some(site.account.as_str())))
        .map_err(|e| Failure::token(&e, cx.text))?;
    same_or_mismatch(
        Some(&site.account),
        Some(&verified.account.id),
        token::ACCOUNT_VAR,
        cx,
    )?;
    let run = Run {
        client,
        cx,
        out: &mut std::io::sink(),
        state: saved.unwrap_or_default(),
        secrets: Vec::new(),
    };
    let (d1, bucket) = setup::live_stores(&run, &site.worker, needs_db)?;
    // A new name alone is not taken over: `blog backup` names its files after the recorded one.
    if let Some(d1) = d1.filter(|d| d.id != site.db_id) {
        site.db_name = d1.name;
        site.db_id = d1.id;
    }
    site.bucket = bucket;
    Ok((run.state, site))
}

/// [`start`] for a command that writes, under the folder lock: a record of another database or
/// bucket than the Worker's is corrected and said.
pub(crate) fn open(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(SiteState, Site), Failure> {
    let (state, site) = start(client, account_id, cx)?;
    let mut run = Run {
        client,
        cx,
        out,
        state,
        secrets: Vec::new(),
    };
    record(&mut run, &site)?;
    Ok((run.state, site))
}

/// `site`'s database and bucket as this folder's record.
pub(super) fn record(run: &mut Run, site: &Site) -> Result<(), Failure> {
    let d1 = D1State {
        name: site.db_name.clone(),
        id: site.db_id.clone(),
    };
    setup::correct(run, &d1, &site.bucket)
}
