//! `blog plugin check` on a server part (docs/architecture/plugin-server.md): the `[server]`
//! table, and the files of `server/`, which are all the plugin Worker gets of the plugin.

use super::files::DirFiles;
use super::finding::{Finding, Kind, Level};
use super::server_imports::{Import, imports};
use plumblog_model::plugin_server::{SERVER_DIR, ServerManifest, ServerProblem};
use plumblog_render::Plugin;

/// Everything wrong with the server part. The Worker runs a part with harmless problems and
/// drops a broken one; the author fixes all.
pub fn findings(files: &DirFiles, plugin: &Plugin) -> Vec<Finding> {
    let mut out: Vec<Finding> = plugin
        .server_problems()
        .into_iter()
        .map(|p| Finding::new(Level::Error, Kind::PluginServer, "plugin.toml", None).problem(p))
        .collect();
    for (path, source) in files.iter().filter(|(p, _)| p.starts_with(SERVER_DIR)) {
        if !module_name_ok(path) {
            let finding = Finding::new(Level::Error, Kind::PluginServerFile, path, None);
            out.push(finding.arg("file", path));
            continue;
        }
        for (line, import) in imports(source) {
            let finding =
                |kind| Finding::new(Level::Error, kind, path, Some(line)).arg("file", path);
            match import {
                Import::Path(to) if !stays_inside(path, &to) => {
                    out.push(finding(Kind::PluginServerImport).arg("path", to));
                }
                Import::Computed => out.push(finding(Kind::PluginServerImportComputed)),
                Import::Path(_) => {}
            }
        }
    }
    out
}

/// The `entry` rule of the manifest, asked about any file of `server/`.
fn module_name_ok(path: &str) -> bool {
    let table = serde_json::json!({ "entry": path, "api": { "min": 1, "max": 1 } });
    serde_json::from_value::<ServerManifest>(table)
        .is_ok_and(|m| !m.problems().contains(&ServerProblem::Entry))
}

/// Whether `spec`, imported by the module `from`, names a place under `server/`. A bare name is
/// a path too: a Worker resolves it beside the importing module. A scheme (`cloudflare:`,
/// `node:`) is the runtime's own module, not a file.
fn stays_inside(from: &str, spec: &str) -> bool {
    // Escapes would hide a `..` from this reading; no real module name needs one.
    if spec.contains(['\\', '%']) || spec.starts_with('/') {
        return false;
    }
    if spec.split('/').next().is_some_and(|s| s.contains(':')) {
        return true;
    }
    let path = spec.split(['?', '#']).next().unwrap_or_default();
    let mut at: Vec<&str> = from.split('/').collect();
    at.pop();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if at.pop().is_none() {
                    return false;
                }
            }
            name => at.push(name),
        }
    }
    at.len() > 1 && at.first() == SERVER_DIR.strip_suffix('/').as_ref()
}

#[cfg(test)]
mod tests {
    use super::{module_name_ok, stays_inside};

    #[test]
    fn module_names_follow_the_entry_rule() {
        for good in ["server/index.mjs", "server/lib/a-b_c.1.mjs"] {
            assert!(module_name_ok(good), "{good}");
        }
        for bad in [
            "server/a.js",
            "server/A.mjs",
            "server/README.md",
            "server/.mjs",
            "server/x y.mjs",
        ] {
            assert!(!module_name_ok(bad), "{bad}");
        }
    }

    #[test]
    fn imports_stay_under_server() {
        let from = "server/lib/a.mjs";
        for good in [
            "./b.mjs",
            "../index.mjs",
            "b.mjs",
            "../../server/c.mjs",
            "cloudflare:workers",
            "node:buffer",
        ] {
            assert!(stays_inside(from, good), "{good}");
        }
        for bad in [
            "../../x.mjs",
            "../../../x.mjs",
            "./../../assets/a.js",
            "b/../../../x.mjs",
            "/server/a.mjs",
            "..",
            "%2e%2e/x.mjs",
            r"\x2e\x2e/x.mjs",
        ] {
            assert!(!stays_inside(from, bad), "{bad}");
        }
    }
}
