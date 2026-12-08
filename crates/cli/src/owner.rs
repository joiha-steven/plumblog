//! `blog setup owner`: the first owner without a browser (issue #451). It takes the same path
//! as the setup page: a one-time setup code (stored hashed, only while no user exists), then
//! `POST /api/auth/setup` on the site, so the Worker's limiter, constant-time compare and
//! one-owner guard all apply. The code lives only in this process: never printed, never saved.
//! The password is stretched here as the browser does, so the site never sees it either.

use crate::cloudflare::Client;
use crate::d1::{self, Database};
use crate::deploy::{self, Lock};
use crate::setup::{self, Context, Failure, Run, code_hash, printable};
use crate::site_api::{self, SiteError};
use crate::text::{Code, Text};
use plumblog_auth::password::{STRETCH_ITERATIONS, STRETCHED_LEN, stretch_salt};
use plumblog_i18n::{Key, key};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::num::NonZeroU32;
use std::time::Duration;

/// As the setup page asks (`MIN_PASSWORD`, web/admin/src/auth/screens.ts). The site only ever
/// sees the stretched value, so the length can only be checked where the password is typed.
pub const MIN_PASSWORD: usize = 12;
/// More than any password manager makes; a bound so a wrong pipe is not read whole.
const MAX_PASSWORD_BYTES: u64 = 4096;
/// As crates/worker/src/api/fields.rs.
const MAX_LOGIN: usize = 64;
const MAX_NAME: usize = 100;
/// How long the new code lives (ms): it is used seconds later, by this process only.
const CODE_TTL_MS: i64 = 10 * 60 * 1000;
const TIMEOUT: Duration = Duration::from_secs(60);

/// The account to create.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub login: String,
    /// Shown on posts; the login when `None`.
    pub name: Option<String>,
    /// The author address; made from the login when `None`.
    pub slug: Option<String>,
    /// Tests only ([`site_api::BASE_ENV`]).
    pub base_override: Option<String>,
}

/// Where the password comes from; called at most once, after every check that needs none.
pub type Password<'a> = &'a mut dyn FnMut() -> Result<String, Failure>;

struct Account {
    login: String,
    name: String,
    slug: String,
}

fn fail(text: &Text, code: Code, k: Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, text, k, args)
}

/// The password on the first line of `input` (`--password-stdin`): the line ending is not part
/// of it, spaces are.
///
/// # Errors
/// `setup.password_input` when there is none, or it is not UTF-8 text.
pub fn password_line(input: &mut dyn BufRead, text: &Text) -> Result<String, Failure> {
    let mut line = String::new();
    let read = input.take(MAX_PASSWORD_BYTES).read_line(&mut line);
    let line = line.strip_suffix('\n').unwrap_or(&line);
    let line = line.strip_suffix('\r').unwrap_or(line);
    if read.is_err() || line.is_empty() {
        return Err(fail(
            text,
            Code::OwnerPasswordInput,
            key!("cli.error.owner_password_empty"),
            &[],
        ));
    }
    Ok(line.to_string())
}

/// The password typed twice at a terminal; `ask` shows its prompt and reads without echo.
///
/// # Errors
/// `setup.password_input` when the terminal cannot be read or the two differ.
pub fn password_prompt(
    ask: &mut dyn FnMut(&str) -> std::io::Result<String>,
    text: &Text,
) -> Result<String, Failure> {
    let mut one = |k: Key| {
        ask(&text.t(k, &[("min", MIN_PASSWORD.to_string())])).map_err(|e| {
            fail(
                text,
                Code::OwnerPasswordInput,
                key!("cli.error.owner_password_terminal"),
                &[("detail", e.to_string())],
            )
        })
    };
    let first = one(key!("cli.owner.prompt"))?;
    // Said before it is typed again.
    long_enough(&first, text)?;
    if one(key!("cli.owner.prompt_again"))? != first {
        return Err(fail(
            text,
            Code::OwnerPasswordInput,
            key!("cli.error.owner_password_mismatch"),
            &[],
        ));
    }
    Ok(first)
}

fn long_enough(password: &str, text: &Text) -> Result<(), Failure> {
    if password.chars().count() >= MIN_PASSWORD {
        return Ok(());
    }
    Err(fail(
        text,
        Code::OwnerPasswordShort,
        key!("cli.error.owner_password_short"),
        &[("min", MIN_PASSWORD.to_string())],
    ))
}

/// An author address from the login: lowercase letters and digits, single hyphens.
fn slug_from(login: &str) -> String {
    let words: Vec<String> = login
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let slug = words.join("-");
    if plumblog_model::slug::is_valid(&slug, plumblog_model::slug::MAX_TAXON) {
        slug
    } else {
        "owner".to_string()
    }
}

/// The rules the site checks, checked before anything is asked or written.
fn account(opts: &Options, text: &Text) -> Result<Account, Failure> {
    let ok = |v: &str, max| {
        !v.is_empty() && v.chars().count() <= max && !v.chars().any(char::is_control)
    };
    let invalid = |flag: &str| {
        fail(
            text,
            Code::OwnerFieldInvalid,
            key!("cli.error.owner_invalid"),
            &[("flag", flag.to_string())],
        )
    };
    let login = opts.login.trim().to_string();
    if !ok(&login, MAX_LOGIN) {
        return Err(invalid("--login"));
    }
    let name = opts.name.as_deref().unwrap_or(&login).trim().to_string();
    if !ok(&name, MAX_NAME) {
        return Err(invalid("--name"));
    }
    let slug = match &opts.slug {
        Some(s) => s.clone(),
        None => slug_from(&login),
    };
    if !plumblog_model::slug::is_valid(&slug, plumblog_model::slug::MAX_TAXON) {
        return Err(invalid("--slug"));
    }
    Ok(Account { login, name, slug })
}

/// PBKDF2-SHA256 as web/admin/src/auth/stretch.ts, base64url of 32 bytes.
fn stretch(site_id: &str, login: &str, password: &str) -> String {
    let mut out = [0u8; STRETCHED_LEN];
    ring::pbkdf2::derive(
        ring::pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(STRETCH_ITERATIONS).unwrap_or(NonZeroU32::MIN),
        stretch_salt(site_id, login).as_bytes(),
        password.as_bytes(),
        &mut out,
    );
    plumblog_auth::base64url::encode(&out)
}

/// The three anonymous calls, as the setup page makes them.
struct Site {
    agent: ureq::Agent,
    base: String,
    origin: String,
}

struct Answer {
    body: Value,
    cookie: Option<String>,
}

impl Site {
    fn answer(
        sent: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<Answer, SiteError> {
        let resp = sent.map_err(|e| SiteError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        // `name=value` of the session cookie; the attributes are the browser's business.
        let cookie = resp
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("__Host-plumblog_session="))
            .and_then(|v| v.split(';').next())
            .map(str::to_string);
        let text = resp
            .into_body()
            .read_to_string()
            .map_err(|e| SiteError::Network(format!("reading the reply: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(site_api::parse_error(status, &text, None));
        }
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).map_err(|_| SiteError::BadReply {
                status,
                excerpt: "not JSON".into(),
            })?
        };
        Ok(Answer { body, cookie })
    }

    fn params(&self) -> Result<Value, SiteError> {
        let url = format!("{}/api/auth/params", self.base);
        Self::answer(self.agent.get(&url).call()).map(|a| a.body)
    }

    /// A write, with the `Origin` the site's CSRF check wants. Never retried.
    fn post(&self, path: &str, body: &Value, cookie: Option<&str>) -> Result<Answer, SiteError> {
        let mut req = self
            .agent
            .post(format!("{}{path}", self.base))
            .header("Origin", &self.origin)
            .content_type("application/json");
        if let Some(c) = cookie {
            req = req.header("Cookie", c);
        }
        Self::answer(req.send(body.to_string().as_bytes()))
    }
}

fn unreachable(run: &Run, origin: &str, e: &SiteError) -> Failure {
    fail(
        run.cx.text,
        Code::OwnerSiteUnreachable,
        key!("cli.error.owner_site"),
        &[
            ("site", origin.to_string()),
            ("detail", printable(&e.to_string())),
        ],
    )
}

fn exists(text: &Text) -> Failure {
    fail(text, Code::OwnerExists, key!("cli.error.owner_exists"), &[])
}

/// The site's id and stretch cost, read as the setup page reads them.
fn site_id(run: &Run, site: &Site) -> Result<String, Failure> {
    let p = site
        .params()
        .map_err(|e| unreachable(run, &site.origin, &e))?;
    let id = p.get("site_id").and_then(Value::as_str);
    let iterations = p.get("stretch_iterations").and_then(Value::as_u64);
    match id {
        // A different cost would make a password nobody can sign in with.
        Some(id) if iterations == Some(u64::from(STRETCH_ITERATIONS)) => Ok(id.to_string()),
        _ => Err(unreachable(
            run,
            &site.origin,
            &SiteError::BadReply {
                status: 200,
                excerpt: format!(
                    "stretch_iterations {iterations:?}, this blog uses {STRETCH_ITERATIONS}: \
                     run blog deploy, or update blog"
                ),
            },
        )),
    }
}

/// `blog setup owner`.
///
/// # Errors
/// [`Failure`] with a stable code. Nothing it says holds the code or the password.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &Options,
    password: Password,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let account = account(opts, cx.text)?;
    let _lock = Lock::take(cx)?;
    let (state, deployed) = deploy::start(client, account_id, cx)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state,
        secrets: Vec::new(),
    };
    let db = Database::new(client, deployed.db_id.clone());
    crate::admin::check_ours(&run, &deployed.worker, &db)?;
    if d1::has_users(&db).map_err(|e| run.api(&e))? {
        return Err(exists(cx.text));
    }
    let (agent, base) = site_api::connect(&deployed.origin, opts.base_override.as_deref(), TIMEOUT)
        .map_err(|e| unreachable(&run, &deployed.origin, &e))?;
    let site = Site {
        agent,
        base,
        origin: deployed.origin.clone(),
    };
    // Reaches the site before the password is asked: not deployed yet is said at once.
    let site_id = site_id(&run, &site)?;
    let password = password()?;
    long_enough(&password, cx.text)?;
    create(&mut run, &db, &site, &site_id, &account, &password)
}

/// The code, then the claim with it. The session the site answers with is ended at once.
fn create(
    run: &mut Run,
    db: &Database,
    site: &Site,
    site_id: &str,
    account: &Account,
    password: &str,
) -> Result<(), Failure> {
    let code = run.random(setup::new_setup_code())?;
    let stretched = stretch(site_id, &account.login, password);
    let now = run.cx.now_ms;
    let written = d1::put_setup_code(db, &code_hash(&code), now + CODE_TTL_MS, now)
        .map_err(|e| run.api(&e))?;
    if !written {
        return Err(exists(run.cx.text));
    }
    let body = json!({
        "code": code,
        "login": account.login,
        "slug": account.slug,
        "display_name": account.name,
        "password": stretched,
    });
    let answer = match site.post("/api/auth/setup", &body, None) {
        Ok(a) => a,
        Err(SiteError::Refused { status, code }) => {
            return Err(fail(
                run.cx.text,
                Code::OwnerRefused,
                key!("cli.error.owner_refused"),
                &[("reply", printable(&format!("{status} {code}")))],
            ));
        }
        // The request may have landed: say so instead of "try again".
        Err(e) => {
            return Err(fail(
                run.cx.text,
                Code::OwnerSiteUnreachable,
                key!("cli.error.owner_uncertain"),
                &[
                    ("site", site.origin.clone()),
                    ("detail", printable(&e.to_string())),
                ],
            ));
        }
    };
    run.line(
        key!("cli.owner.created"),
        &[("login", printable(&account.login))],
    );
    run.line(
        key!("cli.owner.next"),
        &[("url", format!("{}/admin/", site.origin))],
    );
    // Nothing here uses the session: end it. Best effort, it expires by itself otherwise.
    if let Some(cookie) = &answer.cookie
        && site
            .post("/api/auth/logout", &json!({}), Some(cookie))
            .is_err()
    {
        run.line(key!("cli.owner.session_left"), &[]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{slug_from, stretch};

    /// The same value web/admin/src/auth/stretch.ts gives (tools/worker-test/owner-cli.test.mjs
    /// asserts it too), so a password set here signs in on the sign-in page.
    #[test]
    fn the_password_is_stretched_as_the_browser_does() {
        assert_eq!(
            stretch("site-1", "\u{dc}nal Owner", "correct horse battery"),
            "ckHgsSDWB0R4OIaW8GXRYuZ8Y_CywCPYpKxIj6MdeaA"
        );
    }

    #[test]
    fn a_slug_comes_from_the_login() {
        for (login, want) in [
            ("Steven", "steven"),
            ("jo.e@example.com", "jo-e-example-com"),
            ("--", "owner"),
        ] {
            assert_eq!(slug_from(login), want, "{login}");
        }
    }
}
