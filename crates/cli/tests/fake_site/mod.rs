//! A fake site Worker for `blog` commands that call `/api/v1` (today `blog media clean`): a
//! `TcpListener` on 127.0.0.1 in a thread. Routes are found with the model's own route table
//! (`plumblog_model::api::find`), every 2xx body is checked against the model's response shape
//! (`plumblog_model::shape`) and every error body's code against `ErrorCode`, so the fake cannot
//! drift from the Worker: a mismatch is recorded in `violations` and fails
//! `fake_answers_match_the_model`. A bearer token reaches only `MEDIA_CLEAN_ROUTES`, as the
//! `media_clean` scope does on the Worker. Requests are recorded in order, with the SHA-256 of
//! the token (never the token), so tests assert on order and on which token was sent.

use plumblog_model::ErrorCode;
use plumblog_model::api::{self, MEDIA_CLEAN_ROUTES, Method, RouteId};
use plumblog_model::shape::{self, Prop, Ty};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

/// One request as the fake saw it.
#[derive(Clone, Debug)]
pub struct SiteRequest {
    pub method: String,
    pub path: String,
    /// The query string, without `?`.
    pub query: String,
    /// The route the model's table matched, if any.
    pub route: Option<RouteId>,
    /// SHA-256 hex of the bearer token, if one was sent.
    pub token_sha256: Option<String>,
    pub body: Value,
}

/// An error the next matching call answers instead of its normal answer.
#[derive(Clone, Copy, Debug)]
pub enum Inject {
    /// 429 `media.daily_quota`.
    Quota,
    /// 503 `store.daily_limit` with `resets_at`.
    D1Limit,
    /// 409 `media.clean_conflict` naming the item.
    Conflict(i64),
    /// 409 `media.clean_missing`.
    Missing,
    /// 413 `media.clean_too_many` with its four numbers.
    TooMany,
    /// 409 `media.anonymity_off`.
    AnonymityOff,
}

/// A media item as the fake keeps it.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: i64,
    pub variants: usize,
    pub clean: bool,
}

/// Runs after each answer with the request and its status (tests mirror a commit into D1).
pub type OnAnswer = Box<dyn FnMut(&SiteRequest, u16) + Send>;

#[derive(Default)]
pub struct SiteState {
    pub requests: Vec<SiteRequest>,
    pub items: Vec<Item>,
    /// Old keys commits queued, for the trash route.
    pub trash: Vec<String>,
    /// Staged copies not committed.
    pub staged: Vec<String>,
    pub inject: VecDeque<(RouteId, Inject)>,
    /// Trash and discard keep every key as `young` (queued or staged too recently).
    pub young: bool,
    /// Answers that broke the model's shapes or codes.
    pub violations: Vec<String>,
    /// `rows_per_batch` of a `cost=true` status (default 1000).
    pub rows_per_batch: Option<i64>,
    /// Commit answers without `d1_rows_*`, as an older Worker sends them.
    pub omit_d1_rows: bool,
    pub on_answer: Option<OnAnswer>,
    stems: u64,
}

pub struct FakeSite {
    pub base: String,
    state: Arc<Mutex<SiteState>>,
}

impl FakeSite {
    pub fn start(items: Vec<Item>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(SiteState {
            items,
            ..SiteState::default()
        }));
        let shared = Arc::clone(&state);
        // Never joined: the thread ends with the test process.
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let shared = Arc::clone(&shared);
                thread::spawn(move || serve(&stream, &shared));
            }
        });
        Self { base, state }
    }

    pub fn state(&self) -> MutexGuard<'_, SiteState> {
        self.state.lock().unwrap()
    }

    /// The state itself, for a hook that runs on the fake's thread.
    pub fn shared(&self) -> Arc<Mutex<SiteState>> {
        Arc::clone(&self.state)
    }

    pub fn requests(&self) -> Vec<SiteRequest> {
        self.state().requests.clone()
    }

    /// The next call of `route` answers `what`.
    pub fn inject(&self, route: RouteId, what: Inject) {
        self.state().inject.push_back((route, what));
    }
}

/// Method, target, headers (lowercase names), body.
type Raw = (String, String, Vec<(String, String)>, String);

fn read_request(reader: &mut BufReader<&TcpStream>) -> Option<Raw> {
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).ok()?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (n, v) = h.split_once(':')?;
        headers.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
    }
    let len: usize = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; len];
    reader.read_exact(&mut body).ok()?;
    Some((
        method,
        target,
        headers,
        String::from_utf8_lossy(&body).into_owned(),
    ))
}

fn serve(stream: &TcpStream, state: &Mutex<SiteState>) {
    let mut reader = BufReader::new(stream);
    while let Some((method, target, headers, body)) = read_request(&mut reader) {
        let (status, reply) = answer(state, &method, &target, &headers, &body);
        let text = if status == 204 {
            String::new()
        } else {
            reply.to_string()
        };
        let out = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: keep-alive\r\n\r\n{text}",
            text.len()
        );
        let mut s = stream;
        if s.write_all(out.as_bytes()).is_err() {
            return;
        }
    }
}

fn sha256_hex(s: &str) -> String {
    use ring::digest::{SHA256, digest};
    use std::fmt::Write as _;
    digest(&SHA256, s.as_bytes())
        .as_ref()
        .iter()
        .fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

fn method_of(m: &str) -> Option<Method> {
    Some(match m {
        "GET" => Method::Get,
        "POST" => Method::Post,
        "PUT" => Method::Put,
        "PATCH" => Method::Patch,
        "DELETE" => Method::Delete,
        _ => return None,
    })
}

fn error(code: ErrorCode, extra: &[(&str, i64)]) -> Value {
    let mut v = json!({ "error": code.as_str() });
    for (k, n) in extra {
        v[*k] = json!(n);
    }
    v
}

fn answer(
    state: &Mutex<SiteState>,
    method: &str,
    target: &str,
    headers: &[(String, String)],
    body: &str,
) -> (u16, Value) {
    let (status, v) = answer_inner(state, method, target, headers, body);
    // Called without the lock, so the hook may use the state itself.
    let (hook, req) = {
        let mut st = state.lock().unwrap();
        (st.on_answer.take(), st.requests.last().cloned())
    };
    if let (Some(mut hook), Some(req)) = (hook, req) {
        hook(&req, status);
        let mut st = state.lock().unwrap();
        if st.on_answer.is_none() {
            st.on_answer = Some(hook);
        }
    }
    (status, v)
}

fn answer_inner(
    state: &Mutex<SiteState>,
    method: &str,
    target: &str,
    headers: &[(String, String)],
    body: &str,
) -> (u16, Value) {
    let mut st = state.lock().unwrap();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let (path, query) = (path.to_string(), query.to_string());
    let token = headers
        .iter()
        .find(|(n, _)| n == "authorization")
        .and_then(|(_, v)| v.strip_prefix("Bearer "))
        .map(sha256_hex);
    let found = method_of(method).and_then(|m| api::find(m, &path).ok());
    let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    st.requests.push(SiteRequest {
        method: method.to_string(),
        path: path.clone(),
        query: query.clone(),
        route: found.as_ref().map(|(r, _)| r.id),
        token_sha256: token.clone(),
        body: parsed.clone(),
    });
    let Some((route, values)) = found else {
        return checked(&mut st, None, 404, error(ErrorCode::RouteNotFound, &[]));
    };
    if token.is_none() {
        return checked(
            &mut st,
            Some(route),
            401,
            error(ErrorCode::Unauthenticated, &[]),
        );
    }
    // The media_clean scope: its five routes, nothing else (a read included).
    if !MEDIA_CLEAN_ROUTES.contains(&route.id) {
        return checked(&mut st, Some(route), 403, error(ErrorCode::Forbidden, &[]));
    }
    if let Some(i) = st.inject.iter().position(|(r, _)| *r == route.id) {
        let (_, what) = st.inject.remove(i).unwrap_or((route.id, Inject::Missing));
        let (status, v) = injected(what);
        return checked(&mut st, Some(route), status, v);
    }
    let id = values
        .iter()
        .find(|(n, _)| *n == "id")
        .and_then(|(_, v)| v.parse::<i64>().ok());
    let cost = query.split('&').any(|kv| kv == "cost=true");
    let (status, v) = normal(&mut st, route.id, id, &parsed, cost);
    checked(&mut st, Some(route), status, v)
}

fn injected(what: Inject) -> (u16, Value) {
    match what {
        Inject::Quota => (429, error(ErrorCode::UploadQuota, &[])),
        Inject::D1Limit => (
            503,
            error(ErrorCode::DailyLimit, &[("resets_at", 1_790_006_400_000)]),
        ),
        Inject::Conflict(id) => (
            409,
            error(ErrorCode::MediaCleanConflict, &[("media_id", id)]),
        ),
        Inject::Missing => (409, error(ErrorCode::MediaCleanMissing, &[])),
        Inject::TooMany => (
            413,
            error(
                ErrorCode::MediaCleanTooMany,
                &[
                    ("limit_items", 6),
                    ("items", 7),
                    ("limit_objects", 18),
                    ("objects", 21),
                ],
            ),
        ),
        Inject::AnonymityOff => (409, error(ErrorCode::MediaAnonymityOff, &[])),
    }
}

fn normal(
    st: &mut SiteState,
    route: RouteId,
    id: Option<i64>,
    parsed: &Value,
    cost: bool,
) -> (u16, Value) {
    match route {
        RouteId::MediaCleanStatus => {
            let left: Vec<&Item> = st.items.iter().filter(|i| !i.clean).collect();
            let v = json!({
                "left": left.len(),
                "objects_left": left.iter().map(|i| 1 + i.variants).sum::<usize>(),
                // As the Worker: counted only when asked.
                "rows_per_batch": cost.then(|| st.rows_per_batch.unwrap_or(1000)),
                "trash_queued": st.trash.len(),
                "files_kept": 0,
            });
            (200, v)
        }
        RouteId::MediaCleanStage => stage(st, id, parsed),
        RouteId::MediaCleanCommit => commit(st, parsed),
        RouteId::MediaCleanDiscard => {
            let keys = strings(&parsed["keys"]);
            if keys.is_empty() || keys.iter().any(|k| !k.starts_with("media-clean/")) {
                return invalid();
            }
            if st.young {
                (
                    200,
                    json!({"deleted": [], "in_use": [], "young": keys, "failed": []}),
                )
            } else {
                st.staged.retain(|k| !keys.contains(k));
                (
                    200,
                    json!({"deleted": keys, "in_use": [], "young": [], "failed": []}),
                )
            }
        }
        RouteId::MediaCleanTrash => {
            if st.young {
                let young = st.trash.clone();
                (
                    200,
                    json!({"deleted": [], "failed": [], "more": false, "young": young}),
                )
            } else {
                let deleted = std::mem::take(&mut st.trash);
                (
                    200,
                    json!({"deleted": deleted, "failed": [], "more": false, "young": []}),
                )
            }
        }
        _ => (403, error(ErrorCode::Forbidden, &[])),
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn invalid() -> (u16, Value) {
    (400, error(ErrorCode::InvalidInput, &[]))
}

/// The 22-character run folder of a staged copy, as the Worker names them.
fn dir(id: i64) -> String {
    format!("{id:A>22}")
}

fn stage(st: &mut SiteState, id: Option<i64>, body: &Value) -> (u16, Value) {
    let Some(item) = id
        .and_then(|id| st.items.iter().find(|i| i.id == id))
        .cloned()
    else {
        return (404, error(ErrorCode::NotFound, &[]));
    };
    if item.clean {
        return (
            200,
            json!({"clean": true, "key": null, "bytes": null, "sha256": null, "etag": null, "stem": null}),
        );
    }
    let (key, sha, etag, stem) = match &body["part"] {
        Value::String(p) if p == "original" => {
            st.stems += 1;
            let stem = format!("{:016x}", st.stems);
            (
                format!("media-clean/{}/{stem}.jpg", dir(item.id)),
                Value::Null,
                json!(format!("\"etag-{stem}\"")),
                stem,
            )
        }
        Value::Number(n) => {
            let Some(stem) = body["stem"].as_str().map(str::to_string) else {
                return invalid();
            };
            let i = n.as_u64().unwrap_or(u64::MAX);
            if usize::try_from(i).map_or(true, |i| i >= item.variants) {
                return invalid();
            }
            (
                format!(
                    "media-clean/{}/{stem}-{}-{i:064x}.webp",
                    dir(item.id),
                    480 + i
                ),
                json!(format!("{i:064x}")),
                Value::Null,
                stem,
            )
        }
        _ => return invalid(),
    };
    st.staged.push(key.clone());
    (
        200,
        json!({"clean": false, "key": key, "bytes": 1234, "sha256": sha, "etag": etag, "stem": stem}),
    )
}

fn commit(st: &mut SiteState, body: &Value) -> (u16, Value) {
    let Some(items) = body["items"].as_array().filter(|a| !a.is_empty()) else {
        return invalid();
    };
    let mut old = Vec::new();
    for it in items {
        let Some(id) = it["id"].as_i64() else {
            return invalid();
        };
        let Some(item) = st.items.iter_mut().find(|i| i.id == id) else {
            return (404, error(ErrorCode::NotFound, &[]));
        };
        if item.clean {
            continue;
        }
        item.clean = true;
        old.push(format!("{id}/original.jpg"));
        old.extend((0..item.variants).map(|v| format!("{id}/{v}.webp")));
    }
    st.trash.extend(old.iter().cloned());
    // Fixed numbers per commit (a read and a write per old key), so a test can sum them.
    let (read, written) = (old.len() * 10, old.len() * 2);
    if st.omit_d1_rows {
        return (200, json!({ "old_keys_left": old }));
    }
    (
        200,
        json!({ "old_keys_left": old, "d1_rows_read": read, "d1_rows_written": written }),
    )
}

/// Records a violation when `v` does not fit what the model says the route answers.
fn checked(st: &mut SiteState, route: Option<&api::Route>, status: u16, v: Value) -> (u16, Value) {
    if (200..300).contains(&status) {
        if let Some(r) = route {
            if status != r.status {
                st.violations
                    .push(format!("{:?}: status {status}, model {}", r.id, r.status));
            }
            match shape::shape(r.response) {
                Some(s) => {
                    if let Err(e) = fits(&v, &shape::all_props(s)) {
                        st.violations
                            .push(format!("{:?} ({}): {e}", r.id, r.response));
                    }
                }
                None => st
                    .violations
                    .push(format!("{:?}: no model shape {:?}", r.id, r.response)),
            }
        }
    } else if v["error"].as_str().and_then(ErrorCode::parse).is_none() {
        st.violations
            .push(format!("{status}: unknown error code in {v}"));
    }
    (status, v)
}

/// Exactly the props, in any order, each of its type; `null` only where the model allows it.
pub fn fits(v: &Value, props: &[Prop]) -> Result<(), String> {
    let obj = v.as_object().ok_or_else(|| format!("not an object: {v}"))?;
    for k in obj.keys() {
        if !props.iter().any(|p| p.name == k) {
            return Err(format!("extra field {k:?}"));
        }
    }
    for p in props {
        let x = obj
            .get(p.name)
            .ok_or_else(|| format!("missing {:?}", p.name))?;
        if x.is_null() {
            if p.null {
                continue;
            }
            return Err(format!("{:?} is null", p.name));
        }
        if p.list {
            let a = x
                .as_array()
                .ok_or_else(|| format!("{:?} is not a list", p.name))?;
            for e in a {
                one(e, p.ty).map_err(|e| format!("{:?}: {e}", p.name))?;
            }
        } else {
            one(x, p.ty).map_err(|e| format!("{:?}: {e}", p.name))?;
        }
    }
    Ok(())
}

fn one(v: &Value, ty: Ty) -> Result<(), String> {
    let ok = match ty {
        Ty::Str => v.is_string(),
        Ty::Int => v.is_i64(),
        Ty::Num => v.is_number(),
        Ty::Bool => v.is_boolean(),
        Ty::Json => true,
        Ty::Code(c) => v
            .as_str()
            .is_some_and(|s| shape::code_list(c).is_some_and(|l| l.values.contains(&s))),
        Ty::Shape(name) => {
            let s = shape::shape(name).ok_or_else(|| format!("no shape {name}"))?;
            return fits(v, &shape::all_props(s));
        }
    };
    if ok {
        Ok(())
    } else {
        Err(format!("{v} is not {ty:?}"))
    }
}
