//! The Worker secrets that hold a narrow token: the statistics one while the stats plugin is on,
//! the updater's while the owner's switch "Allow updates from the admin" is on. `blog setup` and
//! `blog deploy` bring them up to date, so the owner makes one token, once.

use crate::admin;
use crate::cloudflare::Client;
use crate::cloudflare::token::narrow;
use crate::d1::Database;
use crate::deploy::{self, Lock, Site};
use crate::setup::{self, Context, Failure, Run};
use plumblog_i18n::{Key, key};
use plumblog_model::api::ADMIN_UPDATES_SETTING;
use plumblog_model::cloudflare::{STATS_TOKEN_GROUPS, UPDATER_TOKEN_GROUPS};
use plumblog_model::{STATS_ACCOUNT_ID, STATS_PLUGIN, STATS_READ_TOKEN};
use serde_json::Value;
use std::io::Write;

/// The Worker secret of the admin's updater (`crates/worker/js/update-cloudflare.mjs`).
pub const UPDATE_SECRET: &str = "UPDATE_TOKEN";

/// Makes what is missing and removes what is switched off. Never stops a deploy: a failure is
/// one warning line that says why. A folder with no site is left to the command that follows.
pub fn sync(client: &mut Client, account_id: Option<&str>, cx: &Context, out: &mut dyn Write) {
    let Ok(_lock) = Lock::take(cx) else { return };
    let Ok((state, site)) = deploy::start(client, account_id, cx) else {
        return;
    };
    let mut run = Run {
        client,
        cx,
        out,
        state,
        secrets: Vec::new(),
    };
    if let Err(f) = bring_up_to_date(&mut run, &site) {
        run.line(key!("cli.narrow.skipped"), &[("reason", f.message)]);
    }
}

/// `blog stats connect` with no token of the owner's: a new one, stored.
///
/// # Errors
/// [`Failure`] with a plain message; no token appears in it.
pub fn connect_stats(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let _lock = Lock::take(cx)?;
    let (state, site) = deploy::start(client, account_id, cx)?;
    let mut run = Run {
        client,
        cx,
        out,
        state,
        secrets: Vec::new(),
    };
    check_ours(&run, &site)?;
    store(&mut run, &site, &Use::STATS)
}

/// What one narrow token is for.
struct Use {
    /// Ends the token's name on Cloudflare.
    name: &'static str,
    secret: &'static str,
    groups: &'static [&'static str],
    stored: Key,
}

impl Use {
    const STATS: Self = Self {
        name: "stats",
        secret: STATS_READ_TOKEN,
        groups: STATS_TOKEN_GROUPS,
        stored: key!("cli.narrow.stats_stored"),
    };
    const UPDATER: Self = Self {
        name: "updater",
        secret: UPDATE_SECRET,
        groups: UPDATER_TOKEN_GROUPS,
        stored: key!("cli.narrow.updater_stored"),
    };

    fn token_name(&self, site: &Site) -> String {
        format!("plumblog {} {}", site.worker, self.name)
    }
}

fn bring_up_to_date(run: &mut Run, site: &Site) -> Result<(), Failure> {
    let db = Database::new(run.client, site.db_id.clone());
    let stats_on = db
        .rows("SELECT enabled FROM plugins WHERE id = ?", &[STATS_PLUGIN])
        .map_err(|e| run.api(&e))?
        .first()
        .is_some_and(|r| r.get("enabled").and_then(Value::as_i64) == Some(1));
    let updates_on = db
        .rows(
            "SELECT value_json FROM settings WHERE key = ?",
            &[ADMIN_UPDATES_SETTING],
        )
        .map_err(|e| run.api(&e))?
        .first()
        .is_some_and(|r| r.get("value_json").and_then(Value::as_str) == Some("true"));
    let secrets = setup::script_secrets(run.client, &site.worker)
        .map_err(|e| run.api(&e))?
        .unwrap_or_default();
    let has = |name: &str| secrets.iter().any(|s| s == name);
    let mut wanted = Vec::new();
    if stats_on && !(has(STATS_READ_TOKEN) && has(STATS_ACCOUNT_ID)) {
        wanted.push(Use::STATS);
    }
    if updates_on && !has(UPDATE_SECRET) {
        wanted.push(Use::UPDATER);
    }
    let drop_updater = !updates_on && has(UPDATE_SECRET);
    if wanted.is_empty() && !drop_updater {
        return Ok(());
    }
    check_ours(run, site)?;
    for wanted in &wanted {
        store(run, site, wanted)?;
    }
    if drop_updater {
        remove_updater(run, site)?;
    }
    Ok(())
}

/// Never put a secret on a Worker of the same name that is not this folder's site.
fn check_ours(run: &Run, site: &Site) -> Result<(), Failure> {
    let db = Database::new(run.client, site.db_id.clone());
    admin::check_ours(run, &site.worker, &db)
}

fn store(run: &mut Run, site: &Site, what: &Use) -> Result<(), Failure> {
    let name = what.token_name(site);
    let token =
        narrow::mint(run.client, &site.account, &name, what.groups).map_err(|e| run.api(&e))?;
    let mut put = setup::put_secret(run, &site.worker, what.secret, token.value.expose());
    if put.is_ok() && what.secret == STATS_READ_TOKEN {
        // The SQL API's URL names the account; the Worker cannot learn it any other way.
        put = setup::put_secret(run, &site.worker, STATS_ACCOUNT_ID, &site.account);
    }
    if let Err(f) = put {
        // A token nothing holds is not left behind; the next run makes another.
        let _ = narrow::retire(run.client, &name, None);
        return Err(f);
    }
    narrow::retire(run.client, &name, Some(&token.id)).map_err(|e| run.api(&e))?;
    run.line(what.stored, &[("name", name)]);
    Ok(())
}

fn remove_updater(run: &mut Run, site: &Site) -> Result<(), Failure> {
    setup::delete_secret(run, &site.worker, UPDATE_SECRET)?;
    run.line(key!("cli.narrow.updater_removed"), &[]);
    // The owner's token may not (or no longer) manage tokens: the secret is gone either way.
    let _ = narrow::retire(run.client, &Use::UPDATER.token_name(site), None);
    Ok(())
}
