use super::known::{Known, bucket_binding, d1_binding, marker_binding};
use super::{
    ApiError, ApiToken, Call, Client, Code, D1State, Database, Endpoint, Failure, MARKER_BINDING,
    NamedBucket, NamedD1, ORIGIN_KEY, Options, PLACEHOLDER_JS, R2State, Run, SCRIPT_NOT_FOUND,
    SecretName, Store, d1, migrations, new_marker, normalize_domain, printable, region,
};
use plumblog_i18n::key;
use serde_json::{Value, json};
use std::fmt::Write as _;

/// The site's origin and, with a custom domain, its zone id. Only reads.
pub(super) fn resolve_origin(
    run: &Run,
    name: &str,
    domain: Option<&str>,
    subdomain: Option<&str>,
) -> Result<(String, Option<String>), Failure> {
    let text = run.cx.text;
    if let Some(host) = domain {
        let zone = crate::domains::find_zone_or_fail(run, host)?;
        return Ok((format!("https://{host}"), Some(zone)));
    }
    let Some(sub) = subdomain else {
        return Err(Failure::new(
            Code::WorkersDevMissing,
            text,
            key!("cli.error.workers_dev_missing"),
            &[],
        ));
    };
    Ok((format!("https://{name}.{sub}.workers.dev"), None))
}

/// Every D1 database of the account.
pub(super) fn databases(c: &Client) -> Result<Vec<D1State>, ApiError> {
    let all: Vec<NamedD1> = c.call_all_as(&Call::new(Endpoint::D1List), 100, None)?;
    Ok(all
        .into_iter()
        .map(|d| D1State {
            name: d.name,
            id: d.uuid,
        })
        .collect())
}

/// The name of every R2 bucket of the account.
pub(super) fn bucket_names(c: &Client) -> Result<Vec<String>, ApiError> {
    let all: Vec<NamedBucket> =
        c.call_all_as(&Call::new(Endpoint::R2BucketList), 1000, Some("buckets"))?;
    Ok(all.into_iter().map(|b| b.name).collect())
}

/// The blog's D1, `<name>` unless it is known already; returns its id and whether this run
/// created it.
pub(super) fn database(
    run: &mut Run,
    name: &str,
    opts: &Options,
    known: &Known,
) -> Result<(String, bool), Failure> {
    let mut used = None;
    let (D1State { name, id: db }, created) = run.find_or_create(
        |c| {
            if known.d1.is_some() {
                return Ok(known.d1.clone());
            }
            Ok(databases(c)?.into_iter().find(|d| d.name == name))
        },
        |run| {
            let region = run.region_for_new(opts, None)?;
            used = Some(region);
            Ok(region)
        },
        |c, region| {
            let body = region::create_body(name, "primary_location_hint", region);
            let made: NamedD1 = c.call_as(&Call::new(Endpoint::D1Create).json(body))?;
            Ok(D1State {
                name: name.to_string(),
                id: made.uuid,
            })
        },
    )?;
    run.update(|s| {
        s.d1 = Some(D1State {
            name: name.clone(),
            id: db.clone(),
        });
    })?;
    let s = run.status(created);
    run.line(
        key!("cli.setup.d1"),
        &[("name", printable(&name)), ("status", s)],
    );
    // A new one is compared with what was sent, an existing one with what is wanted now.
    let asked = used.filter(|_| created).or_else(|| run.wanted_region(opts));
    let store = Store::D1 {
        id: &db,
        name: &name,
    };
    region::report(run, &store, asked, created);
    Ok((db, created))
}

/// The plugin Worker's own D1, `<name>-jobs` unless it is `known` already ([`known_jobs`]);
/// returns its id and whether this run created it. Saved like the blog's. A new one goes where the blog's database went: by the
/// region this run chose for it when `blog_db` is `None` (made by this run), else where it
/// is, without changing the region this folder records (that names where setup made the
/// blog's database and bucket).
pub(crate) fn jobs_database(
    run: &mut Run,
    names: &crate::names::Names,
    opts: &Options,
    blog_db: Option<&D1State>,
    known: Option<&D1State>,
) -> Result<(D1State, bool), Failure> {
    let name = names.jobs_d1.clone();
    let (db, created) = run.find_or_create(
        |c| {
            if known.is_some() {
                return Ok(known.cloned());
            }
            Ok(databases(c)?.into_iter().find(|d| d.name == name))
        },
        |run| match blog_db {
            None => run.region_for_new(opts, None),
            Some(blog) => Ok(match run.saved_region()? {
                Some(r) if r != super::Region::Auto => r,
                saved => region::of_database(run, &blog.id)
                    .or(saved)
                    .unwrap_or(super::Region::Auto),
            }),
        },
        |c, region| {
            let body = region::create_body(&name, "primary_location_hint", region);
            let made: NamedD1 = c.call_as(&Call::new(Endpoint::D1Create).json(body))?;
            Ok(D1State {
                name: name.clone(),
                id: made.uuid,
            })
        },
    )?;
    run.update(|s| s.jobs_d1 = Some(db.clone()))?;
    Ok((db, created))
}

/// Refuses a database `blog` did not make, and an origin change nobody asked for. Reads only.
pub(super) fn check_existing(
    run: &Run,
    db: &Database,
    origin: &str,
    may_change: bool,
) -> Result<(), Failure> {
    let text = run.cx.text;
    let tables = match migrations::check_ours(db) {
        Ok(()) => migrations::user_tables(db).map_err(|e| run.api(&e))?,
        Err(e) => return Err(migration_error(run, e)),
    };
    if may_change || !tables.iter().any(|t| t == "settings") {
        return Ok(());
    }
    let stored = d1::settings(db, &[ORIGIN_KEY]).map_err(|e| run.api(&e))?;
    let Some((_, raw)) = stored.into_iter().next() else {
        return Ok(());
    };
    let old: String = serde_json::from_str(&raw).unwrap_or(raw);
    if old == origin {
        return Ok(());
    }
    Err(Failure::new(
        Code::OriginChangeUnconfirmed,
        text,
        key!("cli.error.origin_change_unconfirmed"),
        &[("old", printable(&old)), ("new", origin.to_string())],
    ))
}

/// A refusal from the migrations module that is not a failed migration.
pub(crate) fn migration_error(run: &Run, e: migrations::Error) -> Failure {
    match e {
        migrations::Error::Foreign(tables) => Failure::new(
            Code::DatabaseForeign,
            run.cx.text,
            key!("cli.error.database_foreign"),
            &[
                (
                    "name",
                    run.state
                        .d1
                        .as_ref()
                        .map(|d| d.name.clone())
                        .unwrap_or_default(),
                ),
                ("tables", printable(&tables.join(", "))),
            ],
        ),
        migrations::Error::Before(e) => run.api(&e),
        migrations::Error::Failed { error, .. } => run.api(&error),
    }
}

/// The blog's R2 bucket, `<name>-media` unless it is known already; returns whether this run
/// created it.
pub(super) fn bucket(
    run: &mut Run,
    name: &str,
    opts: &Options,
    db_exists: bool,
    known: &Known,
) -> Result<bool, Failure> {
    let named = crate::names::Names::of(name).media;
    let db = run.state.d1.clone().filter(|_| db_exists);
    let mut used = None;
    let (bucket, created) = run.find_or_create(
        |c| {
            if known.bucket.is_some() {
                return Ok(known.bucket.clone());
            }
            Ok(bucket_names(c)?.into_iter().find(|b| *b == named))
        },
        |run| {
            let region = run.region_for_new(opts, db.as_ref())?;
            used = Some(region);
            Ok(region)
        },
        |c, region| {
            let body = region::create_body(&named, "locationHint", region);
            c.call(&Call::new(Endpoint::R2BucketCreate).json(body))
                .map(|_| named.clone())
        },
    )?;
    run.update(|s| {
        s.r2 = Some(R2State {
            bucket: bucket.clone(),
        });
    })?;
    let s = run.status(created);
    run.line(
        key!("cli.setup.r2"),
        &[("name", bucket.clone()), ("status", s)],
    );
    // A new one is compared with what was sent, an existing one with what is wanted now.
    let asked = used.filter(|_| created).or_else(|| run.wanted_region(opts));
    region::report(run, &Store::R2 { bucket: &bucket }, asked, created);
    Ok(created)
}

/// A script that already has the site's name (`None`: no such script): its secret names, its
/// marker, and the database and bucket it is bound to (none on a placeholder).
pub(crate) struct Existing {
    secrets: Vec<String>,
    marker: Option<String>,
    /// False: no marker and no record here, so not ours unless [`super::adopt`] says so.
    pub(super) ours: bool,
    pub(super) db_id: Option<String>,
    pub(super) bucket: Option<String>,
}

impl Existing {
    /// Serves the blog's code but carries no marker: only `blog deploy` can add one.
    pub(super) fn unmarked(&self) -> bool {
        self.marker.is_none() && self.db_id.is_some()
    }
}

/// Whether the Worker is this folder's: its marker is the recorded one, or this folder lost or
/// never had one (made by `blog` for a site of this name). Without a marker, `by_record`.
pub(super) fn ours(run: &Run, marker: Option<&str>, by_record: bool) -> bool {
    match (marker, run.state.script_marker.as_deref()) {
        (Some(m), Some(mine)) => m == mine,
        (Some(_), None) => true,
        (None, _) => by_record,
    }
}

/// Refuses a script of that name with another site's marker. One with no marker is ours when
/// this folder recorded a placeholder or deploy of it (`recorded`), or recorded the very
/// database it is bound to (taken over by an earlier run that then stopped). Reads only.
pub(super) fn existing_script(
    run: &Run,
    name: &str,
    recorded: bool,
) -> Result<Option<Existing>, Failure> {
    let client = run.client;
    let Some(secrets) = script_secrets(client, name).map_err(|e| run.api(&e))? else {
        return Ok(None);
    };
    let bindings = script_bindings(client, name).map_err(|e| run.api(&e))?;
    let marker = marker_binding(&bindings);
    let db_id = d1_binding(&bindings);
    let bucket = bucket_binding(&bindings);
    let same_name = run.state.worker.as_deref() == Some(name);
    let taken_over =
        same_name && db_id.is_some() && run.state.d1.as_ref().map(|d| &d.id) == db_id.as_ref();
    let ours = ours(run, marker.as_deref(), recorded || taken_over);
    if !ours && marker.is_some() {
        return Err(script_foreign(run, name));
    }
    Ok(Some(Existing {
        secrets,
        marker,
        ours,
        db_id,
        bucket,
    }))
}

pub(super) fn script_foreign(run: &Run, name: &str) -> Failure {
    Failure::new(
        Code::ScriptForeign,
        run.cx.text,
        key!("cli.error.script_foreign"),
        &[
            ("name", name.to_string()),
            ("binding", MARKER_BINDING.to_string()),
        ],
    )
}

pub(super) fn str_of<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

/// The script (a placeholder if new) and its workers.dev address; returns its secret names.
pub(super) fn worker(
    run: &mut Run,
    db: &Database,
    name: &str,
    existing: Option<Existing>,
    workers_dev: bool,
    host: &str,
) -> Result<Vec<String>, Failure> {
    let client = run.client;
    let secrets = if let Some(found) = existing {
        run.line(
            key!("cli.setup.worker_reused"),
            &[("name", name.to_string())],
        );
        if let Some(m) = found.marker {
            if run.state.script_marker.as_ref() != Some(&m) {
                run.update(|s| s.script_marker = Some(m))?;
            }
        } else {
            // An older setup: ours by record. The binding comes with the next `blog deploy`
            // (a script's bindings change only with a new version of its code).
            let m = match run.state.script_marker.clone() {
                Some(m) => m,
                None => run.random(new_marker())?,
            };
            run.update(|s| s.script_marker = Some(m))?;
            run.line(
                key!("cli.setup.marker_pending"),
                &[("binding", MARKER_BINDING.to_string())],
            );
        }
        // Never deployed by `blog` (no record, no `DB` binding): what serves is the
        // placeholder, e.g. after its upload's reply was lost.
        if run.state.placeholder_version.is_none()
            && run.state.deploys.is_empty()
            && found.db_id.is_none()
        {
            let v = crate::deploy::active_version(client, name).map_err(|e| run.api(&e))?;
            run.update(|s| s.placeholder_version = Some(v))?;
        }
        found.secrets
    } else {
        // Saved before the upload: a re-run after a lost reply recognises the script.
        let marker = match run.state.script_marker.clone() {
            Some(m) => m,
            None => run.random(new_marker())?,
        };
        run.update(|s| s.script_marker = Some(marker.clone()))?;
        upload_placeholder(client, name, &marker).map_err(|e| run.api(&e))?;
        // `blog rollback` must never land on the placeholder.
        let placeholder = crate::deploy::active_version(client, name).map_err(|e| run.api(&e))?;
        run.update(|s| s.placeholder_version = Some(placeholder))?;
        run.line(
            key!("cli.setup.worker_created"),
            &[("name", name.to_string())],
        );
        Vec::new()
    };
    if !workers_dev {
        run.line(
            key!("cli.setup.workers_dev_skipped"),
            &[("host", host.to_string())],
        );
        return Ok(secrets);
    }
    let on = workers_dev_enabled(client, name).map_err(|e| run.api(&e))?;
    // `blog deploy` turned it off for anonymity mode once the domain served the site; setup
    // must not undo that. A failed read stops here rather than turn it on.
    if !on
        && crate::anonymity::domain_works(&run.state)
        && crate::anonymity::on(db).map_err(|e| run.api(&e))?
    {
        let s = run.t(key!("cli.setup.status_kept_off"), &[]);
        run.line(key!("cli.setup.workers_dev"), &[("status", s)]);
        return Ok(secrets);
    }
    if !on {
        client
            .call(
                &Call::new(Endpoint::ScriptSubdomainSet)
                    .param("script_name", name.to_string())
                    .json(json!({"enabled": true})),
            )
            .map_err(|e| run.api(&e))?;
    }
    let s = run.t(
        if on {
            key!("cli.setup.status_already_on")
        } else {
            key!("cli.setup.status_turned_on")
        },
        &[],
    );
    run.line(key!("cli.setup.workers_dev"), &[("status", s)]);
    Ok(secrets)
}

/// The account's workers.dev subdomain; `None` if it has none yet.
/// <https://developers.cloudflare.com/api/resources/workers/subresources/subdomains/methods/get/>
pub(crate) fn workers_subdomain(client: &Client) -> Result<Option<String>, ApiError> {
    match client.call(&Call::new(Endpoint::SubdomainGet)) {
        Ok(v) => Ok(v
            .get("subdomain")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .filter(|s| valid_label(s))),
        // Not documented: an account that never opened Workers answers 404 / 10007, as a
        // missing script does.
        Err(e) if e.status == Some(404) || e.has_code(SCRIPT_NOT_FOUND) => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn valid_label(s: &str) -> bool {
    normalize_domain(&format!("{s}.x")).is_some() && !s.contains('.')
}

/// Secret names of the script, or `None` if the script does not exist yet.
pub(crate) fn script_secrets(client: &Client, name: &str) -> Result<Option<Vec<String>>, ApiError> {
    let call = Call::new(Endpoint::SecretList).param("script_name", name.to_string());
    match client.call_as::<Vec<SecretName>>(&call) {
        Ok(list) => Ok(Some(list.into_iter().map(|s| s.name).collect())),
        // Only Cloudflare's own "script not found": any other error (a bare 404 included)
        // may mean the script exists, and a placeholder must never replace a real Worker.
        Err(e) if e.has_code(SCRIPT_NOT_FOUND) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Bindings of the deployed script, as wrangler 4.160.0 reads them (`getSettings`:
/// `GET .../scripts/{name}/settings`, `result.bindings[]`; a plain-text binding carries
/// `text`, as `convertWorkerMetadataBindingsToFlatBindings` reads it).
/// <https://developers.cloudflare.com/api/resources/workers/subresources/scripts/subresources/settings/methods/get/>
pub(crate) fn script_bindings(client: &Client, name: &str) -> Result<Vec<Value>, ApiError> {
    let v = client
        .call(&Call::new(Endpoint::ScriptSettingsGet).param("script_name", name.to_string()))?;
    Ok(v.get("bindings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// First upload of the script: multipart with a `metadata` part and one ES module part.
/// Part names and the module type `application/javascript+module` as wrangler 4.160.0's
/// `createWorkerUploadForm` sends them; the marker as its plain-text binding
/// (`{name, type: "plain_text", text}`).
/// <https://developers.cloudflare.com/workers/configuration/multipart-upload-metadata/>
pub(super) fn upload_placeholder(
    client: &Client,
    name: &str,
    marker: &str,
) -> Result<(), ApiError> {
    let mut rnd = [0u8; 16];
    // A fixed boundary would also do: neither part can contain it.
    let _ = getrandom::getrandom(&mut rnd);
    let boundary = format!("plumblog{}", plumblog_auth::base64url::hex(&rnd));
    let metadata = json!({
        "main_module": "worker.js",
        "compatibility_date": crate::deploy::COMPATIBILITY_DATE,
        "bindings": [{"type": "plain_text", "name": MARKER_BINDING, "text": marker}],
        "tags": [crate::names::Names::of(name).tag],
    });
    let mut body = String::new();
    for (part, file, ctype, content) in [
        ("metadata", None, "application/json", metadata.to_string()),
        (
            "worker.js",
            Some("worker.js"),
            "application/javascript+module",
            PLACEHOLDER_JS.to_string(),
        ),
    ] {
        let _ = write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{part}\""
        );
        if let Some(f) = file {
            let _ = write!(body, "; filename=\"{f}\"");
        }
        let _ = write!(body, "\r\nContent-Type: {ctype}\r\n\r\n{content}\r\n");
    }
    let _ = write!(body, "--{boundary}--\r\n");
    client
        .call(
            &Call::new(Endpoint::ScriptUpload)
                .param("script_name", name.to_string())
                .raw(
                    format!("multipart/form-data; boundary={boundary}"),
                    body.into_bytes(),
                ),
        )
        .map(drop)
}

pub(crate) fn workers_dev_enabled(client: &Client, name: &str) -> Result<bool, ApiError> {
    let v = client
        .call(&Call::new(Endpoint::ScriptSubdomainGet).param("script_name", name.to_string()))?;
    Ok(v.get("enabled").and_then(Value::as_bool).unwrap_or(false))
}

pub(crate) fn secret_line(run: &mut Run, name: &str, set: bool) {
    let s = run.t(
        if set {
            key!("cli.setup.status_set")
        } else {
            key!("cli.setup.status_already_set")
        },
        &[],
    );
    run.line(
        key!("cli.setup.secret"),
        &[("name", name.to_string()), ("status", s)],
    );
}

pub(crate) fn delete_secret(run: &mut Run, script: &str, name: &str) -> Result<(), Failure> {
    let call = Call::new(Endpoint::SecretDelete)
        .param("script_name", script.to_string())
        .param("secret_name", name.to_string());
    run.client.call(&call).map(drop).map_err(|e| run.api(&e))
}

/// `PUT .../secrets {name, text, type: "secret_text"}`; the value is hidden in every error
/// and kept out of the state file.
pub(crate) fn put_secret(
    run: &mut Run,
    script: &str,
    name: &str,
    value: &str,
) -> Result<(), Failure> {
    let hidden = || {
        ApiToken::new(value).map_err(|_| {
            Failure::new(
                Code::Internal,
                run.cx.text,
                key!("cli.error.internal"),
                &[("detail", format!("secret {name} is not printable ASCII"))],
            )
        })
    };
    let call = Call::new(Endpoint::SecretPut)
        .param("script_name", script.to_string())
        .json(json!({"name": name, "text": value, "type": "secret_text"}))
        .secret(hidden()?);
    let kept = hidden()?;
    run.secrets.push(kept);
    run.client.call(&call).map(drop).map_err(|e| run.api(&e))
}
