use super::*;
use std::path::Path;

/// What only the two token modules may say: a secret's name or its constant (however it is
/// read: `env.X`, `env["X"]`, destructuring, `env.secret(..)`), a Bearer header being built, and
/// the probe for a token that can make tokens.
const NEEDLES: &[&str] = &[
    "UPDATE_TOKEN",
    "STATS_READ_TOKEN",
    "TOKEN_SECRET",
    "UPDATE_SECRET",
    "STATS_SECRET",
    "Bearer ",
    "tokens/permission_groups",
];
/// The token modules themselves.
const MODULES: &[&str] = &["src/cf_token.rs", "js/update-cf-token.mjs"];
/// Who else may say one of them: file, needle, why.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "js/update-token.mjs",
        "TOKEN_SECRET",
        "names the secret it stores, deletes and logs",
    ),
    (
        "js/update-api.mjs",
        "TOKEN_SECRET",
        "the module's binding list",
    ),
    (
        "src/lazy_js.rs",
        "UPDATE_SECRET",
        "the module's binding list",
    ),
    (
        "src/api/principal.rs",
        "Bearer ",
        "reads the blog's own API token, not a Cloudflare one",
    ),
];

/// Every `file: needle` found in a code line of `files` (path from the crate, text) that neither
/// is a token module nor is allowed to.
fn violations(files: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in files {
        if MODULES.contains(&path.as_str()) {
            continue;
        }
        let code: Vec<&str> = text
            .lines()
            .map(str::trim_start)
            .filter(|l| !["//", "/*", "*"].iter().any(|c| l.starts_with(c)))
            .collect();
        for needle in NEEDLES {
            let allowed = ALLOWED.iter().any(|(f, n, _)| f == path && n == needle);
            if !allowed && code.iter().any(|l| l.contains(needle)) {
                found.push(format!("{path}: {needle}"));
            }
        }
    }
    found
}

/// The shipped sources: tests may name what they like.
fn sources(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if name.ends_with("tests.rs") || name.ends_with("/tests") {
            continue;
        }
        if path.is_dir() {
            sources(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "rs" || e == "mjs") {
            out.push((name, std::fs::read_to_string(&path).unwrap()));
        }
    }
}

/// A token is handled through this module or its JS twin, never beside them.
#[test]
fn no_other_file_handles_a_token() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(root, &root.join("src"), &mut files);
    sources(root, &root.join("js"), &mut files);
    assert!(files.len() > 50, "{} files", files.len());
    assert_eq!(violations(&files), Vec::<String>::new());
    for (path, needle, why) in ALLOWED {
        assert!(
            files.iter().any(|(p, t)| p == path && t.contains(needle)),
            "stale allow-list entry: {path} {needle} ({why})"
        );
    }
}

#[test]
fn every_spelling_of_a_bypass_is_caught() {
    for line in [
        "const stats = m < 90 && env.STATS_READ_TOKEN;",
        "const t = env.UPDATE_TOKEN;",
        "const t = env[\"UPDATE_TOKEN\"];",
        "const t = env[TOKEN_SECRET];",
        "const t = env[STATS_SECRET];",
        "const { UPDATE_TOKEN: t } = env;",
        "let t = env.secret(\"STATS_READ_TOKEN\");",
        "let t = env.secret(cf_token::UPDATE_SECRET);",
        "let t = env.var(plumblog_model::STATS_READ_TOKEN);",
        "const headers = { authorization: `Bearer ${token}` };",
        "h.set(\"authorization\", &format!(\"Bearer {}\", token))?;",
        "await call(\"GET\", `${base}/user/tokens/permission_groups`);",
    ] {
        let file = [("js/new.mjs".to_owned(), format!("  {line}"))];
        assert_eq!(violations(&file).len(), 1, "{line}");
    }
    let comment = [("js/new.mjs".to_owned(), "// env.UPDATE_TOKEN".to_owned())];
    assert!(violations(&comment).is_empty());
}

#[test]
fn the_js_twin_names_the_same_secrets() {
    let js = include_str!("../../js/update-cf-token.mjs");
    assert!(js.contains(&format!("TOKEN_SECRET = \"{UPDATE_SECRET}\"")));
    let stats = plumblog_model::STATS_READ_TOKEN;
    assert!(js.contains(&format!("STATS_SECRET = \"{stats}\"")));
}
