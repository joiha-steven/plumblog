use super::{
    ApiError, ApiErrorKind, ApiToken, Bundle, COMPATIBILITY_DATE, Call, Client, Code, Endpoint,
    Failure, KEEP_BINDINGS, Part, Run, Site, THEME_BINDING, THEME_TAG_BINDING, Text, ThemeRecord,
    VERSION_BINDING, Value, bundle, fs, json, key, malformed, setup, str_at,
};
use crate::generated_keys::Missing;
use crate::plan::Probe;
use plumblog_model::plan::Plan;

/// Assets upload session, then only the buckets Cloudflare asks for, each as multipart of
/// base64 files under the session JWT (wrangler 4.160.0 `syncAssets`: part name and file
/// name = hash, `?base64=true`). Returns the completion JWT (the session JWT itself when
/// nothing is missing) and the number of files uploaded.
/// <https://developers.cloudflare.com/workers/static-assets/direct-upload/>
pub(super) fn upload_assets(run: &mut Run, site: &Site, b: &Bundle) -> Result<ApiToken, Failure> {
    let mut manifest = serde_json::Map::new();
    for a in &b.assets {
        manifest.insert(a.path.clone(), json!({"hash": a.hash, "size": a.size}));
    }
    let call = Call::new(Endpoint::AssetsSession)
        .param("script_name", site.worker.clone())
        .json(json!({"manifest": manifest}));
    let r = run.client.call(&call).map_err(|e| run.api(&e))?;
    let jwt = |v: &Value, e: Endpoint| -> Result<ApiToken, Failure> {
        str_at(v, "jwt")
            .and_then(|j| ApiToken::new(j).ok())
            .ok_or_else(|| run.api(&malformed(e, "no jwt")))
    };
    let session = jwt(&r, Endpoint::AssetsSession)?;
    let buckets: Vec<Vec<String>> = r
        .get("buckets")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| run.api(&malformed(Endpoint::AssetsSession, "buckets")))?
        .unwrap_or_default();
    let missing: usize = buckets.iter().map(Vec::len).sum();
    let mut completion = None;
    for bucket in buckets.iter().filter(|b| !b.is_empty()) {
        let mut files = Vec::new();
        for hash in bucket {
            let a = b
                .assets
                .iter()
                .find(|a| &a.hash == hash)
                .ok_or_else(|| run.api(&malformed(Endpoint::AssetsSession, "unknown hash")))?;
            let bytes = fs::read(&a.file).map_err(|e| {
                Failure::new(
                    Code::BundleInvalid,
                    run.cx.text,
                    key!("cli.error.bundle_invalid"),
                    &[
                        ("path", a.file.display().to_string()),
                        ("reason", e.to_string()),
                    ],
                )
            })?;
            files.push((
                hash.clone(),
                bundle::content_type(&a.path),
                setup::base64_std(&bytes),
            ));
        }
        let parts: Vec<Part> = files
            .iter()
            .map(|(h, ct, data)| Part {
                name: h,
                filename: Some(h),
                content_type: ct,
                bytes: data.as_bytes(),
            })
            .collect();
        let (ctype, body) = bundle::multipart(&parts);
        let upload_jwt = ApiToken::new(session.expose())
            .map_err(|_| run.api(&malformed(Endpoint::AssetsSession, "jwt")))?;
        let call = Call::new(Endpoint::AssetsUpload)
            .query("base64", "true")
            .upload_jwt(upload_jwt)
            .raw(ctype, body);
        let r = run.client.call(&call).map_err(|e| run.api(&e))?;
        if let Some(j) = str_at(&r, "jwt") {
            completion = Some(j.to_string());
        }
    }
    run.line(
        key!("cli.deploy.assets"),
        &[
            ("uploaded", missing.to_string()),
            ("kept", (b.assets.len().saturating_sub(missing)).to_string()),
        ],
    );
    match completion {
        _ if missing == 0 => Ok(session),
        Some(j) => {
            ApiToken::new(&j).map_err(|_| run.api(&malformed(Endpoint::AssetsUpload, "jwt")))
        }
        None => Err(run.api(&malformed(Endpoint::AssetsUpload, "no completion jwt"))),
    }
}

/// The rate limit `namespace_id` of `binding` on the site with script marker `marker`: a
/// positive integer (as text, `1..=i32::MAX`) from FNV-1a over both, so it is the same on
/// every deploy of the site and differs between sites and bindings (a collision needs two
/// random markers to meet in 2^31). A lost state file means a new marker and fresh counters,
/// which is harmless.
#[must_use]
pub fn ratelimit_namespace(marker: &str, binding: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in marker.bytes().chain([0]).chain(binding.bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let max = u64::from(i32::MAX.unsigned_abs());
    (h % max + 1).to_string()
}

/// The version an upload made and what Cloudflare refused on the way.
pub(super) struct Uploaded {
    pub(super) version: String,
    /// Why it has no rate limit bindings, in Cloudflare's words.
    pub(super) refusal: Option<String>,
    pub(super) plan: Probe,
}

/// Bindings a version carries only sometimes.
#[derive(Clone)]
pub(super) struct Optional {
    /// The stats plugin is on: bind Analytics Engine.
    pub(super) stats: bool,
    /// Into `ship`: the plugin Worker may be made (`blog deploy`, not `blog theme push`); into
    /// `upload_version`: it exists, so bind it as `JOBS`.
    pub(super) jobs: bool,
    /// Anonymity mode is on: a plugin Worker made now keeps no log from its first request.
    pub(super) quiet_logs: bool,
    pub(super) keys: Missing,
}

/// A new version, not deployed: multipart with `metadata` and every module (part name and
/// file name = module name, types as wrangler's `moduleTypeMimeType`). Secrets are kept by
/// `keep_bindings`, never re-sent.
/// <https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/versions/methods/create/>
pub(super) fn upload_version(
    run: &mut Run,
    site: &Site,
    b: &Bundle,
    assets_jwt: &ApiToken,
    theme: Option<&ThemeRecord>,
    optional: &Optional,
) -> Result<Uploaded, Failure> {
    // Every version carries the marker, so setup keeps recognising the script; a site set up
    // before markers gets one now.
    let marker = if let Some(m) = run.state.script_marker.clone() {
        m
    } else {
        let m = run.random(setup::new_marker())?;
        run.update(|s| s.script_marker = Some(m.clone()))?;
        m
    };
    let mut assets = json!({"jwt": assets_jwt.expose()});
    if let Some(h) = &b.headers {
        // wrangler sends `_headers` text as `assets.config._headers`.
        assets["config"] = json!({"_headers": h});
    }
    let mut metadata = json!({
        "main_module": b.main_module,
        "compatibility_date": COMPATIBILITY_DATE,
        "bindings": [
            {"type": "d1", "name": "DB", "id": site.db_id},
            {"type": "r2_bucket", "name": "MEDIA", "bucket_name": site.bucket},
            {"type": "assets", "name": "ASSETS"},
            {"type": "version_metadata", "name": VERSION_BINDING},
            {"type": "plain_text", "name": setup::MARKER_BINDING, "text": marker},
        ],
        "keep_bindings": KEEP_BINDINGS,
        "assets": assets,
    });
    // Secrets the Worker needs, inherited by name: with `bindings_inherit=strict` a missing
    // one fails the upload instead of shipping a version without it.
    let mut secrets = vec![setup::WEBHOOK_KEY];
    let keys = &optional.keys;
    secrets.retain(|n| !keys.later.contains(n) && !keys.from.iter().any(|(k, _)| k == n));
    if site.turnstile {
        secrets.push(setup::TURNSTILE_SECRET);
    }
    if let Some(list) = metadata["bindings"].as_array_mut() {
        // Only while the stats plugin is on: a site without it never asks the account for
        // Analytics Engine. As the upload metadata docs list it:
        // https://developers.cloudflare.com/workers/configuration/multipart-upload-metadata/
        // The dataset is made on the first write; one per site (from the marker, never from
        // D1, which a restore copies), so a drill never writes into the demo's.
        // The plugin Worker, found or made before this upload (`jobs::before_version`).
        if optional.jobs {
            list.push(
                json!({"type": "service", "name": crate::names::PLUGIN_WORKER_BINDING,
                "service": crate::names::Names::of(&site.worker).jobs_worker}),
            );
        }
        if optional.stats {
            list.push(json!({
                "type": "analytics_engine",
                "name": plumblog_model::STATS_BINDING,
                "dataset": plumblog_model::stats_dataset(&marker),
            }));
        }
        list.extend(crate::domains::site_bindings(site, &run.state));
        // The Worker renders this pushed theme (its files are among this version's assets).
        if let Some(t) = theme {
            list.push(json!({"type": "plain_text", "name": THEME_BINDING, "text": t.name}));
            // From the theme.json bytes this version uploads, never from a record: a stale
            // tag would make the JS fast path serve another theme's cached pages.
            let tag =
                uploaded_theme_tag(&b.assets, &t.name, run.cx.text).map_err(|(path, reason)| {
                    Failure::new(
                        Code::BundleInvalid,
                        run.cx.text,
                        key!("cli.error.bundle_invalid"),
                        &[("path", path), ("reason", reason)],
                    )
                })?;
            list.push(json!({"type": "plain_text", "name": THEME_TAG_BINDING, "text": tag}));
        }
        // As wrangler 4.160.0 sends `[[ratelimits]]`. Counters are per namespace on the
        // account, so each site gets its own ids (from its marker) and never shares them.
        for l in plumblog_model::api::RateLimit::declared() {
            list.push(json!({
                "type": "ratelimit",
                "name": l.binding,
                "namespace_id": ratelimit_namespace(&marker, l.binding),
                "simple": {"limit": l.limit, "period": l.period},
            }));
        }
        for name in secrets {
            list.push(json!({"type": "inherit", "name": name}));
        }
        // From another version than the newest upload, which is the default.
        for (name, version) in &keys.from {
            list.push(json!({"type": "inherit", "name": name, "version_id": version}));
        }
    }
    let Accepted { r, refusal, plan } = send_accepted(run, site, b, assets_jwt, metadata)?;
    let id = str_at(&r, "id")
        .map(str::to_string)
        .ok_or_else(|| run.api(&malformed(Endpoint::VersionUpload, "no id")))?;
    run.line(key!("cli.deploy.version"), &[("version", id.clone())]);
    if let Some(text) = &refusal {
        run.line(
            key!("cli.deploy.rate_limits_off"),
            &[("refusal", text.clone())],
        );
    }
    Ok(Uploaded {
        version: id,
        refusal,
        plan,
    })
}

/// Cloudflare's refusal as one line for the record, the log and the warning: the status and
/// each error's code and message, with the API token and the assets JWT hidden, control
/// characters replaced, at most 500 characters.
pub(super) fn refusal_text(run: &Run, e: &ApiError, assets_jwt: &ApiToken) -> String {
    let messages: Vec<String> = e
        .errors
        .iter()
        .map(|m| format!("{} {}", m.code, m.message))
        .collect();
    let text = format!(
        "HTTP {}: {}",
        e.status.map_or_else(|| "-".to_owned(), |s| s.to_string()),
        messages.join("; ")
    );
    run.client
        .scrub(&text, &[assets_jwt])
        .chars()
        .take(500)
        .collect()
}

/// One `POST .../versions` with `metadata` and the bundle's modules.
pub(super) fn send_version(
    run: &Run,
    site: &Site,
    b: &Bundle,
    assets_jwt: &ApiToken,
    metadata: &Value,
) -> Result<Value, ApiError> {
    let metadata = metadata.to_string();
    let mut parts = vec![Part {
        name: "metadata",
        filename: None,
        content_type: "application/json",
        bytes: metadata.as_bytes(),
    }];
    for m in &b.modules {
        parts.push(Part {
            name: &m.name,
            filename: Some(&m.name),
            content_type: m.content_type,
            bytes: &m.bytes,
        });
    }
    let (ctype, body) = bundle::multipart(&parts);
    let hidden = ApiToken::new(assets_jwt.expose())
        .map_err(|_| malformed(Endpoint::VersionUpload, "jwt"))?;
    // `?bindings_inherit=strict` as wrangler 4.160.0 sends it with `keep_bindings`
    // (cli.js `versions upload` and `deploy`).
    let call = Call::new(Endpoint::VersionUpload)
        .param("script_name", site.worker.clone())
        .query("bindings_inherit", "strict")
        .raw(ctype, body)
        .secret(hidden);
    run.client.call(&call)
}

/// The reply to the version Cloudflare took, and what it refused first.
struct Accepted {
    r: Value,
    refusal: Option<String>,
    plan: Probe,
}

/// Sends the version, again without what Cloudflare refuses. Only the paid plan takes a CPU
/// limit: that is how the plan is learned (`crate::plan`). An account may also refuse
/// `ratelimit` bindings: the version then ships without them rather than failing the deploy (the
/// Worker allows and warns when one is missing). Cloudflare's words are kept: nobody has seen
/// such a refusal yet (issue #197).
fn send_accepted(
    run: &mut Run,
    site: &Site,
    b: &Bundle,
    assets_jwt: &ApiToken,
    mut metadata: Value,
) -> Result<Accepted, Failure> {
    metadata["limits"] = crate::plan::probe_limits();
    let mut plan = Probe::Plan(Plan::Paid);
    let mut refusal = None;
    loop {
        let e = match send_version(run, site, b, assets_jwt, &metadata) {
            Ok(r) => return Ok(Accepted { r, refusal, plan }),
            Err(e) => e,
        };
        if metadata.get("limits").is_some()
            && let Some(free) = crate::plan::limit_refused(&e)
        {
            plan = if free {
                Probe::Plan(Plan::Free)
            } else {
                Probe::Unknown(refusal_text(run, &e, assets_jwt))
            };
            if let Some(map) = metadata.as_object_mut() {
                map.remove("limits");
            }
        } else if refusal.is_none() && ratelimit_refused(&e) {
            if let Some(list) = metadata["bindings"].as_array_mut() {
                list.retain(|x| x["type"] != "ratelimit");
            }
            refusal = Some(refusal_text(run, &e, assets_jwt));
        } else {
            return Err(run.api(&e));
        }
    }
}

/// Cloudflare refused the upload because of its `ratelimit` bindings: a 4xx reply (not auth,
/// not 429, which is the API's own throttling) whose error messages name the binding type or
/// one of our limit bindings. Network, auth and other refusals are never retried.
pub(super) fn ratelimit_refused(e: &ApiError) -> bool {
    let status = matches!(e.status, Some(s) if (400..500).contains(&s) && s != 429);
    matches!(e.kind, ApiErrorKind::Http)
        && status
        && e.errors.iter().any(|m| {
            let lower = m.message.to_ascii_lowercase();
            ["ratelimit", "rate limit", "rate_limit"]
                .iter()
                .any(|w| lower.contains(w))
                || [
                    plumblog_model::api::SEARCH_LIMIT_BINDING,
                    plumblog_model::api::WRITE_LIMIT_BINDING,
                ]
                .iter()
                .any(|b| m.message.contains(b))
        })
}

/// [`plumblog_render::pushed::theme_tag`] of the `hash` in the `theme.json` among `assets`,
/// read from the file the upload sends and checked against its listed hash: what the Worker
/// derives from the document it fetches.
///
/// # Errors
/// `(path, reason)`: no such asset, unreadable, changed since listed, or not a theme document.
pub(super) fn uploaded_theme_tag(
    assets: &[bundle::Asset],
    name: &str,
    text: &Text,
) -> Result<String, (String, String)> {
    let path = plumblog_render::pushed::document_path(name);
    let a = assets.iter().find(|a| a.path == path).ok_or_else(|| {
        (
            path.clone(),
            text.t(key!("cli.deploy.tag_doc_missing"), &[]),
        )
    })?;
    let here = |e: String| (a.file.display().to_string(), e);
    let bytes = fs::read(&a.file).map_err(|e| here(e.to_string()))?;
    if bundle::asset_hash(&bytes, &a.path) != a.hash {
        return Err(here(text.t(key!("cli.deploy.tag_doc_changed"), &[])));
    }
    let text = String::from_utf8(bytes).map_err(|e| here(e.to_string()))?;
    let doc = plumblog_render::PushedTheme::parse(&text, name).map_err(here)?;
    Ok(plumblog_render::pushed::theme_tag(&doc.hash).to_string())
}

/// The version serving most traffic now: first deployment (wrangler
/// `fetchLatestDeployment`), its largest share. After setup there is always one (the
/// placeholder), so a reply without it is malformed, never "no version".
///
/// # Errors
/// The API error, or `Malformed`.
pub(crate) fn active_version(client: &Client, worker: &str) -> Result<String, ApiError> {
    Ok(live_versions(client, worker)?.swap_remove(0))
}

/// Every version the newest deployment sends traffic to, the largest share first; never empty.
///
/// # Errors
/// As [`active_version`].
pub(crate) fn live_versions(client: &Client, worker: &str) -> Result<Vec<String>, ApiError> {
    let r = client
        .call(&Call::new(Endpoint::DeploymentList).param("script_name", worker.to_string()))?;
    let share = |v: &Value| v.get("percentage").and_then(Value::as_f64).unwrap_or(0.0);
    let mut versions: Vec<&Value> = r
        .get("deployments")
        .and_then(Value::as_array)
        .and_then(|d| d.first())
        .and_then(|d| d.get("versions"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    versions.sort_by(|a, b| share(b).total_cmp(&share(a)));
    // The first one stays whatever its share: something serves.
    let ids: Option<Vec<String>> = versions
        .iter()
        .enumerate()
        .filter(|(i, v)| *i == 0 || share(v) > 0.0)
        .map(|(_, v)| str_at(v, "version_id").map(str::to_string))
        .collect();
    ids.filter(|v| !v.is_empty()).ok_or_else(|| {
        malformed(
            Endpoint::DeploymentList,
            "no deployments[0].versions[].version_id",
        )
    })
}

/// `{strategy: "percentage", versions: [{version_id, percentage: 100}]}`.
/// <https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/deployments/methods/create/>
pub(super) fn deploy_version(
    client: &Client,
    worker: &str,
    version: &str,
    force: bool,
) -> Result<(), ApiError> {
    let mut call = Call::new(Endpoint::DeploymentCreate)
        .param("script_name", worker.to_string())
        .json(json!({"strategy": "percentage",
                     "versions": [{"version_id": version, "percentage": 100}]}));
    if force {
        call = call.query("force", "true");
    }
    client.call(&call).map(drop)
}

/// Cloudflare's refusal to deploy a version one of whose secrets has another value than the
/// live version's, unless asked with `force`.
pub(super) const OLD_SECRETS: i64 = 10220;

/// [`deploy_version`] for a version whose secret values are the ones wanted: a new upload has
/// the newest, and going back after a failed check returns to what served a moment ago. So it
/// goes through where only they differ, and says it.
pub(super) fn deploy_with_its_secrets(
    run: &mut Run,
    worker: &str,
    version: &str,
) -> Result<(), ApiError> {
    match deploy_version(run.client, worker, version, false) {
        Err(e) if e.has_code(OLD_SECRETS) => {}
        done => return done,
    }
    deploy_version(run.client, worker, version, true)?;
    run.line(
        key!("cli.deploy.other_secrets"),
        &[("version", version.to_string())],
    );
    Ok(())
}
