//! Test builds only (feature `contract-tests`): runs the store contract suite against the
//! real D1 binding, so `D1Store` is held to the same cases as the in-memory store.
//! `GET /__instance` echoes the harness's per-start token.
//! `GET /__contract` lists case names; `POST /__contract/<name>` empties the database and
//! runs one case. Cases share one database, so the caller runs them one at a time.
//! D1-only cases (`d1::selftest`) are listed and run the same way. `POST /__seed` empties the
//! database and saves the sample posts (search tests, local previews); `POST /__option`
//! stores one option value (options tests). `POST /__moderate` runs the real moderation
//! function (comments tests). `POST /__preview` renders a draft (form fields
//! `title`, `body`, `lang`) as the page it would publish as, for the admin mock.

use plumblog_model::{CommentId, RequestId, Role, UserId};
use plumblog_store::comment::moderate;
use plumblog_store::{Actor, Moderation, OptionOwner, SettingsStore, contract};
use plumblog_syslog::Scope;
use worker::{Env, Request, Response, Result};

use crate::d1::{D1Store, selftest};

const PREFIX: &str = "/__contract";
const SEED: &str = "/__seed";
const OPTION: &str = "/__option";
const MODERATE: &str = "/__moderate";
const PREVIEW: &str = "/__preview";
const INSTANCE: &str = "/__instance";
/// Per-start token the test harness passes with `--var`, so it can tell its own Worker from
/// another test file's that answers on the same port (tools/worker-test/harness.mjs).
const INSTANCE_VAR: &str = "PLUMBLOG_TEST_INSTANCE";

/// Second lock besides the cargo feature: the route empties the database, so it also needs
/// this variable, which only tools/wrangler.dev.toml sets.
const ENABLE_VAR: &str = "PLUMBLOG_CONTRACT_TESTS";

/// Whether this Worker may serve test routes (`/__contract`, `/__webhooks/...`).
pub fn enabled(env: &Env) -> bool {
    env.var(ENABLE_VAR).map(|v| v.to_string()).ok().as_deref() == Some("wipe-db")
}

/// `GET /__instance`: the harness's per-start token, so it can tell its own Worker.
pub fn instance(req: &Request, env: &Env) -> Option<Result<Response>> {
    if !enabled(env) || req.path() != INSTANCE || req.method().as_ref() != "GET" {
        return None;
    }
    let token = env
        .var(INSTANCE_VAR)
        .map(|v| v.to_string())
        .unwrap_or_default();
    Some(Response::ok(token))
}

pub async fn handle(req: &Request, env: &Env) -> Result<Option<Response>> {
    if !enabled(env) {
        return Ok(None);
    }
    let path = req.path();
    let method = req.method();
    let method = method.as_ref();
    // Empties the database and saves the sample site, so reader tests and local previews read
    // the same posts the sample pages show.
    // Writes one theme or plugin option the way the admin will (bumps the content version):
    // `?owner=theme|plugin&id=<name>&key=<key>`, body = the JSON value.
    if path == OPTION && method == "POST" {
        let url = req.url()?;
        let q = |k: &str| {
            url.query_pairs()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        };
        let owner = match q("owner").as_str() {
            "theme" => OptionOwner::Theme,
            "plugin" => OptionOwner::Plugin,
            other => return Response::error(format!("owner {other:?}"), 400).map(Some),
        };
        let mut req = req.clone()?;
        let value = req.text().await?;
        let store = D1Store::new(env.d1("DB")?);
        let now = i64::try_from(worker::Date::now().as_millis()).unwrap_or(0);
        return match store
            .put_option(owner, &q("id"), &q("key"), &value, now)
            .await
        {
            Ok(()) => Response::ok("ok").map(Some),
            Err(e) => Response::error(format!("put_option failed: {e}"), 500).map(Some),
        };
    }
    // `?id=<comment>&action=approved|spam|trashed|deleted[&role=owner|writer&user=<id>]`;
    // no role means no signed-in user.
    if path == MODERATE && method == "POST" {
        let url = req.url()?;
        let q = |k: &str| {
            url.query_pairs()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default()
        };
        let (Ok(id), Some(action)) = (q("id").parse(), Moderation::parse(&q("action"))) else {
            return Response::error("id and action", 400).map(Some);
        };
        let actor = Role::parse(&q("role")).map(|role| Actor {
            id: UserId(q("user").parse().unwrap_or(1)),
            role,
        });
        let scope = Scope::new(
            RequestId::parse("test-moderate").unwrap_or_else(RequestId::unknown),
            actor.map(|a| a.id),
        );
        let store = D1Store::new(env.d1("DB")?);
        let now = worker::Date::now().as_millis();
        let report = |m: &str| worker::console_error!("{m}");
        return match moderate(&store, &scope, actor, CommentId(id), action, now, report).await {
            Ok(()) => Response::ok("ok").map(Some),
            Err(e) => Response::error(e.code.as_str(), 403).map(Some),
        };
    }
    if let Some(name) = path.strip_prefix("/specimen/").filter(|_| method == "GET") {
        return specimen_picture(name).map(Some);
    }
    if path == PREVIEW && method == "POST" {
        return preview(req, env).await.map(Some);
    }
    if path == SEED && method == "POST" {
        return seed(req, env).await.map(Some);
    }
    if path == PREFIX && method == "GET" {
        let all: Vec<&str> = contract::CASES
            .iter()
            .chain(selftest::CASES)
            .copied()
            .collect();
        return Response::ok(all.join("\n")).map(Some);
    }
    let Some(name) = path.strip_prefix(PREFIX).and_then(|p| p.strip_prefix('/')) else {
        return Ok(None);
    };
    if method != "POST" {
        return Ok(None);
    }
    let store = D1Store::new(env.d1("DB")?);
    if let Err(e) = store.wipe().await {
        return Response::error(format!("wipe failed: {e}"), 500).map(Some);
    }
    let out = match selftest::run(name, &store).await {
        Some(out) => out,
        None => contract::run_case(name, &store).await,
    };
    match out {
        Ok(()) => Response::ok("ok").map(Some),
        Err(msg) => Response::error(msg, 500).map(Some),
    }
}

/// `POST /__preview`: the draft in the form (`title`, `body`, `lang`) as the page it would
/// publish as.
async fn preview(req: &Request, env: &Env) -> Result<Response> {
    let mut req = req.clone()?;
    let form = req.form_data().await?;
    let field = |k: &str| match form.get(k) {
        Some(worker::FormEntry::Field(v)) => v,
        _ => String::new(),
    };
    let store = D1Store::new(env.d1("DB")?);
    let db = crate::pages::db_source(&store);
    let started = worker::Date::now().as_millis();
    let now = i64::try_from(started / 1000).unwrap_or(0);
    let draft = crate::pages::Draft {
        title: field("title"),
        markdown: field("body"),
        lang: field("lang"),
        excerpt: String::new(),
        slug: String::new(),
        is_page: false,
        published_at: now,
        tags: Vec::new(),
        cover: None,
        series: None,
        author: None,
    };
    match crate::pages::preview(&db, &db, draft).await {
        Ok(html) => {
            let nonce = field("nonce");
            if crate::pages::preview_boot::check(&nonce).is_err() {
                return Response::error("bad nonce", 400);
            }
            let html = crate::pages::preview_boot::inject(html, &nonce);
            let h = worker::Headers::new();
            h.set("content-type", "text/html; charset=utf-8")?;
            h.set("cache-control", "no-store")?;
            h.set("x-robots-tag", "noindex")?;
            h.set("content-security-policy", crate::api::preview::CSP)?;
            // As on reader pages: the render cost of a long draft, for local measurement.
            let ms = worker::Date::now().as_millis().saturating_sub(started);
            h.set("server-timing", &format!("render;dur={ms}"))?;
            Ok(Response::ok(html)?.with_headers(h))
        }
        Err(e) => Response::error(format!("preview failed: {e}"), 500),
    }
}

/// The specimen post's pictures (`crates/worker/specimen/`), for screenshots and parity tests.
fn specimen_picture(name: &str) -> Result<Response> {
    let found = crate::pages::sample::SPECIMEN_ASSETS
        .iter()
        .find(|(n, _)| *n == name);
    let Some((_, bytes)) = found else {
        return Response::error("no such picture", 404);
    };
    let mut res = Response::from_bytes(bytes.to_vec())?;
    res.headers_mut().set("content-type", "image/svg+xml")?;
    Ok(res)
}

/// `POST /__seed`: empties the database and saves the sample site; `?specimen=1` adds the
/// specimen post in every language.
async fn seed(req: &Request, env: &Env) -> Result<Response> {
    let store = D1Store::new(env.d1("DB")?);
    if let Err(e) = store.wipe().await {
        return Response::error(format!("wipe failed: {e}"), 500);
    }
    let specimen = req
        .url()?
        .query_pairs()
        .any(|(k, v)| k == "specimen" && v == "1");
    let seeded = if specimen {
        crate::pages::seed::sample_posts_with_specimen(&store).await
    } else {
        crate::pages::seed::sample_posts(&store).await
    };
    match seeded {
        Ok(n) => Response::ok(format!("{n} posts")),
        Err(e) => Response::error(format!("seed failed: {e}"), 500),
    }
}
