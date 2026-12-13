//! The `[server]` table of `plugin.toml` (docs/architecture/plugin-server.md), read apart from
//! the rest of the manifest: whatever is wrong with it stops the server part only, so the
//! browser part of the plugin always loads.

use super::check_hosts;
use crate::problem::Problem;
use plumblog_model::plugin_server::{ServerManifest, ServerProblem};

/// What a plugin's `[server]` table holds.
#[derive(Default)]
pub(super) struct Server {
    manifest: Option<ServerManifest>,
    /// Why a declared table cannot be used at all: unreadable, or a host that breaks the rules.
    fault: Option<Problem>,
}

impl Server {
    pub(super) fn read(table: Option<serde_json::Value>) -> Self {
        let Some(table) = table else {
            return Self::default();
        };
        match serde_json::from_value::<ServerManifest>(table) {
            Ok(m) => Self {
                fault: check_hosts(&m.hosts).err(),
                manifest: Some(m),
            },
            Err(e) => Self {
                manifest: None,
                fault: Some(Problem::detail(format!("plugin.toml [server]: {e}"))),
            },
        }
    }

    /// The part the plugin Worker may run.
    pub(super) fn usable(&self) -> Option<&ServerManifest> {
        let m = self.manifest.as_ref().filter(|_| self.fault.is_none())?;
        (!m.problems().iter().any(ServerProblem::fatal)).then_some(m)
    }

    pub(super) fn declared(&self) -> Option<&ServerManifest> {
        self.manifest.as_ref()
    }

    pub(super) fn fault(&self) -> Option<&Problem> {
        self.fault.as_ref()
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
}
