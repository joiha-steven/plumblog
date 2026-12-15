//! `blog plugin check` on a server part (docs/architecture/plugin-server.md): the `[server]`
//! table, and the files of `server/`, which are all the plugin Worker gets of the plugin.

use super::files::DirFiles;
use super::finding::{Finding, Kind, Level};
use super::server_imports::{Import, imports};
use plumblog_model::plugin_server::{SERVER_DIR, ServerManifest, ServerProblem};
use plumblog_render::{Plugin, Problem, ProblemKind};

/// The line of `plugin.toml` to open for a `[server]` table the reader refused: the key's own,
/// else the table's. Other problems name their value in the sentence.
fn refused_line(toml: &str, problem: &Problem) -> Option<usize> {
    if !matches!(
        problem.kind,
        ProblemKind::ServerUnreadable | ProblemKind::ServerNotTable
    ) {
        return None;
    }
    let key = problem.arg("key");
    let plain = |part: &str| part.trim().trim_matches(['"', '\'']).to_string();
    let (mut header, mut table) = (Vec::new(), None);
    for (i, line) in toml.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let path: Vec<String> = if let Some(name) = line.strip_prefix('[') {
            let name = name.split(']').next().unwrap_or_default();
            header = name.split('.').map(plain).collect();
            header.clone()
        } else if let Some((name, _)) = line.split_once('=') {
            header
                .iter()
                .cloned()
                .chain(name.split('.').map(plain))
                .collect()
        } else {
            continue;
        };
        if path.first().is_some_and(|p| p == "server") {
            if path.get(1).map(String::as_str) == key && key.is_some() {
                return Some(i + 1);
            }
            if path.len() == 1 {
                table = Some(i + 1);
            }
        }
    }
    table
}

/// Everything wrong with the server part. The Worker runs a part with harmless problems and
/// drops a broken one; the author fixes all.
pub fn findings(files: &DirFiles, plugin: &Plugin) -> Vec<Finding> {
    let mut out: Vec<Finding> = plugin
        .server_problems()
        .into_iter()
        .map(|p| {
            let line = refused_line(files.text("plugin.toml"), &p);
            Finding::new(Level::Error, Kind::PluginServer, "plugin.toml", line).problem(p)
        })
        .collect();
    // `scanned`, not `iter`: a module too big for the loader still has its imports read.
    for (path, source) in files.scanned().filter(|(p, _)| p.starts_with(SERVER_DIR)) {
        if !module_name_ok(path) {
            let finding = Finding::new(Level::Error, Kind::PluginServerFile, path, None);
            out.push(finding.arg("file", path));
            continue;
        }
        for (line, import) in imports(source) {
            let finding =
                |kind| Finding::new(Level::Error, kind, path, Some(line)).arg("file", path);
            match import {
                Import::Path(to) if !resolves(files, path, &to) => {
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

/// Whether the plugin Worker will have `spec`, imported by the module `from`: one of the
/// runtime's own modules, or a module of this plugin's `server/`.
fn resolves(files: &DirFiles, from: &str, spec: &str) -> bool {
    spec.starts_with("node:")
        || spec.starts_with("cloudflare:")
        || target(from, spec).is_some_and(|to| files.sizes.contains_key(&to))
}

/// The module under `server/` that `spec` names. A bare name is a path too: a Worker resolves
/// it beside the importing module. Any other scheme fails here, as `:` is in no module name.
fn target(from: &str, spec: &str) -> Option<String> {
    // Escapes would hide a `..` from this reading; no real module name needs one.
    if spec.contains(['\\', '%']) || spec.starts_with('/') || spec.ends_with('/') {
        return None;
    }
    let mut at: Vec<&str> = from.split('/').collect();
    at.pop();
    for segment in spec.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                at.pop()?;
            }
            name => at.push(name),
        }
    }
    Some(at.join("/")).filter(|to| to.starts_with(SERVER_DIR) && module_name_ok(to))
}

#[cfg(test)]
mod tests {
    use super::{module_name_ok, target};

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
        for (spec, to) in [
            ("./b.mjs", "server/lib/b.mjs"),
            ("../index.mjs", "server/index.mjs"),
            ("b.mjs", "server/lib/b.mjs"),
            ("../../server/c.mjs", "server/c.mjs"),
        ] {
            assert_eq!(target(from, spec).as_deref(), Some(to), "{spec}");
        }
        for bad in [
            "../../x.mjs",
            "../../../x.mjs",
            "./../../assets/a.js",
            "b/../../../x.mjs",
            "/server/a.mjs",
            "..",
            "./b",
            "./b.mjs/",
            "./b.mjs?v=1",
            "%2e%2e/x.mjs",
            r"\x2e\x2e/x.mjs",
            "https://example.com/x.mjs",
            "data:text/javascript,export default 1",
        ] {
            assert_eq!(target(from, bad), None, "{bad}");
        }
    }
}
