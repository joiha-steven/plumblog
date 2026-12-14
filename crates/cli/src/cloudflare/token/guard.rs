//! Fails when code outside `cloudflare/token/` starts handling a Cloudflare token by itself.

use std::path::Path;

/// What only this module may do, and the words that give it away in a line of code.
const FORBIDDEN: &[(&str, &[&str])] = &[
    (
        "load credentials itself (use `token::connect`)",
        &["Credentials::"],
    ),
    (
        "build a client on a token (use `token::connect`)",
        &["Client::from_env"],
    ),
    ("read `.env` (use `token::read_var`)", &["parse_dotenv"]),
    ("open `.env` (use `token::read_var`)", &["\".env\""]),
    ("open `.env` (use `token::read_var`)", &["/.env\""]),
    ("open `.env` (use `token::read_var`)", &["DOTENV"]),
    (
        "name the token variable (use `token::TOKEN_VAR`)",
        &["\"CLOUDFLARE_API_TOKEN\""],
    ),
    (
        "name the account variable (use `token::ACCOUNT_VAR`)",
        &["\"CLOUDFLARE_ACCOUNT_ID\""],
    ),
    (
        "scrub a token itself (use `token::scrub`)",
        &["replace(", "expose()"],
    ),
];

/// Every environment read outside this module: `(file, argument)`. `k` is a file's own getter
/// for settings, or the one it hands to `stats::read_token`. A new read is added here by name.
/// Listing `k` lets that file read any variable through its getter: this is a coarse net that
/// catches a new read by accident, not one written to get around it.
const ENV_READS: &[(&str, &str)] = &[
    ("backup_cmd.rs", "plumblog_cli::restore::KEY_ENV"),
    ("bin/blog-release.rs", "SECRET_ENV"),
    ("bin/blog-release.rs", "k"),
    ("cloudflare/client.rs", "BASE_ENV"),
    ("cmd_route.rs", "restore::KEY_ENV"),
    ("cmd_run.rs", "deploy::SMOKE_BASE_ENV"),
    ("cmd_run.rs", "k"),
    ("deploy_button.rs", "\"PLUMBLOG_BLESS_FIXTURES\""),
    ("lock.rs", "\"COMPUTERNAME\""),
    ("lock.rs", "HOLD_ENV"),
    ("main.rs", "k"),
    ("release/fetch.rs", "BASE_ENV"),
    ("release/mod.rs", "k"),
    ("setup_cli.rs", "site_api::BASE_ENV"),
    ("theme/install.rs", "k"),
];

/// Leaves `.env` out of theme and plugin packages; it never opens it.
const NAMES_DOTENV: &str = "theme/secrets.rs";

const ENV_READ: &str = "read the environment (use `token::read_var`, or list it in `ENV_READS`)";

/// Whether the text after `env::var` is a call on a listed argument.
fn listed(file: &str, after: &str) -> bool {
    let call = after.strip_prefix("_os").unwrap_or(after);
    let Some(arg) = call.strip_prefix('(').and_then(|c| c.split_once(')')) else {
        return false;
    };
    ENV_READS.contains(&(file, arg.0.trim()))
}

/// The names `code` binds to an exposed secret.
fn exposed(code: &str) -> Vec<&str> {
    code.lines()
        .filter(|line| line.contains(".expose()"))
        .filter_map(|line| line.trim_start().strip_prefix("let "))
        .filter_map(|rest| {
            let rest = rest.strip_prefix("mut ").unwrap_or(rest);
            rest.split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// `(file:line, what)` for each offending line; comments and the test module at the end of a
/// file do not count.
fn offences(file: &str, source: &str) -> Vec<(String, &'static str)> {
    let code = source
        .split("#[cfg(test)]\nmod tests {")
        .next()
        .unwrap_or(source);
    let secrets = exposed(code);
    let mut found = Vec::new();
    for (i, line) in code.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let at = || format!("{file}:{}", i + 1);
        for (what, words) in FORBIDDEN {
            let allowed = file == NAMES_DOTENV && what.starts_with("open `.env`");
            if !allowed && words.iter().all(|w| line.contains(w)) {
                found.push((at(), *what));
            }
        }
        let renamed = ["env::{", "env as "].iter().any(|w| line.contains(w));
        if renamed || line.split("env::var").skip(1).any(|a| !listed(file, a)) {
            found.push((at(), ENV_READ));
        }
        let replaced = |name: &&str| {
            [format!("replace({name},"), format!("replace(&{name},")]
                .iter()
                .any(|w| line.contains(w.as_str()))
        };
        if secrets.iter().any(replaced) {
            found.push((at(), "scrub a token itself (use `token::scrub`)"));
        }
    }
    found
}

fn walk(dir: &Path, root: &Path, found: &mut Vec<(String, &'static str)>, files: &mut usize) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if name == "cloudflare/token" || name.ends_with("/tests") || name.ends_with("tests.rs") {
            continue;
        }
        if path.is_dir() {
            walk(&path, root, found, files);
        } else if path.extension().is_some_and(|e| e == "rs") {
            *files += 1;
            found.extend(offences(&name, &std::fs::read_to_string(&path).unwrap()));
        }
    }
}

#[test]
fn only_this_module_handles_a_token() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (mut found, mut files) = (Vec::new(), 0);
    walk(&root, &root, &mut found, &mut files);
    assert!(files > 50, "the walk found only {files} files");
    assert!(
        found.is_empty(),
        "token handling outside cloudflare/token: {found:#?}"
    );
}

#[test]
fn each_rule_catches_its_line() {
    for line in [
        "let c = Credentials::load(dir)?;",
        "let client = Client::from_env(token)?;",
        "parse_dotenv(&text)",
        "let path = dir.join(\".env\");",
        "std::env::var(\"CLOUDFLARE_API_TOKEN\")",
        "id(\"CLOUDFLARE_ACCOUNT_ID\")",
        "let t = std::env::var(TOKEN_VAR);",
        "s.replace(token.expose(), x)",
        "let n = token::TOKEN_VAR; std::env::var(n)",
        "std::env::var_os(name)",
        "let get = std::env::var;",
        "use std::env::{var, var_os};",
        "let f = Path::new(\".env\");",
        "let f = dir.join(DOTENV);",
        "let v = t.expose();\ns.replace(v, \"[hidden]\")",
        "#[cfg(test)]\nmod tests;\nlet c = Credentials::load(dir)?;",
    ] {
        assert!(!offences("x.rs", line).is_empty(), "{line}");
    }
    assert!(
        offences(
            "x.rs",
            "// Credentials::load\n#[cfg(test)]\nmod tests {\n Credentials::x"
        )
        .is_empty()
    );
}
