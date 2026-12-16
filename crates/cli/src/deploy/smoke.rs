use super::{
    Code, Database, Duration, ENTRY_HEADER, Failure, HIT_PROBES, Run, Runtime, SMOKE_BASE_ENV,
    SMOKE_CALL_TIMEOUT, SMOKE_FIRST_WAIT, SMOKE_MAX_WAIT, Targets, Text, ThemeWant, VERSION_HEADER,
    key, plain_agent, printable,
};

/// Cloudflare's Web Analytics script as its automatic setup injects it (the versioned name; a
/// snippet the owner added by hand names no version).
const INJECTED_BEACON: &str = r#"src="https://static.cloudflareinsights.com/beacon.min.js/v"#;

/// Cloudflare's JavaScript detections script (Bot Fight Mode), injected into HTML pages.
const INJECTED_JSD: &str = "/cdn-cgi/challenge-platform/scripts/jsd/main";

/// Which Cloudflare scripts a page carried that plumblog's script policy blocks.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Injected {
    /// The Web Analytics beacon.
    pub(super) beacon: bool,
    /// The JavaScript detections script.
    pub(super) jsd: bool,
}

impl Injected {
    pub(super) fn of(body: &str) -> Self {
        Self {
            beacon: body.contains(INJECTED_BEACON),
            jsd: body.contains(INJECTED_JSD),
        }
    }

    pub(super) fn or(self, other: Self) -> Self {
        Self {
            beacon: self.beacon || other.beacon,
            jsd: self.jsd || other.jsd,
        }
    }
}

/// What a passed check saw besides the version.
pub(super) struct Home {
    /// A page came from the JS entry's cache.
    pub(super) hit: bool,
    /// Scripts Cloudflare injects into the pages of this address.
    pub(super) injected: Injected,
}

/// What a failed smoke check saw: data for the record, words for the owner.
pub(super) enum Seen {
    NoReply(&'static str, String),
    Status(&'static str, u16),
    Version(String),
    /// `/` rendered with another theme than wanted.
    Theme(crate::smoke_theme::Mismatch),
}

impl Seen {
    pub(super) fn record(&self) -> String {
        match self {
            Self::NoReply(p, _) => format!("{p} no-reply"),
            Self::Status(p, s) => format!("{p} http-{s}"),
            Self::Version(v) => format!("/healthz version {v}"),
            Self::Theme(m) => m.record(),
        }
    }

    pub(super) fn words(&self, text: &Text, want: &str) -> String {
        match self {
            Self::NoReply(p, d) => text.t(
                key!("cli.deploy.seen_no_reply"),
                &[("path", (*p).to_string()), ("detail", d.clone())],
            ),
            Self::Status(p, s) => text.t(
                key!("cli.deploy.seen_status"),
                &[("path", (*p).to_string()), ("status", s.to_string())],
            ),
            Self::Version(v) => text.t(
                key!("cli.deploy.seen_version"),
                &[("got", v.clone()), ("want", want.to_string())],
            ),
            Self::Theme(m) => m.words(text),
        }
    }
}

/// One try. Each call's timeout is capped by `left()`, so the check never outlives its budget.
pub(super) fn smoke_once(
    agent: &ureq::Agent,
    base: &str,
    version: &str,
    theme: ThemeWant,
    left: &dyn Fn() -> Duration,
    pause: &dyn Fn(Duration),
    probes: usize,
) -> Result<Home, Seen> {
    let get = |path: &'static str| -> Result<ureq::http::Response<ureq::Body>, Seen> {
        let time = left().min(SMOKE_CALL_TIMEOUT);
        if time.is_zero() {
            return Err(Seen::NoReply(path, "0 s left".into()));
        }
        let r = agent
            .get(&format!("{base}{path}"))
            // Cloudflare injects its script only into what is asked for as HTML.
            .header("accept", "text/html")
            .config()
            .timeout_global(Some(time))
            .build()
            .call()
            .map_err(|e| Seen::NoReply(path, e.to_string()))?;
        let s = r.status().as_u16();
        if s == 200 {
            Ok(r)
        } else {
            Err(Seen::Status(path, s))
        }
    };
    let health = get("/healthz")?;
    let got = health
        .headers()
        .get(VERSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if got != version {
        return Err(Seen::Version(if got.is_empty() {
            "-".into()
        } else {
            printable(&got)
        }));
    }
    let home = get("/")?;
    let header = |n: &str| {
        home.headers()
            .get(n)
            .and_then(|v| v.to_str().ok())
            .map(printable)
    };
    let package = header(plumblog_model::package_store::PACKAGE_HEADER);
    let got = header(plumblog_render::pushed::THEME_HEADER);
    theme.check(got, package).map_err(Seen::Theme)?;
    // A body that cannot be read says nothing either way: the status already passed.
    let injected = home
        .into_body()
        .read_to_string()
        .map(|b| Injected::of(&b))
        .unwrap_or_default();
    // The Worker's JS entry serves cache hits from a key built from `PLUMBLOG_THEME_TAG`; the
    // cache put runs after the first response, so ask a few times. Only a JS hit proves the
    // binding matches the Rust key (a wrong one just misses into wasm, which still sends the
    // right header), so seeing none is a warning for the caller, never a failure here.
    let mut wait = SMOKE_FIRST_WAIT;
    for _ in 0..probes {
        if left() <= wait {
            break;
        }
        pause(wait);
        wait = (wait * 2).min(SMOKE_MAX_WAIT);
        let Ok(r) = get("/") else { continue };
        let is =
            |name: &str, v: &str| r.headers().get(name).and_then(|h| h.to_str().ok()) == Some(v);
        if is(ENTRY_HEADER, "js") && is("x-plumblog-cache", "hit") {
            return Ok(Home {
                hit: true,
                injected,
            });
        }
    }
    Ok(Home {
        hit: false,
        injected,
    })
}

/// `GET <base>/healthz` until it answers 200 with `x-plumblog-version: <version>`, then
/// `GET <base>/` for 200 rendered with the theme `theme` names; retried with backoff. Calls
/// and waits together end within `rt.smoke_budget`. The result says which Cloudflare
/// scripts the page carried.
pub(super) fn smoke(
    run: &mut Run,
    t: &Targets,
    version: &str,
    theme: ThemeWant,
    rt: &Runtime,
) -> Result<Injected, Seen> {
    let base = t.main.as_str();
    run.line(
        key!("cli.deploy.smoke_wait"),
        &[
            ("origin", t.main_shown.clone()),
            ("seconds", rt.smoke_budget.as_secs().to_string()),
        ],
    );
    let agent = plain_agent(rt.smoke_base.is_some(), SMOKE_CALL_TIMEOUT, 3);
    let start = rt.clock.elapsed();
    let spent = || rt.clock.elapsed().saturating_sub(start);
    let left = || rt.smoke_budget.saturating_sub(spent());
    let mut wait = SMOKE_FIRST_WAIT;
    loop {
        let probes = if matches!(theme, ThemeWant::Any) {
            0
        } else {
            HIT_PROBES
        };
        let seen = match smoke_once(
            &agent,
            base,
            version,
            theme,
            &left,
            &|d| rt.clock.sleep(d),
            probes,
        ) {
            Ok(Home { hit, injected }) => {
                run.line(
                    key!("cli.deploy.smoke_ok"),
                    &[("version", version.to_string())],
                );
                if probes > 0 && !hit {
                    run.line(key!("cli.deploy.fast_path_unseen"), &[]);
                }
                return Ok(injected);
            }
            Err(s) => s,
        };
        if spent() + wait >= rt.smoke_budget {
            return Err(seen);
        }
        rt.clock.sleep(wait);
        wait = (wait * 2).min(SMOKE_MAX_WAIT);
    }
}

/// Where a smoke check goes for `origin`: the origin itself, or with [`SMOKE_BASE_ENV`] (a
/// loopback test server) `<base>/<host>`.
pub(super) fn smoke_url(origin: &str, rt: &Runtime, text: &Text) -> Result<String, Failure> {
    let origin = origin.trim_end_matches('/');
    match &rt.smoke_base {
        Some(b) if crate::cloudflare::client::base_override_ok(b) => Ok(format!(
            "{}/{}",
            b.trim_end_matches('/'),
            origin.trim_start_matches("https://")
        )),
        Some(b) => Err(Failure::new(
            Code::SmokeBaseRefused,
            text,
            key!("cli.error.smoke_base_refused"),
            &[("var", SMOKE_BASE_ENV.to_string()), ("value", printable(b))],
        )),
        None => Ok(origin.to_string()),
    }
}

/// The script policy blocks the injected script, so it only costs a console error; turning it
/// off is a zone setting, which the deploy never changes.
pub(super) fn warn_injected(run: &mut Run, db: &Database, found: Injected) {
    if found.jsd {
        run.line(key!("cli.deploy.bot_script"), &[]);
    }
    if !found.beacon {
        return;
    }
    run.line(key!("cli.deploy.analytics_beacon"), &[]);
    match crate::anonymity::on(db) {
        Ok(true) => run.line(key!("cli.deploy.analytics_beacon_anonymity"), &[]),
        Ok(false) => {}
        Err(e) => {
            let error = e.message(run.cx.text);
            run.line(
                key!("cli.deploy.analytics_beacon_mode_unread"),
                &[("error", error)],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Injected;

    #[test]
    fn spots_the_bot_script_and_the_beacon_separately() {
        let jsd = r"<script>var a=document.createElement('script');a.src='/cdn-cgi/challenge-platform/scripts/jsd/main.js';</script>";
        let rum =
            r#"<script src="https://static.cloudflareinsights.com/beacon.min.js/v1a2b"></script>"#;
        let at = |beacon, jsd| Injected { beacon, jsd };
        assert_eq!(Injected::of(jsd), at(false, true));
        assert_eq!(Injected::of(rum), at(true, false));
        assert_eq!(Injected::of("<html></html>"), at(false, false));
        assert_eq!(Injected::of(&format!("{jsd}{rum}")), at(true, true));
    }
}
