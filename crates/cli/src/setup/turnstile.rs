use super::{
    ApiError, Call, Client, Code, Database, Endpoint, Failure, Run, TURNSTILE_SECRET,
    TURNSTILE_SITE_KEY, Value, WidgetItem, WidgetSecret, d1, json, key, printable, put_secret,
    secret_line,
};

pub(super) fn turnstile(
    run: &mut Run,
    worker: &str,
    host: &str,
    subdomain: Option<&str>,
    secrets: &[String],
) -> Result<(), Failure> {
    // Every host that serves pages: the origin, and a kept workers.dev address (aliases and a
    // redirected workers.dev never show a form).
    let mut hosts = vec![host.to_string()];
    if let Some(sub) = subdomain.filter(|_| run.state.keep_workers_dev) {
        let dev = format!("{worker}.{sub}.workers.dev");
        if dev != host {
            hosts.push(dev);
        }
    }
    let widget_name = format!("plumblog-{worker}");
    let all: Vec<WidgetItem> = run
        .client
        .call_all_as(&Call::new(Endpoint::TurnstileList), 50, None)
        .map_err(|e| run.api(&e))?;
    let same: Vec<String> = all
        .into_iter()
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
        Ok(all.into_iter().find(|w| w.name == widget_name))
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
                    .json(json!({"name": widget_name, "domains": &hosts, "mode": "managed"})),
            )?;
            Ok((made, hosts.clone()))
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
    // A newly created widget has a new secret, so an existing TURNSTILE_SECRET is stale.
    let has = secrets.iter().any(|s| s == TURNSTILE_SECRET);
    if has && !created {
        secret_line(run, TURNSTILE_SECRET, false);
    } else {
        put_secret(run, worker, TURNSTILE_SECRET, &w.secret)?;
        secret_line(run, TURNSTILE_SECRET, true);
    }
    run.update(|s| s.turnstile_site_key = Some(w.sitekey))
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
