use super::{
    ApiError, Call, Client, Code, Database, Endpoint, Failure, Run, TURNSTILE_SECRET,
    TURNSTILE_SITE_KEY, Value, WidgetItem, WidgetSecret, d1, json, key, printable, put_secret,
    secret_line,
};

/// Every host that serves pages: the origin, and a kept workers.dev address (aliases and a
/// redirected workers.dev never show a form).
pub(super) fn turnstile_hosts(
    run: &Run,
    worker: &str,
    host: &str,
    subdomain: Option<&str>,
) -> Vec<String> {
    let mut hosts = vec![host.to_string()];
    if let Some(sub) = subdomain.filter(|_| run.state.keep_workers_dev) {
        let dev = format!("{worker}.{sub}.workers.dev");
        if dev != host {
            hosts.push(dev);
        }
    }
    hosts
}

/// The widget and its secret, always of one widget: Cloudflare never shows a Worker's secret, so
/// only this folder's record says which one it came from. That widget is the blog's, whatever
/// the site stores now (a restore brings another site's key; [`super::write_settings`] puts
/// this one back). Without it: the listed widget whose key the site stores, whatever it is
/// called. A key this account does not list (made in another account, or deleted) is kept and
/// reported. Without any key: `plumblog-<worker>`, found or created.
pub(super) fn turnstile(
    run: &mut Run,
    worker: &str,
    db: &Database,
    hosts: &[String],
    secrets: &[String],
) -> Result<(), Failure> {
    let stored: Option<String> = d1::settings(db, &[TURNSTILE_SITE_KEY])
        .map_err(|e| run.api(&e))?
        .into_iter()
        .next()
        .and_then(|(_, v)| serde_json::from_str(&v).ok())
        .filter(|k: &String| !k.is_empty());
    let widget_name = format!("plumblog-{worker}");
    let all: Vec<WidgetItem> = run
        .client
        .call_all_as(&Call::new(Endpoint::TurnstileList), 50, None)
        .map_err(|e| run.api(&e))?;
    let recorded = run.state.turnstile_site_key.clone();
    let listed = |k: &Option<String>| all.iter().find(|w| Some(&w.sitekey) == k.as_ref());
    let kept = listed(&recorded).or_else(|| listed(&stored));
    let trusted = kept.is_some_and(|w| {
        Some(&w.sitekey) == recorded.as_ref() && stored.as_ref().is_none_or(|k| *k == w.sitekey)
    });
    let has = secrets.iter().any(|s| s == TURNSTILE_SECRET);
    let widget_name = match (kept, recorded.clone().or(stored)) {
        (Some(w), _) => printable(&w.name),
        (None, Some(sitekey)) => return unlisted(run, sitekey, has),
        (None, None) => widget_name,
    };
    let sitekey = kept.map(|w| w.sitekey.clone());
    let same: Vec<String> = all
        .into_iter()
        .filter(|_| sitekey.is_none())
        .filter(|w| w.name == widget_name)
        .map(|w| printable(&w.sitekey))
        .collect();
    if same.len() > 1 {
        // Which one the site uses cannot be guessed; the owner deletes the extra ones.
        return Err(Failure::new(
            Code::TurnstileAmbiguous,
            run.cx.text,
            key!("cli.error.turnstile_ambiguous"),
            &[("name", widget_name), ("sitekeys", same.join(", "))],
        ));
    }
    let find = |c: &Client| -> Result<Option<WidgetItem>, ApiError> {
        let all: Vec<WidgetItem> = c.call_all_as(&Call::new(Endpoint::TurnstileList), 50, None)?;
        Ok(all.into_iter().find(|w| match &sitekey {
            Some(k) => w.sitekey == *k,
            None => w.name == widget_name,
        }))
    };
    // Created: the reply carries the secret. Found: read it from GET widget.
    let (widget, created) = run.find_or_create(
        |c| {
            find(c)?
                .map(|w| {
                    let got: WidgetSecret = c.call_as(
                        &Call::new(Endpoint::TurnstileGet).param("sitekey", w.sitekey.clone()),
                    )?;
                    Ok((got, w.domains))
                })
                .transpose()
        },
        |_| Ok(()),
        |c, ()| {
            let made: WidgetSecret = c.call_as(
                &Call::new(Endpoint::TurnstileCreate)
                    .json(json!({"name": widget_name, "domains": hosts, "mode": "managed"})),
            )?;
            Ok((made, hosts.to_vec()))
        },
    )?;
    let (w, domains) = widget;
    let s = run.status(created);
    run.line(
        key!("cli.setup.turnstile"),
        &[("name", widget_name.clone()), ("status", s)],
    );
    let missing: Vec<String> = hosts
        .iter()
        .filter(|h| !domains.contains(h))
        .cloned()
        .collect();
    if !missing.is_empty() {
        add_hosts(run, &w.sitekey, widget_name, &missing);
    }
    // Set again unless the record vouches for it: a new widget has a new secret, and one set
    // by a run that stopped, or by hand, may be any widget's.
    if has && trusted {
        secret_line(run, TURNSTILE_SECRET, false);
    } else {
        // A stop between the two writes must not leave a record of the widget before.
        if recorded.is_some_and(|k| k != w.sitekey) {
            run.update(|s| s.turnstile_site_key = None)?;
        }
        put_secret(run, worker, TURNSTILE_SECRET, &w.secret)?;
        secret_line(run, TURNSTILE_SECRET, true);
    }
    run.update(|s| s.turnstile_site_key = Some(w.sitekey))
}

/// A site key no widget of this account has: nothing is created, and what it needs is said.
fn unlisted(run: &mut Run, sitekey: String, has_secret: bool) -> Result<(), Failure> {
    let k = if has_secret {
        key!("cli.setup.turnstile_unlisted")
    } else {
        key!("cli.setup.turnstile_unlisted_no_secret")
    };
    run.line(
        k,
        &[
            ("sitekey", printable(&sitekey)),
            ("secret", TURNSTILE_SECRET.to_string()),
        ],
    );
    // On record with no secret, every later version would inherit one the Worker does not have.
    run.update(|s| s.turnstile_site_key = has_secret.then_some(sitekey))
}

/// The fields of a widget an update may send back; a `PUT` without one resets it.
const KEPT_FIELDS: [&str; 7] = [
    "name",
    "mode",
    "bot_fight_mode",
    "clearance_level",
    "ephemeral_id",
    "offlabel",
    "region",
];

/// Adds `missing` to the widget's hostnames, keeping those there and its other settings. A
/// refusal (a full list, say), or a widget read without its hostnames, is a warning naming the
/// hosts to add by hand, never a stop.
fn add_hosts(run: &mut Run, sitekey: &str, name: String, missing: &[String]) {
    let one = |e: Endpoint| Call::new(e).param("sitekey", sitekey.to_string());
    // false: the hostnames there are unknown, and a PUT of ours alone would drop them.
    let put = || -> Result<bool, ApiError> {
        let got = run.client.call(&one(Endpoint::TurnstileGet))?;
        let Some(there) = got["domains"].as_array() else {
            return Ok(false);
        };
        let mut body = serde_json::Map::new();
        for field in KEPT_FIELDS {
            if let Some(v) = got.get(field) {
                body.insert(field.to_string(), v.clone());
            }
        }
        let mut domains = there.clone();
        domains.extend(missing.iter().map(|h| json!(h)));
        body.insert("domains".to_string(), Value::Array(domains));
        run.client
            .call(&one(Endpoint::TurnstileUpdate).json(Value::Object(body)))?;
        Ok(true)
    };
    let done = put();
    let hosts = ("host", missing.join(", "));
    match done {
        Ok(true) => run.line(
            key!("cli.setup.turnstile_host_added"),
            &[("name", name), hosts],
        ),
        Ok(false) => run.line(
            key!("cli.setup.turnstile_hosts_unread"),
            &[("name", name), hosts],
        ),
        Err(e) => {
            let error = ("error", e.message(run.cx.text));
            run.line(
                key!("cli.setup.turnstile_host_missing"),
                &[("name", name), hosts, error],
            );
        }
    }
}

/// `--no-turnstile --yes-i-understand` on a site that had Turnstile: the setting goes (with
/// the Worker's own delete SQL and its content-version bump), then `TURNSTILE_SECRET`, then
/// the site key in state. The widget stays, named, for the owner to delete or reuse.
pub(super) fn turnstile_off(
    run: &mut Run,
    worker: &str,
    db: &Database,
    secrets: &[String],
) -> Result<(), Failure> {
    let stored = d1::settings(db, &[TURNSTILE_SITE_KEY]).map_err(|e| run.api(&e))?;
    let was_on = !stored.is_empty()
        || run.state.turnstile_site_key.is_some()
        || secrets.iter().any(|s| s == TURNSTILE_SECRET);
    if !stored.is_empty() {
        d1::delete_setting(db, TURNSTILE_SITE_KEY).map_err(|e| run.api(&e))?;
    }
    if secrets.iter().any(|s| s == TURNSTILE_SECRET) {
        run.client
            .call(
                &Call::new(Endpoint::SecretDelete)
                    .param("script_name", worker.to_string())
                    .param("secret_name", TURNSTILE_SECRET.to_string()),
            )
            .map_err(|e| run.api(&e))?;
    }
    if run.state.turnstile_site_key.is_some() {
        run.update(|s| s.turnstile_site_key = None)?;
    }
    if was_on {
        run.line(
            key!("cli.setup.turnstile_removed"),
            &[
                ("name", format!("plumblog-{worker}")),
                ("secret", TURNSTILE_SECRET.to_string()),
            ],
        );
    }
    run.line(key!("cli.setup.turnstile_off"), &[]);
    Ok(())
}
