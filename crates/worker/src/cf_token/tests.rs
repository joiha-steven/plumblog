use super::*;
use std::path::Path;

/// What only the token modules may say: a secret's name or its constant, a Bearer header being
/// built (`bearer`, any case) and a call to Cloudflare's token API (verify, revoke).
const NEEDLES: &[&str] = &[
    "CLOUDFLARE_TOKEN",
    "UPDATE_TOKEN",
    "STATS_READ_TOKEN",
    "TOKEN_SECRET",
    "UPDATE_SECRET",
    "STATS_SECRET",
    "bearer",
    "tokens/verify",
    "/tokens/${",
];
/// The names and constants that hold a token.
const SECRETS: &[&str] = &[
    "CLOUDFLARE_TOKEN",
    "UPDATE_TOKEN",
    "STATS_READ_TOKEN",
    "TOKEN_SECRET",
    "UPDATE_SECRET",
    "STATS_SECRET",
];
/// How a secret is read, once quotes, spaces and paths are gone. No file but a module may, an
/// allowed one included.
const READS: &[&str] = &[
    "env.", "env[", "env?.", "env?.[", "secret(", "var(", "get(", "{[",
];
/// The token modules themselves.
const MODULES: &[&str] = &[
    "src/cf_token.rs",
    "js/update-cf-token.mjs",
    "js/cf-secrets.mjs",
];
/// Who else may say one of them: file, needle, why.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "src/api/mod.rs",
        "bearer",
        "the WWW-Authenticate challenge of the blog's own MCP",
    ),
    (
        "js/update-token.mjs",
        "TOKEN_SECRET",
        "names the secrets it stores, deletes and logs",
    ),
    (
        "js/update-token.mjs",
        "STATS_SECRET",
        "asks for Analytics while stats uses the token (a stats token stored among them)",
    ),
    (
        "js/update-api.mjs",
        "TOKEN_SECRET",
        "the module's binding list",
    ),
    (
        "js/update-api.mjs",
        "UPDATE_SECRET",
        "the module's binding list",
    ),
    (
        "js/update-token-cleanup.mjs",
        "UPDATE_SECRET",
        "deletes the old updater token's secret once revoked",
    ),
    (
        "js/update-token-cleanup.mjs",
        "STATS_SECRET",
        "deletes the old stats token's secret once revoked",
    ),
    (
        "src/lazy_js.rs",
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
        "bearer",
        "reads the blog's own API token, not a Cloudflare one",
    ),
];

/// `line` without the comments that open it; empty when it is all comment.
fn code(line: &str) -> &str {
    let mut l = line.trim_start();
    if l.starts_with('*') {
        match l.split_once("*/") {
            Some((_, after)) => l = after.trim_start(),
            None if l == "*" || l.starts_with("* ") => return "",
            None => {}
        }
    }
    while let Some(rest) = l.strip_prefix("/*") {
        match rest.split_once("*/") {
            Some((_, after)) => l = after.trim_start(),
            None => return "",
        }
    }
    if l.starts_with("//") { "" } else { l }
}

fn reads_a_secret(line: &str) -> bool {
    let bare = line
        .replace(['"', '\'', '`', ' ', '&'], "")
        .replace("crate::", "")
        .replace("cf_token::", "")
        .replace("plumblog_model::", "");
    SECRETS
        .iter()
        .any(|s| READS.iter().any(|r| bare.contains(&format!("{r}{s}"))))
}

/// What a code line of `files` (path from the crate, text) says that it may not: `file: needle`
/// outside the allow-list, `file: reads a secret` anywhere but in a module.
fn violations(files: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in files {
        if MODULES.contains(&path.as_str()) {
            continue;
        }
        let lines: Vec<&str> = text.lines().map(code).collect();
        for needle in NEEDLES {
            let allowed = ALLOWED.iter().any(|(f, n, _)| f == path && n == needle);
            let said = |l: &&str| {
                if *needle == "bearer" {
                    l.to_lowercase().contains(needle)
                } else {
                    l.contains(needle)
                }
            };
            if !allowed && lines.iter().any(said) {
                found.push(format!("{path}: {needle}"));
            }
        }
        if lines.iter().any(|l| reads_a_secret(l)) {
            found.push(format!("{path}: reads a secret"));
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
            files
                .iter()
                .any(|(p, t)| p == path && t.to_lowercase().contains(&needle.to_lowercase())),
            "stale allow-list entry: {path} {needle} ({why})"
        );
    }
}

fn found(path: &str, line: &str) -> Vec<String> {
    violations(&[(path.to_owned(), format!("  {line}"))])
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
        "/* x */ const t = env.UPDATE_TOKEN;",
        " * x */ const t = env.UPDATE_TOKEN;",
        "const headers = { authorization: `Bearer ${token}` };",
        "const value = \"Bearer\" + \" \" + token;",
        "h.set(\"authorization\", &format!(\"bearer {}\", token))?;",
        "const t = env.CLOUDFLARE_TOKEN;",
        "let t = env.secret(cf_token::TOKEN_SECRET);",
        "await call(\"GET\", `${base}/user/tokens/verify`);",
        "await call(\"DELETE\", `${base}/accounts/${a}/tokens/${id}`);",
    ] {
        assert!(!found("js/new.mjs", line).is_empty(), "{line}");
    }
    for comment in [
        "// env.UPDATE_TOKEN",
        "/* env.UPDATE_TOKEN */",
        "* env.UPDATE_TOKEN",
    ] {
        assert!(found("js/new.mjs", comment).is_empty(), "{comment}");
    }
}

/// Being allowed to name a secret's constant is not being allowed to read it.
#[test]
fn an_allowed_file_may_not_read_a_secret() {
    for (path, line) in [
        ("js/update-token.mjs", "const t = c.env[TOKEN_SECRET];"),
        ("js/update-api.mjs", "const t = env?.[TOKEN_SECRET];"),
        ("js/update-api.mjs", "const { [TOKEN_SECRET]: t } = env;"),
        (
            "js/update-token-cleanup.mjs",
            "const t = c.env[UPDATE_SECRET];",
        ),
        (
            "js/update-token-cleanup.mjs",
            "const t = c.env?.[STATS_SECRET];",
        ),
        (
            "src/lazy_js.rs",
            "env.secret(crate::cf_token::UPDATE_SECRET)",
        ),
    ] {
        assert_eq!(found(path, line), [format!("{path}: reads a secret")]);
    }
    assert!(
        found(
            "js/update-token.mjs",
            "await cf.putSecret(TOKEN_SECRET, given);"
        )
        .is_empty()
    );
}

#[test]
fn the_js_twin_names_the_same_secrets() {
    let js = include_str!("../../js/cf-secrets.mjs");
    assert!(js.contains(&format!("TOKEN_SECRET = \"{TOKEN_SECRET}\"")));
    assert!(js.contains(&format!("UPDATE_SECRET = \"{UPDATE_SECRET}\"")));
    let stats = plumblog_model::STATS_READ_TOKEN;
    assert!(js.contains(&format!("STATS_SECRET = \"{stats}\"")));
}
