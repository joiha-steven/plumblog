//! One fixture case through the Rust rules, as a JSON value; tools/update-test/fixtures.test.mjs
//! computes the same value with crates/worker/js/update-*.mjs. Both compare it to `expect`.

use plumblog_release::minisign::{KeyError, PublicKey, SigError, trusted_field};
use plumblog_release::pack::{self, Index, PackError, Problem};
use plumblog_release::sums::{Sums, SumsError};
use plumblog_release::update::{self, Gate, Health, MetaError, Source};
use plumblog_release::{Version, sha256_hex, sql};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Every kind a case may have; the JS runner has the same list and the manifest declares it.
pub const KINDS: [&str; 21] = [
    "minisign",
    "trusted_field",
    "version",
    "sums",
    "pack",
    "asset_hash",
    "gate",
    "sql",
    "plan_batch",
    "check_buckets",
    "pending",
    "manifest",
    "metadata",
    "version_body",
    "assets_body",
    "deployment",
    "override_value",
    "health",
    "boundary",
    "constants",
    "can_abandon",
];
/// Input keys whose value is a file under the fixture folder.
pub const FILE_KEYS: [&str; 6] = ["pub", "sig", "data", "sums", "index", "blob"];

pub struct Ctx {
    pub dir: PathBuf,
    pub migrations: PathBuf,
}

fn str_of<'a>(input: &'a Value, k: &str) -> &'a str {
    input[k]
        .as_str()
        .unwrap_or_else(|| panic!("input.{k} is not a string"))
}

impl Ctx {
    fn bytes(&self, input: &Value, k: &str) -> Vec<u8> {
        std::fs::read(self.dir.join(str_of(input, k))).unwrap_or_else(|e| panic!("{k}: {e}"))
    }
    /// The file at `input[k]`, or the inline `input[k_text]`.
    fn text(&self, input: &Value, k: &str) -> String {
        match input.get(format!("{k}_text")) {
            Some(Value::String(s)) => s.clone(),
            _ => String::from_utf8(self.bytes(input, k)).expect("UTF-8 fixture"),
        }
    }
    fn index(&self, input: &Value) -> Index {
        Index::parse(&self.bytes(input, "index")).expect("valid index fixture")
    }
}

fn ring_verify(key: &[u8; 32], message: &[u8], sig: &[u8; 64]) -> bool {
    UnparsedPublicKey::new(&ED25519, key)
        .verify(message, sig)
        .is_ok()
}

fn snake(debug: &str) -> String {
    let mut out = String::new();
    for (i, c) in debug.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn sig_error(e: SigError) -> Value {
    match e {
        SigError::Malformed(m) => {
            json!({"error": "malformed", "malformed": snake(&format!("{m:?}"))})
        }
        SigError::Prehashed => json!({"error": "prehashed"}),
        SigError::KeyMismatch { want, got } => {
            json!({"error": "key_mismatch", "want": want, "got": got})
        }
        SigError::Invalid => json!({"error": "invalid"}),
    }
}

fn minisign(c: &Ctx, input: &Value) -> Value {
    let key = match PublicKey::parse(&c.text(input, "pub")) {
        Ok(k) => k,
        Err(KeyError::Placeholder) => return json!({"error": "key_placeholder"}),
        Err(KeyError::Malformed(r)) => return json!({"error": "key_malformed", "reason": r}),
    };
    let data = c.bytes(input, "data");
    match key.verify_with(&c.text(input, "sig"), &data, ring_verify) {
        Ok(comment) => json!({"ok": comment}),
        Err(e) => sig_error(e),
    }
}

fn sums(c: &Ctx, input: &Value) -> Value {
    match Sums::parse(&c.text(input, "sums")) {
        Ok(s) => json!({"ok": s.iter().map(|(n, h)| json!([n, h])).collect::<Vec<_>>()}),
        Err(SumsError::TooLarge) => json!({"error": "too_large"}),
        Err(SumsError::Empty) => json!({"error": "empty"}),
        Err(SumsError::BadLine(n)) => json!({"error": "bad_line", "line": n}),
        Err(SumsError::BadHash(n)) => json!({"error": "bad_hash", "line": n}),
        Err(SumsError::UnsafeName(n)) => json!({"error": "unsafe_name", "line": n}),
        Err(SumsError::Duplicate(name)) => json!({"error": "duplicate", "name": name}),
    }
}

/// `{at, problem}`, plus `format` for `Format(n)`; a JSON error's text is the parser's own.
fn pack_error(e: &PackError) -> Value {
    let name = format!("{:?}", e.problem);
    let name = name.split('(').next().unwrap_or_default();
    let mut v = json!({"at": e.at, "problem": snake(name)});
    if let Problem::Format(n) = e.problem {
        v["format"] = json!(n);
    }
    v
}

fn pack_case(c: &Ctx, input: &Value) -> Value {
    match Index::parse(&c.bytes(input, "index")) {
        Err(e) => json!({"error": pack_error(&e)}),
        Ok(index) => {
            let mut v = json!({"ok": serde_json::to_value(&index).unwrap()});
            if input.get("blob").is_some() {
                v["blob"] = match index.verify_blob(&c.bytes(input, "blob")) {
                    Ok(()) => json!("ok"),
                    Err(e) => pack_error(&e),
                };
            }
            v
        }
    }
}

/// Refusal detail with a JSON parser message cut: the two parsers word it differently.
pub fn detail(d: &str) -> String {
    d.find(": Json(")
        .map_or_else(|| d.to_string(), |i| format!("{}: Json(..)", &d[..i]))
}

fn gate_case(c: &Ctx, input: &Value) -> Value {
    let key = PublicKey::parse(&c.text(input, "pub")).expect("fixture key");
    let sums_bytes = c.bytes(input, "sums");
    let comment = key
        .verify_with(&c.text(input, "sig"), &sums_bytes, ring_verify)
        .expect("gate cases are signed genuinely");
    let sums = Sums::parse(std::str::from_utf8(&sums_bytes).unwrap()).expect("gate sums");
    let v = |k| Version::parse(str_of(input, k)).expect("version");
    let index = input.get("index").map(|_| c.bytes(input, "index"));
    let g = Gate {
        running: v("running"),
        release: v("release"),
        sums: &sums,
        trusted_comment: &comment,
        index: index.as_deref(),
    };
    match update::gate(&g) {
        Ok(i) => json!({"ok": i.map(|i| i.version)}),
        Err(r) => json!({
            "refusal": snake(format!("{r:?}").split('(').next().unwrap_or_default()),
            "code": r.code(),
            "blocked": r.blocked(),
            "detail": detail(&r.detail()),
        }),
    }
}

fn sql_case(c: &Ctx, input: &Value) -> Value {
    let (text, whole) = match input.get("migration") {
        Some(m) => (
            std::fs::read_to_string(c.migrations.join(m.as_str().unwrap())).unwrap(),
            false,
        ),
        None => (str_of(input, "text").to_string(), true),
    };
    match sql::split(&text) {
        Err(e) => json!({"unterminated": e.line}),
        Ok(st) if whole => json!({"statements": st}),
        Ok(st) => json!({"count": st.len(), "sha256": sha256_hex(st.join("\n\0\n").as_bytes())}),
    }
}

fn buckets(input: &Value) -> Vec<Vec<String>> {
    serde_json::from_value(input["buckets"].clone()).expect("buckets")
}

fn body_value(b: &update::Body, blob: &[u8]) -> Value {
    let sources: Vec<Value> = b
        .parts
        .iter()
        .map(|p| match &p.source {
            Source::Inline(s) => json!({"inline": s}),
            Source::Blob { offset, length } => json!({"offset": offset, "length": length}),
        })
        .collect();
    json!({
        "content_type": b.content_type,
        "heads": b.parts.iter().map(|p| p.head.clone()).collect::<Vec<_>>(),
        "sources": sources,
        "tail": b.tail,
        "len": b.len(),
        "sha256": sha256_hex(&b.to_bytes(blob)),
    })
}

fn plan_case(c: &Ctx, kind: &str, input: &Value) -> Value {
    let index = c.index(input);
    let unknown = |h: update::UnknownHash| json!({"error": "unknown_hash", "hash": h.0});
    match kind {
        "plan_batch" => {
            let max = input["max_files"]
                .as_u64()
                .map(|n| usize::try_from(n).unwrap());
            match update::plan_batch(&index, &buckets(input), max) {
                Ok(b) => json!({"ok": {
                    "files": b.files.iter().map(|a| a.path.clone()).collect::<Vec<_>>(),
                    "rest": b.rest,
                    "finishes": b.finishes,
                }}),
                Err(h) => unknown(h),
            }
        }
        "check_buckets" => update::check_buckets(&index, &buckets(input))
            .map_or_else(unknown, |n| json!({"ok": n})),
        "pending" => {
            let applied: Vec<String> = serde_json::from_value(input["applied"].clone()).unwrap();
            let names =
                |m: Vec<&pack::Migration>| m.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
            json!({
                "pending": names(update::pending(&index, &applied)),
                "next": update::next_migration(&index, &applied).map(|m| m.name.clone()),
            })
        }
        "manifest" => update::manifest(&index),
        "metadata" => {
            let running: Vec<Value> = serde_json::from_value(input["bindings"].clone()).unwrap();
            let r = update::metadata(
                &index,
                &running,
                str_of(input, "account"),
                str_of(input, "script"),
                str_of(input, "jwt"),
            );
            match r {
                Ok(v) => json!({"ok": v}),
                Err(MetaError::Malformed) => json!({"error": "malformed"}),
                Err(MetaError::Missing(t, n)) => json!({"error": "missing", "type": t, "name": n}),
            }
        }
        "version_body" => {
            let b = update::version_body(&index, &input["metadata"], str_of(input, "boundary"));
            body_value(&b, &c.bytes(input, "blob"))
        }
        _ => {
            let paths: Vec<String> = serde_json::from_value(input["files"].clone()).unwrap();
            let files: Vec<&pack::Asset> = paths
                .iter()
                .map(|p| {
                    index
                        .assets
                        .files
                        .iter()
                        .find(|a| &a.path == p)
                        .expect("asset path")
                })
                .collect();
            body_value(
                &update::assets_body(&files, str_of(input, "boundary")),
                &c.bytes(input, "blob"),
            )
        }
    }
}

fn health(input: &Value) -> Value {
    let num = |k: &str| input[k].as_u64().unwrap_or_else(|| panic!("health: {k}"));
    let h = update::health(&update::HealthCheck {
        proof: input["proof"].as_bool().expect("health: proof"),
        status: input["status"].as_u64().map(|s| u16::try_from(s).unwrap()),
        seen: input["seen"].as_str(),
        new: str_of(input, "new"),
        passes: u32::try_from(num("passes")).unwrap(),
        elapsed_ms: num("elapsed_ms"),
        tries: u32::try_from(num("tries")).unwrap(),
    });
    json!(match h {
        Health::Healthy => "healthy",
        Health::Pass => "pass",
        Health::Retry => "retry",
        Health::Unhealthy => "unhealthy",
        Health::Timeout => "timeout",
    })
}

/// `can_abandon` for a run in `input`'s state at `now`, with the lease ending at `lease_until`.
fn can_abandon(input: &Value) -> Value {
    use plumblog_release::update::{Run, Status, Step};
    let mut r = Run::new("r".into(), "0.2.0".into(), "0.1.0".into(), "old".into());
    r.status =
        serde_json::from_value::<Status>(input["status"].clone()).expect("can_abandon: status");
    r.step = serde_json::from_value::<Step>(input["step"].clone()).expect("can_abandon: step");
    r.bookmark = input["bookmark"].as_str().map(ToString::to_string);
    r.moved_at = input["moved_at"].as_u64();
    r.started_at = input["started_at"].as_u64();
    let now = input["now"].as_u64().expect("can_abandon: now");
    json!(r.can_abandon(now, input["lease_until"].as_u64()))
}

fn constants() -> Value {
    use plumblog_release::update::{Code, Status, Step};
    use update::Blocked;
    let codes = [
        Code::TokenMissing,
        Code::TokenRejected,
        Code::AccountMismatch,
        Code::SignatureInvalid,
        Code::HashMismatch,
        Code::OlderRelease,
        Code::MinFrom,
        Code::PackInvalid,
        Code::CloudflareError,
        Code::MigrationFailed,
        Code::HealthFailed,
        Code::HealthTimeout,
        Code::RunBusy,
        Code::RunMissing,
        Code::Stalled,
    ];
    let statuses = [
        Status::Running,
        Status::Done,
        Status::Failed,
        Status::RolledBack,
        Status::Cancelled,
    ];
    let blocked = [
        Blocked::Older,
        Blocked::Same,
        Blocked::MinFrom,
        Blocked::NoPack,
        Blocked::Format,
        Blocked::GithubUnreachable,
    ];
    json!({
        "format": pack::FORMAT, "min_from": pack::MIN_FROM, "max_index_bytes": pack::MAX_INDEX_BYTES,
        "max_asset_bytes": pack::MAX_ASSET_BYTES, "max_module_bytes": pack::MAX_MODULE_BYTES,
        "max_migration_bytes": pack::MAX_MIGRATION_BYTES, "max_headers_bytes": pack::MAX_HEADERS_BYTES,
        "max_assets": pack::MAX_ASSETS, "max_blob_bytes": pack::MAX_BLOB_BYTES,
        "js_module": pack::JS_MODULE, "wasm_module": pack::WASM_MODULE,
        "sums_max_bytes": plumblog_release::sums::MAX_BYTES,
        "free_batch_files": update::FREE_BATCH_FILES, "state_prefix": update::STATE_PREFIX,
        "max_health_tries": update::MAX_HEALTH_TRIES, "health_path": update::HEALTH_PATH,
        "health_window_ms": update::HEALTH_WINDOW_MS, "health_passes": update::HEALTH_PASSES,
        "stall_ms": update::STALL_MS,
        "override_header": update::OVERRIDE_HEADER, "version_header": update::VERSION_HEADER,
        "record_sql": update::RECORD_SQL, "assets_query": update::ASSETS_QUERY,
        "upload_query": update::UPLOAD_QUERY, "keep_bindings": update::KEEP_BINDINGS,
        "required": update::REQUIRED, "account_binding": update::ACCOUNT_BINDING,
        "script_binding": update::SCRIPT_BINDING, "part_end": update::PART_END,
        "steps": Step::ALL, "codes": codes, "statuses": statuses, "blocked": blocked,
    })
}

/// The case's result, compared with its `expect`.
pub fn run(c: &Ctx, kind: &str, input: &Value) -> Value {
    match kind {
        "minisign" => minisign(c, input),
        "trusted_field" => json!(trusted_field(
            str_of(input, "comment"),
            str_of(input, "name")
        )),
        "version" => json!(Version::parse(str_of(input, "text")).map(|v| v.to_string())),
        "sums" => sums(c, input),
        "pack" => pack_case(c, input),
        "asset_hash" => json!(pack::asset_hash_base64(
            str_of(input, "base64").as_bytes(),
            str_of(input, "path")
        )),
        "gate" => gate_case(c, input),
        "sql" => sql_case(c, input),
        "deployment" => match str_of(input, "fn") {
            "canary" => update::canary_body(str_of(input, "old"), str_of(input, "new")),
            "promote" => update::promote_body(str_of(input, "new")),
            _ => update::rollback_body(str_of(input, "old")),
        },
        "override_value" => json!(update::override_value(
            str_of(input, "script"),
            str_of(input, "version")
        )),
        "health" => health(input),
        "boundary" => json!(update::is_boundary(str_of(input, "text"))),
        "constants" => constants(),
        "can_abandon" => can_abandon(input),
        k if KINDS.contains(&k) => plan_case(c, k, input),
        k => panic!("unknown kind {k}"),
    }
}

/// Every file under `dir`, as `/`-separated relative paths.
pub fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, base, out);
        } else {
            out.push(
                p.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}
