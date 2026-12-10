//! Rendered pages in the Cache API. Keys carry the content version, so a publish makes every
//! old entry unreachable without purge calls. Any cache failure falls back to rendering: the
//! blog works without the cache, only slower. The theme tag (`crate::theme_runtime::cache_tag`)
//! is in the key too, so a theme push or rollback never serves the other theme's pages.
//! The Cache API is per data centre, so each miss also leaves a copy in R2 ([`store_key`]),
//! which crates/worker/js/entry.mjs reads, without wasm, wherever the Cache API misses.

use plumblog_model::ErrorCode;
use plumblog_syslog::{Event, EventKind, request_id};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use worker::{
    Bucket, Cache, Conditional, Context, Env, Headers, HttpMetadata, Response, console_error,
    console_warn,
};

pub(super) use plumblog_cache::{INTENDED, etag_matches, redirect_cache_control};
pub use plumblog_cache::{MAX_STORED_PAGE, key, may_store, seen_key, store_key};

/// [`key`] for the running deployment: its version id and theme tag.
pub fn key_for(env: &Env, origin: &str, version: u64, tag: &str, path: &str) -> String {
    let id = crate::version_id(env);
    key(origin, id.as_deref(), version, tag, path)
}

/// One page for R2: the bytes and the headers a hit must send.
pub struct Stored {
    pub key: String,
    /// The deployed version id in `key`, for its [`seen_key`] marker.
    pub version_id: String,
    pub body: Vec<u8>,
    pub content_type: &'static str,
    pub etag: String,
    pub cache_control: &'static str,
    pub theme: Option<&'static str>,
    pub path: String,
    pub cf_ray: Option<String>,
    /// The page's script policy ([`super::script_policy`]), carried in the object's metadata.
    pub script_src: Option<String>,
}

pub enum Lookup {
    Hit(Response),
    Miss,
    /// The Cache API failed (or is unavailable); render and do not try to store.
    Bypass,
}

impl Lookup {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Hit(_) => "hit",
            Self::Miss => "miss",
            Self::Bypass => "bypass",
        }
    }
}

pub async fn get(key: &str) -> Lookup {
    match Cache::default().get(key, false).await {
        Ok(Some(cached)) => match relabel(cached) {
            Ok(resp) => Lookup::Hit(resp),
            Err(e) => {
                console_warn!("pages: cached copy unreadable, rendering: {e}");
                Lookup::Bypass
            }
        },
        Ok(None) => Lookup::Miss,
        Err(e) => {
            console_warn!("pages: cache lookup failed, rendering: {e}");
            Lookup::Bypass
        }
    }
}

/// Cached responses keep the headers of the render that stored them; mark this one a hit, put
/// back the intended `Cache-Control` ([`INTENDED`]) and drop the stored render timing, which
/// no longer describes this request. The body stays the cache's stream: reading it into wasm
/// and copying it back cost CPU on every hit.
fn relabel(cached: Response) -> worker::Result<Response> {
    let headers = Headers::new();
    for (k, v) in cached.headers() {
        if k != "x-plumblog-cache" && k != "server-timing" && k != INTENDED {
            headers.set(&k, &v)?;
        }
    }
    if let Some(cc) = cached.headers().get(INTENDED)? {
        headers.set("cache-control", &cc)?;
    }
    headers.set("x-plumblog-cache", "hit")?;
    Ok(cached.with_headers(headers))
}

/// Set once this isolate has tried to write its version's [`seen_key`] marker.
static MARKED: AtomicBool = AtomicBool::new(false);

/// Stores after the response is sent, so a slow cache or R2 write never delays the reader.
/// At most one R2 put per call, so per miss, plus the marker's conditional put once per
/// isolate. The R2 puts (or their failure logs) finish before the Cache API put starts: a
/// Cache API entry then proves this miss's R2 step is over, which tests rely on to show a page
/// was not stored without sleeping.
pub fn put_later(ctx: &Context, env: &Env, key: String, resp: Response, stored: Option<Stored>) {
    let env = env.clone();
    let resp = match remember_cache_control(resp) {
        Ok(r) => Some(r),
        Err(e) => {
            console_warn!("pages: cache copy not built (page still served): {e}");
            None
        }
    };
    ctx.wait_until(async move {
        if let Some(mut s) = stored {
            // Moved, not cloned: it can be 1 MiB, and only the put needs it.
            let body = std::mem::take(&mut s.body);
            if let Err(e) = put_r2(&env, &s, body).await {
                store_failed(&env, &s, &e.to_string()).await;
            }
            // Once per isolate, tried or not: a failing marker must not add a put per miss.
            if !MARKED.swap(true, Ordering::Relaxed) {
                let marked = match env.bucket(&bucket_name(&env)) {
                    Ok(b) => mark_seen(&b, &s.version_id).await,
                    Err(e) => Err(e),
                };
                if let Err(e) = marked {
                    // Worker log only: the page is served and stored; the cron writes the
                    // marker too, and an id without one is only cleaned up sooner.
                    console_warn!(
                        "{} marker={} error={e}",
                        ErrorCode::PagePrerenderFailed.as_str(),
                        seen_key(&s.version_id)
                    );
                }
            }
        }
        let Some(resp) = resp else { return };
        if let Err(e) = Cache::default().put(key.as_str(), resp).await {
            console_warn!("pages: cache store failed (page still served): {e}");
        }
    });
}

/// `resp` with its `Cache-Control` also under [`INTENDED`], for the Cache API copy.
fn remember_cache_control(resp: Response) -> worker::Result<Response> {
    let Some(cc) = resp.headers().get("cache-control")? else {
        return Ok(resp);
    };
    let headers = Headers::new();
    for (k, v) in resp.headers() {
        headers.set(&k, &v)?;
    }
    headers.set(INTENDED, &cc)?;
    Ok(resp.with_headers(headers))
}

/// Writes [`seen_key`] for `id` unless it exists (one conditional put): the first upload
/// time is the one that counts. `Ok(true)` when this call wrote it.
pub(super) async fn mark_seen(bucket: &Bucket, id: &str) -> worker::Result<bool> {
    crate::subrequests::count();
    let wrote = bucket
        .put(seen_key(id), Vec::<u8>::new())
        .only_if(Conditional {
            etag_does_not_match: Some("*".to_owned()),
            ..Conditional::default()
        })
        .execute()
        .await?;
    Ok(wrote.is_some())
}

/// Binding that holds stored pages; a test build may name a missing one to make puts fail.
pub(super) fn bucket_name(env: &Env) -> String {
    #[cfg(feature = "contract-tests")]
    if let Ok(v) = env.var("PLUMBLOG_TEST_PAGE_BUCKET") {
        return v.to_string();
    }
    let _ = env;
    "MEDIA".to_owned()
}

/// [`MAX_STORED_PAGE`], or in a test build a lower limit, so the size guard is testable
/// without a megabyte post.
pub fn store_limit(env: &Env) -> usize {
    #[cfg(feature = "contract-tests")]
    if let Some(n) = env
        .var("PLUMBLOG_TEST_PAGE_LIMIT")
        .ok()
        .and_then(|v| v.to_string().parse().ok())
    {
        return n;
    }
    let _ = env;
    MAX_STORED_PAGE
}

pub(super) async fn put_r2(env: &Env, s: &Stored, body: Vec<u8>) -> worker::Result<()> {
    let mut meta = HashMap::from([
        ("etag".to_owned(), s.etag.clone()),
        ("cache-control".to_owned(), s.cache_control.to_owned()),
    ]);
    if let Some((name, t)) = s.theme.map(crate::theme_runtime::served_header) {
        meta.insert(name.to_owned(), t.to_owned());
    }
    if let Some(v) = &s.script_src {
        meta.insert(super::script_policy::HEADER.to_owned(), v.clone());
    }
    crate::subrequests::count();
    env.bucket(&bucket_name(env))?
        .put(s.key.clone(), body)
        .http_metadata(HttpMetadata {
            content_type: Some(s.content_type.to_owned()),
            ..HttpMetadata::default()
        })
        .custom_metadata(meta)
        .execute()
        .await
        .map(drop)
}

/// The page was served; only the global copy is missing, so readers elsewhere render it.
async fn store_failed(env: &Env, s: &Stored, error: &str) {
    let rid = request_id(s.cf_ray.as_deref(), crate::media::random_id);
    console_error!(
        "[{}] {} path={} key={} error={error}",
        rid.as_str(),
        ErrorCode::PageStoreFailed.as_str(),
        s.path,
        s.key
    );
    let Ok(db) = env.d1("DB") else { return };
    let at = worker::Date::now().as_millis();
    let event = Event::new(EventKind::Error, rid, at)
        .error(ErrorCode::PageStoreFailed)
        .subject(&s.path)
        .field("error", error);
    plumblog_syslog::record(&crate::d1::D1Store::new(db), event, |m: &str| {
        console_error!("{m}");
    })
    .await;
}
