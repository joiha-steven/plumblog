//! The `[server]` table of `plugin.toml` (docs/architecture/plugin-server.md), read apart from
//! the rest of the manifest: whatever is wrong with it stops the server part only, so the
//! browser part of the plugin always loads.

use super::{MAX_HOSTS, check_hosts};
use crate::problem::{Problem, ProblemKind};
use crate::theme::ThemeFiles;
use plumblog_model::plugin_server::{SERVER_API, SERVER_API_MIN, ServerManifest, ServerProblem};

/// What a plugin's `[server]` table holds.
#[derive(Clone, Default)]
pub(crate) struct Server {
    manifest: Option<ServerManifest>,
    /// Why a declared table cannot be used at all: unreadable, or a host that breaks the rules.
    fault: Option<Problem>,
}

impl Server {
    pub(super) fn read(table: Option<serde_json::Value>, files: &dyn ThemeFiles) -> Self {
        let Some(table) = table else {
            return Self::default();
        };
        match serde_json::from_value::<ServerManifest>(table.clone()) {
            Ok(m) => {
                // A sound `entry` path that names no file would break the upload of every part.
                let missing = (!m.problems().contains(&ServerProblem::Entry)
                    && files.read(&m.entry).is_none())
                .then(|| Problem::new(ProblemKind::FileMissing, &[("path", &m.entry)]));
                Self {
                    fault: check_hosts(&m.hosts).err().or(missing),
                    manifest: Some(m),
                }
            }
            // The parser's own words are English and name no line: say which key it was.
            Err(e) => Self {
                manifest: None,
                fault: Some(unreadable(&table, &e.to_string())),
            },
        }
    }

    /// The part the plugin Worker may run.
    pub(crate) fn usable(&self) -> Option<&ServerManifest> {
        let m = self.manifest.as_ref().filter(|_| self.fault.is_none())?;
        (!m.problems().iter().any(ServerProblem::fatal)).then_some(m)
    }

    pub(crate) fn declared(&self) -> Option<&ServerManifest> {
        self.manifest.as_ref()
    }

    pub(crate) fn fault(&self) -> Option<&Problem> {
        self.fault.as_ref()
    }

    /// Everything wrong with the table: why it cannot be used, then each problem the model
    /// finds in what could be read. `blog plugin check` refuses them all.
    pub(super) fn problems(&self) -> Vec<Problem> {
        let mut out: Vec<Problem> = self.fault.iter().cloned().collect();
        let Some(m) = &self.manifest else {
            return out;
        };
        for p in m.problems() {
            let p = said(&p, m);
            // A list over the cap is the fault already.
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }
}

/// Why the reader refused `table`: the first key whose value does not fit, else the required
/// key that is left out.
///
/// `raw` is the reader's own sentence: the owner's text does not hold it, but the problem's
/// machine form (the Worker's log) does.
fn unreadable(table: &serde_json::Value, raw: &str) -> Problem {
    let Some(table) = table.as_object() else {
        return Problem::new(ProblemKind::ServerNotTable, &[("raw", raw)]);
    };
    // Each key on its own, in a table that is otherwise sound.
    let refused = |key: &str, value: &serde_json::Value| {
        let mut one = serde_json::json!({"entry": "server/x.mjs", "api": {"min": 1, "max": 1}});
        one[key] = value.clone();
        serde_json::from_value::<ServerManifest>(one).is_err()
    };
    let key = table
        .iter()
        .find(|(k, v)| refused(k, v))
        .map(|(k, _)| k.as_str())
        .or_else(|| {
            ["entry", "api"]
                .into_iter()
                .find(|k| !table.contains_key(*k))
        });
    Problem::new(
        ProblemKind::ServerUnreadable,
        &[("key", key.unwrap_or_default()), ("raw", raw)],
    )
}

/// `p`, found in `m`, as a problem the owner is told in their language.
fn said(p: &ServerProblem, m: &ServerManifest) -> Problem {
    use ProblemKind as K;
    let new = Problem::new;
    match p {
        ServerProblem::Entry => new(K::ServerEntry, &[("entry", &m.entry)]),
        ServerProblem::ApiRange => new(
            K::ServerApiRange,
            &[
                ("min", &m.api.min.to_string()),
                ("max", &m.api.max.to_string()),
            ],
        ),
        ServerProblem::ApiUnsupported => new(
            K::ServerApiUnsupported,
            &[
                ("min", &m.api.min.to_string()),
                ("max", &m.api.max.to_string()),
                ("low", &SERVER_API_MIN.to_string()),
                ("high", &SERVER_API.to_string()),
            ],
        ),
        ServerProblem::HostsTooMany => new(
            K::HostsTooMany,
            &[
                ("count", &m.hosts.len().to_string()),
                ("max", &MAX_HOSTS.to_string()),
            ],
        ),
        ServerProblem::EventNeedsPermission(e) => new(
            K::ServerEventNeedsPermission,
            &[
                ("event", e.as_str()),
                ("permission", e.needs().map_or("", |p| p.as_str())),
            ],
        ),
        ServerProblem::UnknownKey(k) => new(K::ServerUnknownKey, &[("key", k)]),
        ServerProblem::UnknownEvent(e) => new(K::ServerUnknownEvent, &[("event", e)]),
        ServerProblem::UnknownPermission(x) => {
            new(K::ServerUnknownPermission, &[("permission", x)])
        }
        ServerProblem::EventAlwaysSent(e) => {
            new(K::ServerEventAlwaysSent, &[("event", e.as_str())])
        }
        ServerProblem::EventTwice(e) => new(K::ServerEventTwice, &[("event", e.as_str())]),
        ServerProblem::PermissionTwice(x) => {
            new(K::ServerPermissionTwice, &[("permission", x.as_str())])
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Plugin;
    use plumblog_model::plugin_server::{EventKind, ServerProblem};

    /// A plugin with one browser script and `server` as its `[server]` table (JSON).
    fn load(server: &str) -> Plugin {
        let manifest =
            format!(r#"{{"name":"demo","version":"1.0.0","js":["assets/a.js"]{server}}}"#);
        let files = [
            ("plugin.toml.json", manifest.as_str()),
            ("assets/a.js", ""),
            ("server/index.mjs", "export default {}"),
        ];
        match Plugin::load("demo", &files.as_slice(), "/p") {
            Ok(p) => p,
            Err(e) => panic!("{}", e.detail),
        }
    }

    const SOUND: &str = r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"events":["daily"],"hosts":["example.com"]}"#;

    #[test]
    fn a_sound_table_is_the_server_part() {
        let p = load(SOUND);
        let server = p.server().expect("a server part");
        assert_eq!(server.events(), [EventKind::Daily]);
        assert_eq!(server.hosts, ["example.com"]);
        assert!(p.server_fault().is_none());
    }

    #[test]
    fn unknown_events_and_keys_keep_the_part() {
        let p = load(
            r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"events":["weekly"],"later":true}"#,
        );
        let problems = p.server().expect("a server part").problems();
        assert!(problems.contains(&ServerProblem::UnknownEvent("weekly".into())));
        assert!(problems.contains(&ServerProblem::UnknownKey("later".into())));
    }

    #[test]
    fn an_unknown_permission_keeps_the_part() {
        let p = load(
            r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"permissions":["mail.send"]}"#,
        );
        let problems = p.server().expect("a server part").problems();
        assert!(problems.contains(&ServerProblem::UnknownPermission("mail.send".into())));
        assert!(p.server_fault().is_none());
    }

    /// Unreadable tables and bad hosts: `server_fault` is the only thing that says why.
    #[test]
    fn a_fault_stops_the_server_part_only() {
        for (bad, readable) in [
            (r#","server":{"api":{"min":1,"max":1}}"#, false),
            (
                r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"plan":"team"}"#,
                false,
            ),
            (r#","server":"yes""#, false),
            (
                r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"hosts":["https://x.com"]}"#,
                true,
            ),
        ] {
            let p = load(bad);
            assert!(p.server().is_none(), "{bad}");
            assert!(p.server_fault().is_some(), "{bad}");
            assert_eq!(p.declared_server().is_some(), readable, "{bad}");
            assert_eq!(p.name(), "demo");
        }
    }

    /// A readable table with a fatal problem: its own `problems()` says why.
    #[test]
    fn a_fatal_problem_stops_the_server_part_only() {
        for (bad, problem) in [
            (
                r#","server":{"entry":"../x.mjs","api":{"min":1,"max":1}}"#,
                ServerProblem::Entry,
            ),
            (
                r#","server":{"entry":"server/index.mjs","api":{"min":9,"max":9}}"#,
                ServerProblem::ApiUnsupported,
            ),
            (
                r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"events":["comment.approved"]}"#,
                ServerProblem::EventNeedsPermission(EventKind::CommentApproved),
            ),
        ] {
            let p = load(bad);
            assert!(p.server().is_none(), "{bad}");
            let declared = p.declared_server().expect("readable");
            assert!(declared.problems().contains(&problem), "{bad}");
            assert_eq!(p.name(), "demo");
        }
    }

    #[test]
    fn no_table_no_part() {
        let files = [("plugin.toml.json", r#"{"name":"demo","version":"1.0.0"}"#)];
        let p = Plugin::load("demo", &files.as_slice(), "/p").expect("loads");
        assert!(p.server().is_none() && p.declared_server().is_none());
    }

    #[test]
    fn server_files_need_the_table() {
        let files = [
            ("plugin.toml.json", r#"{"name":"demo","version":"1.0.0"}"#),
            ("server/index.mjs", ""),
        ];
        assert!(Plugin::load("demo", &files.as_slice(), "/p").is_err());
    }

    #[test]
    fn an_unreadable_table_keeps_the_readers_words_in_the_log_form() {
        let p =
            load(r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"plan":"team"}"#);
        let fault = p.server_fault().expect("unreadable");
        assert_eq!(fault.arg("key"), Some("plan"));
        assert!(fault.to_string().contains("unknown variant"), "{fault}");
    }
}
