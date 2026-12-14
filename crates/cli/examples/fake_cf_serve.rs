//! The CLI tests' fake Cloudflare API (`tests/fake_cf`) as a server, for
//! `tools/worker-test/upgrade.test.mjs`: a released `blog setup` and this tree's `blog deploy`
//! run against it (`PLUMBLOG_CF_API_BASE`), and its first D1 database is the SQLite file
//! `wrangler dev` serves, so the real setup and deploy steps write the rows a Worker reads.
//!
//! `cargo run -q -p plumblog-cli --example fake_cf_serve -- <d1 file> <api token> [other widgets]`
//!
//! Prints the base URL on the first line, then reads commands on stdin, one per line:
//! `dump` prints one JSON line `{"secrets": {script: {name: value}}, "objects": {"<bucket>/<key>":
//! hex bytes}}` (what the site's Worker gets as secrets, and R2 objects written through the API);
//! `put <bucket>/<key> <file>` stores an object with the file's bytes and `delete <bucket>/<key>`
//! removes one; `package <hash16>` makes the site's `/` answer as rendered by the installed theme
//! with that hash (`-`: the bundled theme), as a Worker that loaded it from R2 does; all print `ok`.
//! The server ends when stdin closes.

#[path = "../tests/fake_cf/mod.rs"]
#[expect(dead_code, reason = "a server needs a part of the tests' fake only")]
mod fake_cf;

use fake_cf::{Fake, Object, State, Token, Widget};
use serde_json::{Map, Value, json};
use std::fmt::Write as _;
use std::io::{BufRead, Write};

/// What `blog setup` and `blog deploy` need (tests/setup ALL).
const PERMISSIONS: &[&str] = &[
    "Account | D1 | Edit",
    "Account | Workers Scripts | Edit",
    "Account | Workers R2 Storage | Edit",
    "Account | Turnstile | Edit",
    "Account | Account Analytics | Read",
    "Zone | Zone | Read",
];

fn dump(fake: &Fake) -> Value {
    let st = fake.state();
    let secrets: Map<String, Value> = st
        .scripts
        .iter()
        .map(|(name, s)| (name.clone(), json!(s.secrets)))
        .collect();
    // Hex, so a picture's bytes survive JSON.
    let objects: Map<String, Value> = st
        .objects
        .iter()
        .map(|(k, o)| {
            let bytes = o.bytes.as_deref().unwrap_or(o.body.as_bytes());
            let hex = bytes.iter().fold(String::new(), |mut h, b| {
                let _ = write!(h, "{b:02x}");
                h
            });
            (k.clone(), Value::String(hex))
        })
        .collect();
    json!({ "secrets": secrets, "objects": objects })
}

/// `put <bucket>/<key> <file>`: an R2 object with the file's bytes, as the site's Worker wrote
/// it (the test copies the local bucket here, so `blog backup` downloads the real bytes).
fn put(fake: &Fake, rest: &str) {
    let (key, file) = rest.split_once(' ').expect("put <bucket>/<key> <file>");
    let bytes = std::fs::read(file).expect("put: read the file");
    let text = String::from_utf8(bytes.clone());
    let etag = fake_cf::md5_hex(&bytes);
    let object = match text {
        Ok(body) => Object {
            body,
            etag: Some(etag),
            bytes: None,
        },
        Err(_) => Object {
            body: String::from_utf8_lossy(&bytes).into_owned(),
            etag: Some(etag),
            bytes: Some(bytes),
        },
    };
    fake.state().objects.insert(key.to_string(), object);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (file, token, others) = match args.as_slice() {
        [file, token] => (file, token, 0),
        [file, token, n] => (file, token, n.parse().expect("other widgets: a number")),
        _ => {
            eprintln!("usage: fake_cf_serve <d1 file> <api token> [other widgets]");
            std::process::exit(2);
        }
    };
    let mut st = State::default();
    st.accounts.push(("acc1".into(), "Golden blog".into()));
    st.tokens.insert(token.clone(), Token::user(PERMISSIONS));
    st.subdomain = Some("golden".into());
    // The zone of the fixture's custom domain (site.json `domain`), as `blog setup --domain` looks it up.
    st.zones
        .push(json!({"id": "zone-golden", "name": "example.org", "account": {"id": "acc1"}}));
    st.d1_file = Some(file.into());
    // Widgets of other sites on the account: the site's own widget then gets another site key
    // than a fake started without them (a restore test tells the two sites' keys apart).
    for i in 0..others {
        st.widgets.push(Widget {
            sitekey: format!("0x4AAAAAAAother{i}"),
            secret: format!("0x4AAAAAAAother{i}SECRET"),
            name: format!("other-{i}"),
            domains: vec!["other.example.net".into()],
            mode: "managed".into(),
        });
    }
    // `blog setup`'s default Worker name: the deploy's smoke check asks this script's version.
    st.site.script = "plumblog".into();
    let fake = Fake::start(st);
    let mut out = std::io::stdout();
    writeln!(out, "{}", fake.base)
        .and_then(|()| out.flush())
        .expect("stdout");
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin");
        match line.trim().split_once(' ') {
            None if line.trim() == "dump" => writeln!(out, "{}", dump(&fake))
                .and_then(|()| out.flush())
                .expect("stdout"),
            Some(("package", hash)) => {
                fake.state().site.package = (hash != "-").then(|| hash.to_string());
                writeln!(out, "ok")
                    .and_then(|()| out.flush())
                    .expect("stdout");
            }
            Some(("delete", key)) => {
                fake.state().objects.remove(key);
                writeln!(out, "ok")
                    .and_then(|()| out.flush())
                    .expect("stdout");
            }
            Some(("put", rest)) => {
                put(&fake, rest);
                writeln!(out, "ok")
                    .and_then(|()| out.flush())
                    .expect("stdout");
            }
            _ => eprintln!("fake_cf_serve: unknown command {line:?}"),
        }
    }
}
