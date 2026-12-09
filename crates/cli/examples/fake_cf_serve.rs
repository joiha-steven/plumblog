//! The CLI tests' fake Cloudflare API (`tests/fake_cf`) as a server, for
//! `tools/worker-test/upgrade.test.mjs`: a released `blog setup` and this tree's `blog deploy`
//! run against it (`PLUMBLOG_CF_API_BASE`), and its first D1 database is the SQLite file
//! `wrangler dev` serves, so the real setup and deploy steps write the rows a Worker reads.
//!
//! `cargo run -q -p plumblog-cli --example fake_cf_serve -- <d1 file> <api token>`
//!
//! Prints the base URL on the first line, then reads commands on stdin, one per line:
//! `dump` prints one JSON line `{"secrets": {script: {name: value}}, "objects": {"<bucket>/<key>":
//! body}}` (what the site's Worker gets as secrets, and R2 objects written through the API).
//! The server ends when stdin closes.

#[path = "../tests/fake_cf/mod.rs"]
#[expect(dead_code, reason = "a server needs a part of the tests' fake only")]
mod fake_cf;

use fake_cf::{Fake, State, Token};
use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};

/// What `blog setup` and `blog deploy` need (tests/setup ALL).
const PERMISSIONS: &[&str] = &[
    "Account | D1 | Edit",
    "Account | Workers Scripts | Edit",
    "Account | Workers R2 Storage | Edit",
    "Account | Turnstile | Edit",
    "Account | Billing | Read",
    "Zone | Zone | Read",
];

fn dump(fake: &Fake) -> Value {
    let st = fake.state();
    let secrets: Map<String, Value> = st
        .scripts
        .iter()
        .map(|(name, s)| (name.clone(), json!(s.secrets)))
        .collect();
    let objects: Map<String, Value> = st
        .objects
        .iter()
        .map(|(k, o)| (k.clone(), Value::String(o.body.clone())))
        .collect();
    json!({ "secrets": secrets, "objects": objects })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, token] = args.as_slice() else {
        eprintln!("usage: fake_cf_serve <d1 file> <api token>");
        std::process::exit(2);
    };
    let mut st = State::default();
    st.accounts.push(("acc1".into(), "Golden blog".into()));
    st.tokens.insert(token.clone(), Token::user(PERMISSIONS));
    st.subdomain = Some("golden".into());
    // The zone of the fixture's custom domain (site.json `domain`), as `blog setup --domain` looks it up.
    st.zones
        .push(json!({"id": "zone-golden", "name": "example.org", "account": {"id": "acc1"}}));
    st.d1_file = Some(file.into());
    // `blog setup`'s default Worker name: the deploy's smoke check asks this script's version.
    st.site.script = "plumblog".into();
    let fake = Fake::start(st);
    let mut out = std::io::stdout();
    writeln!(out, "{}", fake.base)
        .and_then(|()| out.flush())
        .expect("stdout");
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin");
        match line.trim() {
            "dump" => writeln!(out, "{}", dump(&fake))
                .and_then(|()| out.flush())
                .expect("stdout"),
            other => eprintln!("fake_cf_serve: unknown command {other:?}"),
        }
    }
}
