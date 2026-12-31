//! `blog setup`: creates or finds everything a blog needs on Cloudflare. Idempotent: every
//! step looks up (what the Worker is bound to, else by name) before creating, and `site.local.toml` is written after each step,
//! so a re-run after any failure resumes and never duplicates (docs/ARCHITECTURE.md,
//! Site-specific state).

use crate::cloudflare::{ApiError, ApiToken, Call, Client, Endpoint, TokenError, token};
use crate::d1::{self, Database};
use crate::migrations::{self, Migration};
use crate::region::{self, Region, Store};
use crate::state::{self, D1State, FailedMigration, R2State, SiteState, StateError};
use crate::text::{Code, Text};
use crate::{excerpt_auto, listing, tag_keys, taxon_counts};
use plumblog_i18n::{Key, key};
use plumblog_store::{
    LIMIT_KEY_EPOCH_KEY, ORIGIN_KEY, SITE_ID_KEY, SITE_LANG_KEY, TURNSTILE_SITE_KEY,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

mod adopt;
mod known;
mod migrate;
mod resources;
mod settings;
mod turnstile;
pub use self::adopt::{Confirm, adoptable_name, ask as ask_adopt, ask_stdin as ask_adopt_stdin};
use self::known::known;
pub(crate) use self::known::{
    bucket_binding, bucket_exists, correct, d1_binding, database_by_id, live_stores, settle_jobs,
};
pub(crate) use self::migrate::{apply_migrations, apply_migrations_undoing_to};
use self::resources::{
    Existing, bucket, check_existing, database, existing_script, resolve_origin, worker,
};
pub(crate) use self::resources::{
    delete_secret, jobs_database, migration_error, put_secret, script_bindings, script_secrets,
    secret_line, workers_dev_enabled, workers_subdomain,
};
use self::settings::{rotate_limit_key, setup_code, write_settings};
use self::turnstile::{turnstile, turnstile_hosts, turnstile_off};

/// Worker name when neither `--name` nor `site.local.toml` gives one.
pub const DEFAULT_NAME: &str = "plumblog";
/// How to restore the database to a bookmark (`blog rollback --db`).
pub const ROLLBACK_COMMAND: &str = "blog rollback --db {bookmark} --yes";
/// Longest worker name: `<name>-media` must stay a valid R2 bucket name (63).
pub(crate) const MAX_NAME: usize = 50;
/// Setup code lifetime, as the Worker checks it (`setup_code_expires_at`, ms).
const SETUP_CODE_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// Same size as `SITE_ID_BYTES` in crates/worker/src/api/auth.rs.
const SITE_ID_BYTES: usize = 16;
/// `WEBHOOK_KEY`: base64 of this many random bytes (`plumblog_webhook::KEY_LEN`).
const WEBHOOK_KEY_BYTES: usize = 32;
pub const WEBHOOK_KEY: &str = "WEBHOOK_KEY";
/// `LIMIT_KEY`: 64 hex characters (32 random bytes), the master of the limiter keys the Worker
/// derives (`crates/worker/src/limit_key.rs`). Not in D1, so the limiter rows name no address.
pub const LIMIT_KEY: &str = "LIMIT_KEY";
/// How long after a rotation the Worker still reads the previous epoch (`CARRY_MS` there).
const LIMIT_KEY_CARRY_MS: i64 = 20 * 60 * 1000;
pub const TURNSTILE_SECRET: &str = "TURNSTILE_SECRET";
/// Cloudflare's "script not found" (wrangler: `WORKER_NOT_FOUND_ERR_CODE`).
pub(crate) const SCRIPT_NOT_FOUND: i64 = 10007;
/// Readable setup code alphabet: no 0/O, 1/I. 32 letters, so one byte & 31 is uniform.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_GROUPS: usize = 4;
const CODE_GROUP_LEN: usize = 5;
/// Placeholder Worker until `blog deploy`: 503, no body, so secrets can attach to a script.
const PLACEHOLDER_JS: &str =
    "export default { fetch() { return new Response(null, { status: 503 }); } };\n";
/// Plain-text binding that marks a script as this site's (value: `script_marker` in state).
/// A binding, not a script tag: the upload metadata docs and wrangler 4.160.0 send no tags,
/// and a binding is kept on every version because `blog deploy` sends it again.
pub const MARKER_BINDING: &str = "PLUMBLOG_SITE_ID";
/// Random bytes of a new marker.
const MARKER_BYTES: usize = 16;

/// Turnstile, as asked on the command line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turnstile {
    #[default]
    On,
    /// `--no-turnstile` alone: refused.
    OffUnconfirmed,
    /// `--no-turnstile --yes-i-understand`.
    Off,
}

impl Turnstile {
    #[must_use]
    pub fn from_flags(no_turnstile: bool, yes_i_understand: bool) -> Self {
        match (no_turnstile, yes_i_understand) {
            (false, _) => Self::On,
            (true, false) => Self::OffUnconfirmed,
            (true, true) => Self::Off,
        }
    }
}

/// What the owner said about the workers.dev address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WorkersDev {
    /// Nothing: the stored setting stays.
    #[default]
    AsStored,
    /// `--keep-workers-dev`.
    Keep,
    /// `--no-keep-workers-dev`: workers.dev redirects to the domain again.
    Redirect,
}

/// What the owner asked for on the command line.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub name: Option<String>,
    pub domain: Option<String>,
    /// `--alias`: more hosts next to the domain; merged with the stored ones.
    pub aliases: Vec<String>,
    /// `--remove-alias`: hosts to drop from the stored aliases and detach from this Worker.
    pub remove_aliases: Vec<String>,
    /// `--keep-workers-dev` / `--no-keep-workers-dev`.
    pub workers_dev: WorkersDev,
    pub turnstile: Turnstile,
    /// Allows replacing an origin already stored in the database with a computed one.
    pub change_origin: bool,
    /// Forgets a recorded failed migration (after restoring by hand) so migrations run again.
    pub clear_failed_migration: bool,
    /// Moves the limiter keys to the next epoch (see [`rotate_limit_key`]).
    pub rotate_limit_key: bool,
    /// `--region`: where a new database and bucket are created ([`Region`] names).
    pub region: Option<String>,
    /// Asks the person for it; `None` when nobody is at a terminal.
    pub ask: Option<region::Ask>,
    /// `--adopt`: the Worker of a blog made elsewhere (the Deploy to Cloudflare button) to
    /// take over; never makes one.
    pub adopt: Option<String>,
    /// Asks the person before taking one over; `None` when nobody is at a terminal, and then
    /// only `adopt` says yes.
    pub confirm: Option<Confirm>,
}

/// How [`run`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    Ready,
    /// The Worker serves the blog but has no marker, so storing the token must wait for
    /// `blog deploy`.
    DeployFirst,
}

/// Everything a run needs besides the API.
pub struct Context<'a> {
    /// Where `site.local.toml` lives.
    pub dir: &'a Path,
    pub migrations: &'a [Migration],
    /// Unix time in milliseconds.
    pub now_ms: i64,
    pub text: &'a Text,
}

/// Why setup stopped: a stable code and the message in the owner's language.
#[derive(Debug)]
pub struct Failure {
    pub code: Code,
    pub message: String,
}

impl Failure {
    pub(crate) fn api(e: &ApiError, text: &Text) -> Self {
        Self {
            code: e.code(),
            message: e.message(text),
        }
    }

    pub(crate) fn token(e: &TokenError, text: &Text) -> Self {
        Self {
            code: e.code(),
            message: e.message(text),
        }
    }

    pub(crate) fn new(code: Code, text: &Text, key: Key, args: &[(&str, String)]) -> Self {
        Self {
            code,
            message: text.t(key, args),
        }
    }
}

/// Text from Cloudflare, safe on a terminal.
pub(crate) fn printable(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// 1-50 of `a-z 0-9 -`, not starting or ending with `-`: valid as a Worker, D1, R2 and
/// workers.dev label. Never ending in `-jobs`: blog `foo-jobs` would take blog `foo`'s plugin
/// Worker and its D1 in the same account.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.ends_with(crate::names::PLUGIN_WORKER_SUFFIX)
}

/// A host name as the `origin` setting needs it: lowercase ASCII labels, at least two, no
/// scheme, port, path or trailing dot. `None` if it is not one.
#[must_use]
pub fn normalize_domain(input: &str) -> Option<String> {
    let host = input.trim().to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let ok = host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len())
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        });
    ok.then_some(host)
}

/// Standard base64 with padding, the form `WEBHOOK_KEY` is read in (plumblog-webhook b64).
pub(crate) fn base64_std(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(A[((n >> (18 - 6 * i)) & 0x3f) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A new `WEBHOOK_KEY` value.
///
/// # Errors
/// The OS random source failed.
pub fn new_webhook_key() -> Result<String, getrandom::Error> {
    let mut b = [0u8; WEBHOOK_KEY_BYTES];
    getrandom::getrandom(&mut b)?;
    Ok(base64_std(&b))
}

/// A new `LIMIT_KEY` value: 64 lowercase hex characters.
///
/// # Errors
/// The OS random source failed.
pub fn new_limit_key() -> Result<String, getrandom::Error> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b)?;
    Ok(b.iter().fold(String::with_capacity(64), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    }))
}

/// A new setup code: 20 letters and digits in groups of 5 (100 random bits).
///
/// # Errors
/// The OS random source failed.
pub fn new_setup_code() -> Result<String, getrandom::Error> {
    let mut b = [0u8; CODE_GROUPS * CODE_GROUP_LEN];
    getrandom::getrandom(&mut b)?;
    let groups: Vec<String> = b
        .chunks(CODE_GROUP_LEN)
        .map(|g| {
            g.iter()
                .map(|x| char::from(CODE_ALPHABET[usize::from(x & 31)]))
                .collect()
        })
        .collect();
    Ok(groups.join("-"))
}

/// What the Worker stores for a code: lowercase hex SHA-256 (api/auth.rs `code_hash`).
#[must_use]
pub fn code_hash(code: &str) -> String {
    plumblog_auth::base64url::hex(&plumblog_auth::sha256::sha256(code.as_bytes()))
}

/// A new site id `value_json`, as api/auth.rs `site_id` makes it: a JSON string of
/// base64url (no padding) of 16 random bytes.
///
/// # Errors
/// The OS random source failed.
pub fn new_site_id_json() -> Result<String, getrandom::Error> {
    let mut b = [0u8; SITE_ID_BYTES];
    getrandom::getrandom(&mut b)?;
    Ok(json_string(&plumblog_auth::base64url::encode(&b)))
}

/// A new script marker: 32 lowercase hex characters.
///
/// # Errors
/// The OS random source failed.
pub fn new_marker() -> Result<String, getrandom::Error> {
    let mut b = [0u8; MARKER_BYTES];
    getrandom::getrandom(&mut b)?;
    Ok(plumblog_auth::base64url::hex(&b))
}

fn json_string(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

#[derive(Deserialize)]
struct NamedD1 {
    uuid: String,
    name: String,
}

#[derive(Deserialize)]
struct NamedBucket {
    name: String,
}

#[derive(Deserialize)]
struct SecretName {
    name: String,
}

#[derive(Deserialize)]
struct WidgetItem {
    sitekey: String,
    name: String,
    #[serde(default)]
    domains: Vec<String>,
}

#[derive(Deserialize)]
struct WidgetSecret {
    sitekey: String,
    secret: String,
}

/// One run: the API, the owner's language, the output and the state file.
pub(crate) struct Run<'a> {
    pub(crate) client: &'a Client,
    pub(crate) cx: &'a Context<'a>,
    pub(crate) out: &'a mut dyn Write,
    pub(crate) state: SiteState,
    /// Secrets of this run, kept out of the state file.
    pub(crate) secrets: Vec<ApiToken>,
}

impl Run<'_> {
    pub(crate) fn t(&self, key: Key, args: &[(&str, String)]) -> String {
        self.cx.text.t(key, args)
    }

    pub(crate) fn line(&mut self, key: Key, args: &[(&str, String)]) {
        let l = self.t(key, args);
        // A closed stdout must not stop setup halfway; the state file still records it all.
        let _ = writeln!(self.out, "{l}");
    }

    /// A line that is data, not a message (`--json` output).
    pub(crate) fn raw(&mut self, line: &str) {
        let _ = writeln!(self.out, "{line}");
    }

    fn status(&self, created: bool) -> String {
        self.t(
            if created {
                key!("cli.setup.status_created")
            } else {
                key!("cli.setup.status_reused")
            },
            &[],
        )
    }

    pub(crate) fn api(&self, e: &ApiError) -> Failure {
        Failure::api(e, self.cx.text)
    }

    /// Applies `change` to `site.local.toml` as it is on disk now (read-modify-write, under
    /// the folder lock) and keeps what was saved as this run's view. Never writes back a
    /// whole copy read earlier.
    pub(crate) fn update(&mut self, change: impl FnOnce(&mut SiteState)) -> Result<(), Failure> {
        let secrets: Vec<&ApiToken> = self.secrets.iter().collect();
        let saved = state::update(self.cx.dir, &secrets, change)
            .map_err(|e| state_failure(&e, self.cx.text))?;
        self.state = saved;
        Ok(())
    }

    pub(crate) fn random<T>(&self, r: Result<T, getrandom::Error>) -> Result<T, Failure> {
        r.map_err(|e| {
            Failure::new(
                Code::Internal,
                self.cx.text,
                key!("cli.error.internal"),
                &[("detail", format!("random source: {e}"))],
            )
        })
    }

    /// Lists, finds by name, else creates; if creating fails, lists again, since a lost
    /// reply or a concurrent run may have created it (names are unique per account).
    /// `choose` runs only when something is about to be created.
    fn find_or_create<T, C>(
        &mut self,
        find: impl Fn(&Client) -> Result<Option<T>, ApiError>,
        choose: impl FnOnce(&mut Self) -> Result<C, Failure>,
        create: impl FnOnce(&Client, C) -> Result<T, ApiError>,
    ) -> Result<(T, bool), Failure> {
        if let Some(found) = find(self.client).map_err(|e| self.api(&e))? {
            return Ok((found, false));
        }
        let chosen = choose(self)?;
        match create(self.client, chosen) {
            Ok(made) => Ok((made, true)),
            Err(e) => match find(self.client) {
                Ok(Some(found)) => Ok((found, false)),
                _ => Err(self.api(&e)),
            },
        }
    }

    /// The region of a database or bucket about to be created, saved before the call so a
    /// re-run puts the other one in the same place. A bucket whose database exists (`db`) goes
    /// where the database was meant to go, else where it is, whatever `--region` says now.
    fn region_for_new(&mut self, opts: &Options, db: Option<&D1State>) -> Result<Region, Failure> {
        let given = region_of(opts.region.as_deref(), self.cx.text)?;
        let follow = match db {
            Some(db) => match self.saved_region()? {
                Some(r) if r != Region::Auto => Some(r),
                _ => region::of_database(self, &db.id),
            },
            None => None,
        };
        if let (Some(used), Some(given)) = (follow, given)
            && used != given
        {
            self.line(
                key!("cli.region.follows_database"),
                &[
                    ("given", given.name().to_string()),
                    ("used", used.name().to_string()),
                ],
            );
        }
        // The saved value is read only when needed: a bad one must not stop a run that does
        // not depend on it.
        let known = match follow.or(given) {
            Some(r) => Some(r),
            None => self.saved_region()?,
        };
        let region = match (known, opts.ask) {
            (Some(r), _) => r,
            (None, None) => Region::Auto,
            (None, Some(ask)) => {
                ask(self.out, self.cx.text).ok_or_else(|| region_invalid("", self.cx.text))?
            }
        };
        self.update(|s| s.region = Some(region.name().to_string()))?;
        Ok(region)
    }

    /// The region `site.local.toml` holds; a value `blog` never writes is an error naming it.
    fn saved_region(&self) -> Result<Option<Region>, Failure> {
        let Some(value) = self.state.region.as_deref() else {
            return Ok(None);
        };
        Region::parse(value).map(Some).ok_or_else(|| {
            Failure::new(
                Code::RegionInvalid,
                self.cx.text,
                key!("cli.error.region_saved_invalid"),
                &self.saved_region_args(value),
            )
        })
    }

    fn saved_region_args(&self, value: &str) -> [(&'static str, String); 3] {
        [
            ("path", state::path(self.cx.dir).display().to_string()),
            ("region", printable(value)),
            ("names", region::names()),
        ]
    }

    /// Said when a database or bucket was already there.
    fn existing_data_notes(&mut self) {
        self.line(key!("cli.region.cannot_move"), &[]);
        if let Some(value) = self.state.region.clone()
            && Region::parse(&value).is_none()
        {
            let args = self.saved_region_args(&value);
            self.line(key!("cli.region.saved_ignored"), &args);
        }
    }

    /// What to compare an existing database or bucket with: `--region`, else the saved one.
    fn wanted_region(&self, opts: &Options) -> Option<Region> {
        let value = opts.region.as_deref().or(self.state.region.as_deref());
        value.and_then(Region::parse)
    }
}

fn region_invalid(value: &str, text: &Text) -> Failure {
    Failure::new(
        Code::RegionInvalid,
        text,
        key!("cli.error.region_invalid"),
        &[("region", printable(value)), ("names", region::names())],
    )
}

fn region_of(value: Option<&str>, text: &Text) -> Result<Option<Region>, Failure> {
    value
        .map(|v| Region::parse(v).ok_or_else(|| region_invalid(v, text)))
        .transpose()
}

pub(crate) fn state_failure(e: &StateError, text: &Text) -> Failure {
    match e {
        StateError::Unreadable(path, reason) => Failure::new(
            Code::StateUnreadable,
            text,
            key!("cli.error.state_unreadable"),
            &[("path", path.clone()), ("reason", reason.clone())],
        ),
        StateError::Unwritable(path, reason) => Failure::new(
            Code::StateUnwritable,
            text,
            key!("cli.error.state_unwritable"),
            &[("path", path.clone()), ("reason", reason.clone())],
        ),
    }
}

/// Checks the options before anything is called.
///
/// # Errors
/// `--no-turnstile` without `--yes-i-understand`, a bad name, domain or region.
pub fn check_options(opts: &Options, text: &Text) -> Result<(), Failure> {
    if opts.turnstile == Turnstile::OffUnconfirmed {
        return Err(Failure::new(
            Code::NoTurnstileUnconfirmed,
            text,
            key!("cli.error.no_turnstile_unconfirmed"),
            &[],
        ));
    }
    if let Some(n) = &opts.name
        && !valid_name(n)
    {
        return Err(Failure::new(
            Code::NameInvalid,
            text,
            key!("cli.error.name_invalid"),
            &[("name", printable(n)), ("max", MAX_NAME.to_string())],
        ));
    }
    if let Some(n) = &opts.adopt {
        adopt::check_name(n, text)?;
    }
    if let Some(d) = &opts.domain
        && normalize_domain(d).is_none()
    {
        return Err(Failure::new(
            Code::DomainInvalid,
            text,
            key!("cli.error.domain_invalid"),
            &[("domain", printable(d))],
        ));
    }
    crate::domains::check_aliases(opts, text)?;
    region_of(opts.region.as_deref(), text)?;
    Ok(())
}

/// A value given on the command line must match the one saved for this folder.
pub(crate) fn same_or_mismatch(
    saved: Option<&String>,
    given: Option<&String>,
    flag: &str,
    cx: &Context,
) -> Result<(), Failure> {
    match (saved, given) {
        (Some(s), Some(g)) if s != g => Err(Failure::new(
            Code::StateMismatch,
            cx.text,
            key!("cli.error.state_mismatch"),
            &[
                ("path", state::path(cx.dir).display().to_string()),
                ("flag", flag.to_string()),
                ("saved", s.clone()),
                ("given", g.clone()),
            ],
        )),
        _ => Ok(()),
    }
}

/// A folder belongs to one site: what this run names must be what the folder recorded.
fn same_site(
    st: &SiteState,
    account: &String,
    opts: &Options,
    domain: Option<&String>,
    cx: &Context,
) -> Result<(), Failure> {
    let worker = st.worker.as_ref();
    same_or_mismatch(
        st.account_id.as_ref(),
        Some(account),
        token::ACCOUNT_VAR,
        cx,
    )?;
    same_or_mismatch(worker, opts.name.as_ref(), "--name", cx)?;
    same_or_mismatch(worker, opts.adopt.as_ref(), "--adopt", cx)?;
    same_or_mismatch(st.domain.as_ref(), domain, "--domain", cx)
}

/// `blog setup`. Writes progress to `out` as each step finishes.
///
/// # Errors
/// [`Failure`] with a stable code; what finished before it is in `site.local.toml`.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &Options,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<Done, Failure> {
    let text = cx.text;
    check_options(opts, text)?;
    // The same lock as deploy and rollback: setup also migrates and writes the state.
    let _lock = crate::deploy::Lock::take(cx)?;
    let domain = opts.domain.as_deref().and_then(normalize_domain);
    let saved = state::load(cx.dir).map_err(|e| state_failure(&e, text))?;

    // 1. Token and account.
    let verified = token::verify(client, account_id).map_err(|e| Failure::token(&e, text))?;
    let account = verified.account.id.clone();
    let st = saved.unwrap_or_default();
    same_site(&st, &account, opts, domain.as_ref(), cx)?;
    let name = opts
        .adopt
        .clone()
        .or_else(|| opts.name.clone())
        .or_else(|| st.worker.clone())
        .unwrap_or_else(|| DEFAULT_NAME.to_string());
    let domain = domain.or_else(|| st.domain.clone());
    let (removed, stored, aliases) =
        crate::domains::plan_aliases(&st.aliases, opts, domain.as_deref(), text)?;
    // Older setups made the script without a marker; a recorded placeholder or deploy of this
    // very name says it is ours.
    let recorded = st.worker.as_deref() == Some(name.as_str())
        && (st.placeholder_version.is_some() || !st.deploys.is_empty());

    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    let account_name = printable(&verified.account.name);
    run.line(
        key!("cli.setup.account"),
        &[("name", account_name), ("id", verified.account.id.clone())],
    );

    // 5 (looked up first). A script of that name must be ours, or taken over with a clear yes,
    // before anything is created.
    let subdomain = workers_subdomain(client).map_err(|e| run.api(&e))?;
    let script = existing_script(&run, &name, recorded)?;
    let at = (domain.as_deref(), subdomain.as_deref());
    let adopted = adopt::if_unknown(&mut run, &name, opts, script.as_ref(), at)?;
    let live = script.is_some();
    let unmarked = script.as_ref().is_some_and(Existing::unmarked);
    let domain = domain.or_else(|| adopted.as_ref().and_then(|a| a.domain.clone()));

    // 8 (looked up first). The origin, and with --domain its zone, before anything changes.
    let (origin, zone_id) = resolve_origin(&run, &name, domain.as_deref(), subdomain.as_deref())?;
    let host = origin.trim_start_matches("https://").to_string();
    // Every alias zone is found now too, so a bad alias fails before anything changes.
    let alias_zones = crate::domains::alias_zones(&run, &aliases)?;
    let names = crate::names::Names::of(&name);
    let had = known(&run, &names, script.as_ref())?;
    let marker = run.random(new_marker())?;
    run.update(|s| {
        s.account_id = Some(account);
        s.worker = Some(name.clone());
        s.domain.clone_from(&domain);
        // New aliases are stored once attached, so a failed one is never kept.
        s.aliases.clone_from(&stored);
        crate::domains::apply_workers_dev(s, opts.workers_dev);
        if let Some(a) = adopted {
            a.save(s, marker);
        }
    })?;

    // 2. D1; an existing one must be ours and keep its origin unless told otherwise.
    let (db, db_created) = database(&mut run, &name, opts, &had)?;
    let database = Database::new(client, db);
    // An origin given explicitly (--domain) or confirmed (--change-origin) may replace the
    // stored one; a computed one (lost state, fresh folder) must not silently move the site.
    let may_change = opts.domain.is_some() || opts.change_origin;
    check_existing(&run, &database, &origin, may_change)?;
    run.update(|s| s.origin = Some(origin.clone()))?;
    run.line(key!("cli.setup.origin"), &[("origin", origin.clone())]);
    // 2b. The plugin Worker's own D1, where the blog's is.
    let blog_db = run.state.d1.clone().filter(|_| !db_created);
    let jobs = had.jobs_d1.as_ref();
    let (jobs_db, jobs_created) = jobs_database(&mut run, &names, opts, blog_db.as_ref(), jobs)?;
    let s = run.status(jobs_created);
    run.line(
        key!("cli.setup.d1"),
        &[("name", printable(&jobs_db.name)), ("status", s)],
    );

    // 3. R2, 4. migrations.
    let bucket_created = bucket(&mut run, &name, opts, !db_created, &had)?;
    if !(db_created && bucket_created) {
        run.existing_data_notes();
    }
    apply_migrations(&mut run, &database, opts.clear_failed_migration)?;

    // 5. The plugin Worker first (the blog's `JOBS` binding names it), then the placeholder
    // Worker and its workers.dev address.
    // A re-run on a site in anonymity mode: a plugin Worker made now starts with no logs.
    let quiet = crate::anonymity::on(&database).map_err(|e| run.api(&e))?;
    crate::deploy::jobs::ensure_worker(&mut run, &names, &jobs_db.id, quiet)?;
    let has_dev = subdomain.is_some();
    let secrets = worker(&mut run, &database, &name, script, has_dev, &host)?;
    // 5b, 6, 6b. WEBHOOK_KEY and LIMIT_KEY, created once ([`crate::generated_keys::put_keys`]).
    crate::generated_keys::put_keys(&mut run, &name, &database, &secrets, (live, true))?;

    // 7. Turnstile.
    if opts.turnstile == Turnstile::On {
        let hosts = turnstile_hosts(&run, &name, &host, subdomain.as_deref());
        turnstile(&mut run, &name, &database, &hosts, &secrets)?;
    } else {
        turnstile_off(&mut run, &name, &database, &secrets)?;
    }

    // 8. Custom domain and aliases, their zones already found.
    let main = domain.as_ref().zip(zone_id.as_ref());
    crate::domains::attach_all(&mut run, &name, main, &alias_zones, &removed)?;

    // 9. Settings, then 10. the setup code.
    write_settings(&mut run, &database, &origin)?;
    if opts.rotate_limit_key {
        rotate_limit_key(&mut run, &database)?;
    }
    setup_code(&mut run, &database, &origin)?;

    // 11.
    let (last, done) = if unmarked {
        (key!("cli.setup.done_unmarked"), Done::DeployFirst)
    } else {
        (key!("cli.setup.done"), Done::Ready)
    };
    run.line(last, &[("origin", origin)]);
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_domains() {
        for ok in ["blog", "my-blog-2", "a", "jobs", "jobs-blog", "foojobs"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            "-x",
            "x-",
            "My",
            "a_b",
            "a.b",
            &"x".repeat(51),
            "foo-jobs",
            "jobs-jobs",
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!(
            normalize_domain(" Blog.Example.COM ").as_deref(),
            Some("blog.example.com")
        );
        for bad in [
            "example",
            "https://a.b",
            "a.b/",
            "a.b:443",
            "a..b",
            "-a.b",
            "a.b.",
            "bl\u{f6}g.de",
        ] {
            assert_eq!(normalize_domain(bad), None, "{bad}");
        }
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        for (i, o) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64_std(i.as_bytes()), o);
        }
        assert_eq!(base64_std(&[0xfb, 0xff]), "+/8=");
    }

    #[test]
    fn setup_code_is_readable_and_hashes_like_the_worker() {
        let code = new_setup_code().unwrap();
        assert_eq!(code.len(), 23);
        assert!(
            code.split('-')
                .all(|g| g.len() == 5 && g.bytes().all(|b| CODE_ALPHABET.contains(&b)))
        );
        assert_ne!(code, new_setup_code().unwrap());
        // SHA-256("abc"), FIPS 180-2.
        assert_eq!(
            code_hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let id = new_site_id_json().unwrap();
        assert!(
            id.starts_with('"') && id.ends_with('"') && id.len() == 24,
            "{id}"
        );
    }
}
