//! Custom domains for `blog setup`: finding each host's zone, attaching the main domain and
//! its aliases to the Worker, and checking what the owner gave.

use crate::cloudflare::{ApiError, Call, Client, Endpoint};
use crate::setup::{Failure, Options, Run, WorkersDev, normalize_domain, printable};
use crate::state::SiteState;
use crate::text::{Code, Text};
use plumblog_i18n::key;
use plumblog_release::update;
use serde::Deserialize;
use serde_json::{Value, json};

/// The custom domain's host: the Worker's JS entry sends every other host (an alias) there.
pub const ORIGIN_HOST_BINDING: &str = "PLUMBLOG_ORIGIN_HOST";
/// The Worker's name, once its custom domain has served a version: the JS entry then sends
/// `<name>.<sub>.workers.dev` to the origin too (docs/decisions/2026-12-07-domain-aliases.md).
pub const DEV_NAME_BINDING: &str = "PLUMBLOG_DEV_NAME";

/// The bindings a deploy adds beside the core ones: the admin updater calls the Cloudflare API
/// about its own Worker with the first two; the rest redirect to the domain.
pub(crate) fn site_bindings(site: &crate::deploy::Site, s: &SiteState) -> Vec<Value> {
    let mut list = vec![
        json!({"type": "plain_text", "name": update::ACCOUNT_BINDING, "text": site.account}),
        json!({"type": "plain_text", "name": update::SCRIPT_BINDING, "text": site.worker}),
    ];
    list.extend(redirect_bindings(site, s));
    list
}

/// The deploy's redirect bindings. One address per site: aliases always go to the domain;
/// workers.dev only once the domain served a version (until then it is the smoke target) and
/// unless the owner kept it (`blog setup --keep-workers-dev`).
pub(crate) fn redirect_bindings(site: &crate::deploy::Site, s: &SiteState) -> Vec<Value> {
    let Some(host) = &site.domain else {
        return Vec::new();
    };
    let mut list = vec![json!({"type": "plain_text", "name": ORIGIN_HOST_BINDING, "text": host})];
    if s.domain_smoke_passed && !s.keep_workers_dev {
        list.push(json!({"type": "plain_text", "name": DEV_NAME_BINDING, "text": site.worker}));
    }
    list
}

/// Refuses a bad `--alias` (not a host, or the main domain itself) before any call.
pub(crate) fn check_aliases(opts: &Options, text: &Text) -> Result<(), Failure> {
    let main = opts.domain.as_deref().and_then(normalize_domain);
    for a in &opts.aliases {
        let Some(n) = normalize_domain(a) else {
            return Err(Failure::new(
                Code::DomainInvalid,
                text,
                key!("cli.error.domain_invalid"),
                &[("domain", printable(a))],
            ));
        };
        alias_differs(&n, main.as_deref(), text)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Zone {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct WorkerDomain {
    id: String,
    hostname: String,
    service: String,
}

/// The domain itself, then each parent with at least two labels (as wrangler's
/// `resolveDomain` tries them).
pub(crate) fn zone_candidates(host: &str) -> Vec<String> {
    let labels: Vec<&str> = host.split('.').collect();
    (0..labels.len().saturating_sub(1))
        .map(|i| labels[i..].join("."))
        .collect()
}

/// The zone holding `host` in this account. `GET /zones?name=&account.id=`, as wrangler's
/// `getZoneIdByDomain` calls it. <https://developers.cloudflare.com/api/resources/zones/methods/list/>
pub(crate) fn find_zone(client: &Client, host: &str) -> Result<Option<String>, ApiError> {
    let account = client.account_id().unwrap_or_default().to_string();
    for cand in zone_candidates(host) {
        let zones: Vec<Zone> = client.call_as(
            &Call::new(Endpoint::ZonesList)
                .query("name", cand.clone())
                .query("account.id", account.clone()),
        )?;
        if let Some(z) = zones.into_iter().find(|z| z.name == cand) {
            return Ok(Some(z.id));
        }
    }
    Ok(None)
}

/// Stored aliases stay (a re-run re-attaches them); given ones join, sorted and unique.
pub(crate) fn merged_aliases(
    stored: &[String],
    given: &[String],
    domain: Option<&str>,
    text: &Text,
) -> Result<Vec<String>, Failure> {
    let mut aliases = stored.to_vec();
    aliases.extend(given.iter().filter_map(|a| normalize_domain(a)));
    aliases.sort();
    aliases.dedup();
    if !aliases.is_empty() && domain.is_none() {
        return Err(Failure::new(
            Code::AliasNeedsDomain,
            text,
            key!("cli.error.alias_needs_domain"),
            &[],
        ));
    }
    for a in &aliases {
        alias_differs(a, domain, text)?;
    }
    Ok(aliases)
}

pub(crate) fn alias_differs(alias: &str, domain: Option<&str>, text: &Text) -> Result<(), Failure> {
    if domain == Some(alias) {
        return Err(Failure::new(
            Code::AliasSameAsDomain,
            text,
            key!("cli.error.alias_same_as_domain"),
            &[("alias", alias.to_string())],
        ));
    }
    Ok(())
}

/// Each alias with its zone; reads only.
pub(crate) fn alias_zones(run: &Run, aliases: &[String]) -> Result<Vec<(String, String)>, Failure> {
    aliases
        .iter()
        .map(|a| Ok((a.clone(), find_zone_or_fail(run, a)?)))
        .collect()
}

/// `--keep-workers-dev` also forgets that the domain passed, so the next deploy checks
/// workers.dev again and a dead domain cannot lock the owner out.
pub(crate) fn apply_workers_dev(s: &mut SiteState, wanted: WorkersDev) {
    match wanted {
        WorkersDev::AsStored => {}
        WorkersDev::Keep => {
            s.keep_workers_dev = true;
            s.domain_smoke_passed = false;
        }
        WorkersDev::Redirect => s.keep_workers_dev = false,
    }
}

/// `(removed, stored kept, all wanted)` aliases for this run.
pub(crate) type AliasPlan = (Vec<String>, Vec<String>, Vec<String>);

pub(crate) fn plan_aliases(
    stored: &[String],
    opts: &Options,
    domain: Option<&str>,
    text: &Text,
) -> Result<AliasPlan, Failure> {
    let removed = removals(opts, domain, text)?;
    let kept: Vec<String> = (stored.iter())
        .filter(|a| !removed.contains(a))
        .cloned()
        .collect();
    let all = merged_aliases(&kept, &opts.aliases, domain, text)?;
    Ok((removed, kept, all))
}

/// The normalized `--remove-alias` hosts; the main domain and a host also in `--alias` are refused.
pub(crate) fn removals(
    opts: &Options,
    domain: Option<&str>,
    text: &Text,
) -> Result<Vec<String>, Failure> {
    let mut out = Vec::new();
    for a in &opts.remove_aliases {
        let Some(n) = normalize_domain(a) else {
            return Err(Failure::new(
                Code::DomainInvalid,
                text,
                key!("cli.error.domain_invalid"),
                &[("domain", printable(a))],
            ));
        };
        let refuse = |code, k| Failure::new(code, text, k, &[("host", n.clone())]);
        if domain == Some(n.as_str()) {
            return Err(refuse(
                Code::AliasRemoveMain,
                key!("cli.error.alias_remove_main"),
            ));
        }
        if opts
            .aliases
            .iter()
            .any(|g| normalize_domain(g).as_deref() == Some(n.as_str()))
        {
            return Err(refuse(
                Code::AliasAddAndRemove,
                key!("cli.error.alias_add_and_remove"),
            ));
        }
        out.push(n);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Detaches each removed alias that is attached to this Worker; one attached elsewhere is
/// left alone.
fn detach_removed(run: &mut Run, worker: &str, removed: &[String]) -> Result<(), Failure> {
    if removed.is_empty() {
        return Ok(());
    }
    let list: Vec<WorkerDomain> = run
        .client
        .call_all_as(&Call::new(Endpoint::DomainList), 100, None)
        .map_err(|e| run.api(&e))?;
    for host in removed {
        let status = match list.iter().find(|d| d.hostname == *host) {
            Some(d) if d.service == worker => {
                run.client
                    .call(&Call::new(Endpoint::DomainDetach).param("domain_id", d.id.clone()))
                    .map_err(|e| run.api(&e))?;
                run.t(key!("cli.setup.status_detached"), &[])
            }
            Some(d) => run.t(
                key!("cli.setup.status_left_elsewhere"),
                &[("service", printable(&d.service))],
            ),
            None => run.t(key!("cli.setup.status_not_attached"), &[]),
        };
        run.line(
            key!("cli.setup.alias_removed"),
            &[("host", host.clone()), ("status", status)],
        );
    }
    Ok(())
}

/// Removed aliases are detached; then the domain, then each alias (an attached one is
/// reused). An alias is stored only once it is attached.
pub(crate) fn attach_all(
    run: &mut Run,
    worker: &str,
    main: Option<(&String, &String)>,
    aliases: &[(String, String)],
    removed: &[String],
) -> Result<(), Failure> {
    detach_removed(run, worker, removed)?;
    let Some((host, zone)) = main else {
        return Ok(());
    };
    attach_domain(run, worker, host, zone)?;
    for (host, zone) in aliases {
        attach_domain(run, worker, host, zone)?;
        run.update(|s| {
            if !s.aliases.contains(host) {
                s.aliases.push(host.clone());
                s.aliases.sort();
            }
        })?;
    }
    Ok(())
}

/// The zone holding `host`, or `ZoneNotFound`. Only reads.
pub(crate) fn find_zone_or_fail(run: &Run, host: &str) -> Result<String, Failure> {
    find_zone(run.client, host)
        .map_err(|e| run.api(&e))?
        .ok_or_else(|| {
            Failure::new(
                Code::ZoneNotFound,
                run.cx.text,
                key!("cli.error.zone_not_found"),
                &[
                    ("domain", host.to_string()),
                    ("tried", zone_candidates(host).join(", ")),
                ],
            )
        })
}

/// Whether `host` is a custom domain of `worker` in this account.
pub(crate) fn serves(client: &Client, worker: &str, host: &str) -> Result<bool, ApiError> {
    let list: Vec<WorkerDomain> =
        client.call_all_as(&Call::new(Endpoint::DomainList), 100, None)?;
    Ok(list
        .iter()
        .any(|d| d.hostname == host && d.service == worker))
}

/// `PUT /workers/domains {hostname, service, zone_id, environment}`; body as the Cloudflare
/// SDK wrangler 4.160.0 bundles (`client.workers.domains.update`) shows it.
pub(crate) fn attach_domain(
    run: &mut Run,
    worker: &str,
    host: &str,
    zone: &str,
) -> Result<(), Failure> {
    // Every page, filtered here: a server that ignored a hostname filter must not make an
    // attached domain look free.
    let list: Vec<WorkerDomain> = run
        .client
        .call_all_as(&Call::new(Endpoint::DomainList), 100, None)
        .map_err(|e| run.api(&e))?;
    let attached = match list.into_iter().find(|d| d.hostname == host) {
        Some(d) if d.service == worker => false,
        Some(d) => {
            return Err(Failure::new(
                Code::DomainTaken,
                run.cx.text,
                key!("cli.error.domain_taken"),
                &[
                    ("host", host.to_string()),
                    ("service", printable(&d.service)),
                ],
            ));
        }
        None => {
            run.client
                .call(&Call::new(Endpoint::DomainAttach).json(json!({
                    "hostname": host,
                    "service": worker,
                    "zone_id": zone,
                    "environment": "production",
                })))
                .map_err(|e| run.api(&e))?;
            true
        }
    };
    let s = run.t(
        if attached {
            key!("cli.setup.status_attached")
        } else {
            key!("cli.setup.status_reused")
        },
        &[],
    );
    run.line(
        key!("cli.setup.domain"),
        &[("host", host.to_string()), ("status", s)],
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::zone_candidates;

    #[test]
    fn zone_candidates_walk_up_to_two_labels() {
        assert_eq!(
            zone_candidates("a.blog.example.co"),
            ["a.blog.example.co", "blog.example.co", "example.co"]
        );
    }
}
