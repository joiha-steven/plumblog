use super::{
    Bundle, CRON, Call, Code, Context, Database, DeployRecord, Endpoint, Event, EventKind, Failure,
    Injected, RequestId, Run, Runtime, SMOKE_CALL_TIMEOUT, Seen, Site, ThemeWant, active_version,
    deploy_with_its_secrets, json, key, plain_agent, printable, put_record, setup, smoke_once,
    smoke_url, state, store, upload_assets, upload_version,
};

/// What the smoke check looks at.
pub(crate) struct Targets {
    /// Pass/fail: its failure rolls back.
    pub(crate) main: String,
    /// `main` as the owner knows it.
    pub(super) main_shown: String,
    /// A custom domain that has never served a version: one try after `main` passed, a
    /// warning if it does not serve the version yet.
    domain: Option<(String, String)>,
    /// `main` is a custom domain that has not passed yet.
    domain_is_main: bool,
}

/// The origin, except for a custom domain that has not passed a smoke check yet: its
/// certificate may take longer than the check, so workers.dev decides and the domain is
/// only warned about. Without a workers.dev subdomain the domain decides, with a warning.
pub(crate) fn targets(run: &mut Run, site: &Site, rt: &Runtime) -> Result<Targets, Failure> {
    let text = run.cx.text;
    let origin = site.origin.trim_end_matches('/').to_string();
    let new_domain = site.domain.is_some() && !run.state.domain_smoke_passed;
    let sub = if new_domain {
        setup::workers_subdomain(run.client).map_err(|e| run.api(&e))?
    } else {
        None
    };
    if let Some(sub) = sub {
        let dev = format!("https://{}.{sub}.workers.dev", site.worker);
        return Ok(Targets {
            main: smoke_url(&dev, rt, text)?,
            main_shown: dev,
            domain: Some((smoke_url(&origin, rt, text)?, origin)),
            domain_is_main: false,
        });
    }
    if new_domain {
        run.line(
            key!("cli.deploy.domain_cert_wait"),
            &[("origin", origin.clone())],
        );
    }
    Ok(Targets {
        main: smoke_url(&origin, rt, text)?,
        main_shown: origin,
        domain: None,
        domain_is_main: new_domain,
    })
}

/// After the main check passed: one try on a new custom domain. Not serving the version yet
/// is a warning; serving it (here or as the main target) makes the domain the smoke target
/// from now on.
pub(super) fn check_domain(
    run: &mut Run,
    t: &Targets,
    version: &str,
    theme: ThemeWant,
    rt: &Runtime,
) -> Result<Injected, Failure> {
    let mut injected = Injected::default();
    let passed = match &t.domain {
        None => t.domain_is_main,
        Some((url, shown)) => {
            let agent = plain_agent(rt.smoke_base.is_some(), SMOKE_CALL_TIMEOUT, 3);
            let left = || SMOKE_CALL_TIMEOUT;
            match smoke_once(&agent, url, version, theme, &left, &|_| {}, 0) {
                Ok(home) => {
                    injected = home.injected;
                    run.line(key!("cli.deploy.domain_ok"), &[("origin", shown.clone())]);
                    true
                }
                Err(seen) => {
                    let words = seen.words(run.cx.text, version);
                    run.line(
                        key!("cli.deploy.domain_pending"),
                        &[("origin", shown.clone()), ("seen", words)],
                    );
                    false
                }
            }
        }
    };
    if passed {
        run.update(|s| s.domain_smoke_passed = true)?;
    }
    Ok(injected)
}

/// One system log row per event in the site's own D1, as the Worker writes them
/// (crates/worker d1/log.rs). A failure is reported, never fatal: the deploy is done.
pub(crate) fn log_events(run: &mut Run, db: &Database, events: &[Event]) {
    const SQL: &str = "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, \
                       detail) VALUES (?, ?, ?, NULL, NULL, ?)";
    let rows: Vec<[String; 4]> = events
        .iter()
        .map(|e| {
            [
                e.at_ms().to_string(),
                e.request_id().as_str().to_string(),
                e.kind().as_str().to_string(),
                e.detail(),
            ]
        })
        .collect();
    let refs: Vec<Vec<&str>> = rows
        .iter()
        .map(|r| r.iter().map(String::as_str).collect())
        .collect();
    let stmts: Vec<(&str, &[&str])> = refs.iter().map(|r| (SQL, r.as_slice())).collect();
    if let Err(e) = db.batch(&stmts) {
        let msg = e.message(run.cx.text);
        run.line(key!("cli.deploy.log_failed"), &[("error", msg)]);
    }
}

pub(crate) fn request_id(kind: &str, now_ms: i64) -> RequestId {
    RequestId::parse(&format!("cli-{kind}-{now_ms}")).unwrap_or_else(RequestId::unknown)
}

pub(crate) fn at_ms(cx: &Context) -> u64 {
    u64::try_from(cx.now_ms).unwrap_or(0)
}

/// Assets, the new version and the version serving now. Nothing is switched yet.
pub(super) fn ship(
    run: &mut Run,
    site: &Site,
    b: &Bundle,
    rec: &mut DeployRecord,
    mut optional: super::upload::Optional,
) -> Result<(String, String, crate::plan::Probe), Failure> {
    optional.jobs = super::jobs::before_version(run, site, optional.jobs, optional.quiet_logs)?;
    let assets_jwt = upload_assets(run, site, b)?;
    let theme = rec.theme.clone();
    let super::upload::Uploaded {
        version,
        refusal,
        plan,
    } = upload_version(run, site, b, &assets_jwt, theme.as_ref(), &optional)?;
    rec.version = Some(version.clone());
    rec.rate_limits_off = refusal.is_some();
    rec.rate_limits_refusal = refusal;
    put_record(run, rec)?;
    let previous = active_version(run.client, &site.worker).map_err(|e| run.api(&e))?;
    rec.previous = Some(previous.clone());
    put_record(run, rec)?;
    run.line(
        key!("cli.deploy.previous"),
        &[("version", previous.clone())],
    );
    Ok((version, previous, plan))
}

/// Switches to `version`. A lost reply may still have switched, so the active version is
/// read back: only that says whether the new version serves.
pub(super) fn switch(
    run: &mut Run,
    site: &Site,
    rec: &mut DeployRecord,
    version: &str,
) -> Result<(), Failure> {
    let Err(sent) = deploy_with_its_secrets(run, &site.worker, version) else {
        run.line(
            key!("cli.deploy.deployed"),
            &[("version", version.to_string())],
        );
        return Ok(());
    };
    match active_version(run.client, &site.worker) {
        Ok(active) if active == version => {
            run.line(
                key!("cli.deploy.deployed_anyway"),
                &[("version", version.to_string())],
            );
            Ok(())
        }
        Ok(_) => {
            rec.outcome = "failed".into();
            Err(run.api(&sent))
        }
        Err(_) => {
            rec.outcome = "deploy_uncertain".into();
            Err(run.api(&sent))
        }
    }
}

/// Records the smoke result; on failure deploys `previous` again.
pub(super) fn settle(
    run: &mut Run,
    site: &Site,
    rec: &mut DeployRecord,
    smoked: Result<(), Seen>,
    version: &str,
    previous: &str,
    flow: &super::Flow,
) -> Result<(), Failure> {
    let cx = run.cx;
    let pooled_theme = flow.bundle_given && super::theme::is_pooled(run, rec.theme.as_ref());
    let seen = match smoked {
        Ok(()) => {
            rec.outcome = "deployed".into();
            rec.smoke = Some("passed".into());
            return Ok(());
        }
        Err(seen) => seen,
    };
    let seen_theme = matches!(seen, super::smoke::Seen::Theme(_));
    rec.smoke = Some(seen.record());
    let words = seen.words(cx.text, version);
    if let Err(e) = deploy_with_its_secrets(run, &site.worker, previous) {
        rec.outcome = "deploy_uncertain".into();
        return Err(Failure::new(
            Code::SmokeFailed,
            cx.text,
            key!("cli.error.smoke_rollback_failed"),
            &[
                ("version", version.to_string()),
                ("seen", words),
                ("previous", previous.to_string()),
                ("error", e.message(cx.text)),
            ],
        ));
    }
    rec.outcome = "rolled_back".into();
    // An older `--bundle` and a carried theme of a shape it does not read, and the site rendered
    // another theme: say that, not only what the check saw.
    let k = rolled_back_key(pooled_theme, seen_theme);
    Err(Failure::new(
        Code::SmokeFailed,
        cx.text,
        k,
        &[
            ("version", version.to_string()),
            ("seen", words),
            ("previous", previous.to_string()),
            ("path", state::path(cx.dir).display().to_string()),
        ],
    ))
}

/// The rollback message: the one about a newer bundle only when an older `--bundle` was given
/// (`pooled_theme` includes that), a pooled theme was carried and the site rendered another theme.
fn rolled_back_key(pooled_theme: bool, seen_theme: bool) -> plumblog_i18n::Key {
    if pooled_theme && seen_theme {
        key!("cli.error.smoke_rolled_back_theme_newer")
    } else {
        key!("cli.error.smoke_rolled_back")
    }
}

/// The cron, after a deploy that stands. PUT is idempotent, so a failure only asks for
/// another `blog deploy`.
/// <https://developers.cloudflare.com/api/resources/workers/subresources/schedules/methods/update/>
pub(super) fn cron(run: &mut Run, site: &Site, rec: &mut DeployRecord) -> Result<(), Failure> {
    let call = Call::new(Endpoint::SchedulesPut)
        .param("script_name", site.worker.clone())
        .json(json!([{"cron": CRON}]));
    match run.client.call(&call) {
        Ok(_) => {
            run.line(key!("cli.deploy.cron"), &[("cron", CRON.to_string())]);
            Ok(())
        }
        Err(e) => {
            rec.outcome = "deployed_cron_failed".into();
            Err(Failure::new(
                Code::CronFailed,
                run.cx.text,
                key!("cli.error.cron_failed"),
                &[
                    ("version", rec.version.clone().unwrap_or_default()),
                    ("error", e.message(run.cx.text)),
                ],
            ))
        }
    }
}

/// A bundle missing a migration the database already ran is older code than the database.
pub(super) fn check_not_older(
    run: &Run,
    b: &Bundle,
    recorded: &[String],
    allow: bool,
) -> Result<(), Failure> {
    let missing: Vec<&String> = recorded
        .iter()
        .filter(|r| !b.migrations.iter().any(|m| &m.name == *r))
        .collect();
    if missing.is_empty() || allow {
        return Ok(());
    }
    let list: Vec<String> = missing.iter().map(|m| printable(m)).collect();
    Err(Failure::new(
        Code::BundleOlder,
        run.cx.text,
        key!("cli.error.bundle_older"),
        &[("list", list.join(", "))],
    ))
}

/// System log rows for this run: migrations it applied, the one that failed, and the deploy
/// itself whatever its outcome. Never fails the command.
pub(super) fn log_run(run: &mut Run, db: &Database, rec: &DeployRecord) {
    let cx = run.cx;
    let rid = request_id("deploy", cx.now_ms);
    let mut events: Vec<Event> = rec
        .migrations
        .iter()
        .map(|m| Event::new(EventKind::Migration, rid.clone(), at_ms(cx)).subject(m))
        .collect();
    if rec.outcome == "migration_failed"
        && let Some(f) = &run.state.migrations.failed
    {
        events.push(
            Event::new(EventKind::Migration, rid.clone(), at_ms(cx)).subject(&format!(
                "{} failed (restore: bookmark {})",
                f.name, f.bookmark
            )),
        );
    }
    let verb = match rec.kind.as_deref() {
        Some("theme_push") => "theme push",
        Some("theme_default") => "theme default",
        _ => "deploy",
    };
    let theme = rec.theme.as_ref().map_or_else(
        || "default".to_string(),
        |t| format!("{} {}", t.name, store::short(&t.hash)),
    );
    let mut event = Event::new(EventKind::Deploy, rid, at_ms(cx))
        .subject(&format!(
            "{verb} {} {} (previous {})",
            rec.version.as_deref().unwrap_or("-"),
            rec.outcome,
            rec.previous.as_deref().unwrap_or("-")
        ))
        .field("smoke", rec.smoke.as_deref().unwrap_or(""))
        .field("migrations", &rec.migrations.len().to_string())
        .field("theme", &theme);
    if rec.rate_limits_off {
        event = event
            .field("rate_limits", "off")
            .field("refusal", rec.rate_limits_refusal.as_deref().unwrap_or(""));
    }
    events.push(event);
    log_events(run, db, &events);
}

#[cfg(test)]
mod rollback_key_tests {
    use super::*;

    #[test]
    fn only_a_pooled_theme_under_a_given_bundle_that_rendered_another_theme_gets_the_newer_bundle_words()
     {
        let newer = key!("cli.error.smoke_rolled_back_theme_newer");
        let plain = key!("cli.error.smoke_rolled_back");
        assert_eq!(rolled_back_key(true, true), newer);
        // No `--bundle` (so `pooled_theme` is false), or the check saw something else.
        assert_eq!(rolled_back_key(false, true), plain);
        assert_eq!(rolled_back_key(true, false), plain);
    }
}
