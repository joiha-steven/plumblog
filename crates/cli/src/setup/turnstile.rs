use super::{
    ApiError, Call, Client, Code, Database, Endpoint, Failure, Run, TURNSTILE_SECRET,
    TURNSTILE_SITE_KEY, WidgetItem, WidgetSecret, d1, json, key, printable, put_secret,
    secret_line,
};

pub(super) fn turnstile(
    run: &mut Run,
    worker: &str,
    host: &str,
    secrets: &[String],
) -> Result<(), Failure> {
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
                    .json(json!({"name": widget_name, "domains": [host], "mode": "managed"})),
            )?;
            Ok((made, vec![host.to_string()]))
        },
    )?;
    let (w, domains) = widget;
    let s = run.status(created);
    run.line(
        key!("cli.setup.turnstile"),
        &[("name", widget_name.clone()), ("status", s)],
    );
    if !domains.iter().any(|d| d == host) {
        run.line(
            key!("cli.setup.turnstile_host_missing"),
            &[("name", widget_name), ("host", host.to_string())],
        );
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
