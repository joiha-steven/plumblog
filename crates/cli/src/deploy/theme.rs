use super::{
    ApiError, Bundle, Client, Code, Duration, Failure, Run, Runtime, Site, THEME_BINDING,
    ThemeCarry, ThemeRecord, Value, active_version, key, plain_agent, setup, smoke_url, store,
    str_at, version_bindings,
};

/// The active version's pushed theme name, from its `PLUMBLOG_THEME` binding: `(version,
/// name)`.
pub(crate) fn active_theme(run: &Run, site: &Site) -> Result<(String, Option<String>), Failure> {
    let active = active_version(run.client, &site.worker).map_err(|e| run.api(&e))?;
    let name = theme_binding(run.client, &site.worker, &active).map_err(|e| run.api(&e))?;
    Ok((active, name))
}

/// `PLUMBLOG_THEME` of `version`, if set.
pub(crate) fn theme_binding(
    client: &Client,
    worker: &str,
    version: &str,
) -> Result<Option<String>, ApiError> {
    Ok(version_bindings(client, worker, version)?
        .iter()
        .find(|b| {
            b.get("type").and_then(Value::as_str) == Some("plain_text")
                && b.get("name").and_then(Value::as_str) == Some(THEME_BINDING)
        })
        .and_then(|b| str_at(b, "text"))
        .map(str::to_string))
}

/// The theme the serving version has, to upload again with the new one: the local copy when
/// the deploy record of the serving version names its hash, else fetched from the site and
/// verified. `None`: no pushed theme, or [`ThemeCarry::Drop`].
pub(super) fn carry_theme(
    run: &mut Run,
    site: &Site,
    base: &str,
    carry: ThemeCarry,
    rt: &Runtime,
) -> Result<Option<store::Built>, Failure> {
    let (active, name) = active_theme(run, site)?;
    let Some(name) = name else {
        return Ok(None);
    };
    if carry == ThemeCarry::Drop {
        run.line(key!("cli.deploy.theme_dropped"), &[("name", name)]);
        return Ok(None);
    }
    let expected = run
        .state
        .deploys
        .iter()
        .rev()
        .find(|d| d.version.as_deref() == Some(active.as_str()))
        .and_then(|d| d.theme.clone())
        .filter(|t| t.name == name)
        .map(|t| t.hash);
    if let Some(h) = &expected {
        match store::load(run.cx.dir, &name, h) {
            Ok(b) => {
                run.line(
                    key!("cli.deploy.theme_local"),
                    &[("name", name), ("hash", store::short(h).to_string())],
                );
                return Ok(Some(b));
            }
            Err(why) => run.line(
                key!("cli.deploy.theme_local_unusable"),
                &[("name", name.clone()), ("reason", why.words(run.cx.text))],
            ),
        }
    }
    // From workers.dev when the site has a custom domain: a cache rule there ("Cache
    // Everything") may serve an older theme.json that still matches its own hash.
    let sub = match &site.domain {
        Some(_) => setup::workers_subdomain(run.client).map_err(|e| run.api(&e))?,
        None => None,
    };
    let base = match sub {
        Some(sub) => smoke_url(
            &format!("https://{}.{sub}.workers.dev", site.worker),
            rt,
            run.cx.text,
        )?,
        None => base.to_owned(),
    };
    let agent = plain_agent(rt.smoke_base.is_some(), THEME_FETCH_TIMEOUT, 3);
    let fresh = run.cx.now_ms.to_string();
    let fetched = store::fetch(&agent, &base, &name, &fresh).and_then(|b| match &expected {
        Some(h) if *h != b.doc.hash => Err(store::Why::Said(
            key!("cli.theme.why.served_other"),
            vec![
                ("served", store::short(&b.doc.hash).to_string()),
                ("recorded", store::short(h).to_string()),
            ],
        )),
        _ => Ok(b),
    });
    let b = fetched.map_err(|why| {
        Failure::new(
            Code::ThemeUnrecoverable,
            run.cx.text,
            key!("cli.error.theme_unrecoverable"),
            &[("name", name.clone()), ("reason", why.words(run.cx.text))],
        )
    })?;
    store::save(run.cx.dir, &b).map_err(|(path, reason)| theme_unwritable(run, path, reason))?;
    run.line(
        key!("cli.deploy.theme_fetched"),
        &[
            ("name", name),
            ("hash", store::short(&b.doc.hash).to_string()),
        ],
    );
    Ok(Some(b))
}

/// Per request while fetching a theme back from the site (assets may be 25 MB).
pub(super) const THEME_FETCH_TIMEOUT: Duration = Duration::from_secs(60);

pub(crate) fn theme_unwritable(run: &Run, path: String, reason: String) -> Failure {
    Failure::new(
        Code::ThemeDirUnreadable,
        run.cx.text,
        key!("cli.theme.dir_unreadable"),
        &[("dir", path), ("reason", reason)],
    )
}

/// Adds the theme's files (from its local copy) to the bundle's assets; its record.
pub(crate) fn attach_theme(
    run: &Run,
    b: &mut Bundle,
    t: &store::Built,
) -> Result<ThemeRecord, Failure> {
    let extra = store::assets(run.cx.dir, t)
        .map_err(|(path, reason)| theme_unwritable(run, path, reason))?;
    b.assets.retain(|a| !a.path.starts_with("/_theme/"));
    b.assets.extend(extra);
    Ok(t.record())
}

/// The theme on record is a pooled document (`THEME_API_POOL`), which a Worker from before it
/// does not read.
pub(super) fn is_pooled(run: &Run, theme: Option<&ThemeRecord>) -> bool {
    theme.is_some_and(|t| {
        store::load(run.cx.dir, &t.name, &t.hash)
            .is_ok_and(|b| b.doc.api > plumblog_render::THEME_API)
    })
}
