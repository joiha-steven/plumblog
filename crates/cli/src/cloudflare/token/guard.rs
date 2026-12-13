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
    ("read `.env` (use `token::read_var`)", &["join(\".env\")"]),
    (
        "name the token variable (use `token::TOKEN_VAR`)",
        &["\"CLOUDFLARE_API_TOKEN\""],
    ),
    (
        "name the account variable (use `token::ACCOUNT_VAR`)",
        &["\"CLOUDFLARE_ACCOUNT_ID\""],
    ),
    (
        "read a token from the environment (use `token::read_var`)",
        &["env::var", "TOKEN"],
    ),
    (
        "scrub a token itself (use `token::scrub`)",
        &["replace(", "expose()"],
    ),
];

/// `(file:line, what)` for each offending line; comments and the test module at the end of a
/// file do not count.
fn offences(file: &str, source: &str) -> Vec<(String, &'static str)> {
    let code = source
        .split("#[cfg(test)]\nmod tests")
        .next()
        .unwrap_or(source);
    let mut found = Vec::new();
    for (i, line) in code.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        for (what, words) in FORBIDDEN {
            if words.iter().all(|w| line.contains(w)) {
                found.push((format!("{file}:{}", i + 1), *what));
            }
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
