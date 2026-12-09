//! `blog media clean` against the fake Cloudflare API (real migrations in SQLite, an R2 object
//! map, D1 batches that are not atomic, as the real REST API's): the run needs no site and no
//! token, only Cloudflare. This file holds what the tests share: a set-up site, planted pictures
//! the stripper accepts, a clock the run's sleep moves, and the run itself.

use super::{GOOD, TempDir, client};
use crate::backup::{BUCKET, put_object};
use crate::fake_cf::Fake;
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, site};
use plumblog_cli::media_clean::Options;
use plumblog_cli::media_clean_run::{self, Hooks, Summary};
use plumblog_cli::migrations;
use plumblog_cli::setup::{Context, Failure, Options as SetupOptions};
use plumblog_cli::text::Text;
use plumblog_model::image_strip::{Mode, strip_with};
use serde_json::{Map, Value, json};
use std::cell::{Cell, RefCell};
use std::time::Duration;

mod failures;
mod orphans;
mod run;
mod sweep;

const NOW: i64 = 1_790_000_000_000;
const DB: &str = "db-1";

/// A set-up site with an owner `steven` (id 1) and a writer `wanda` (id 2).
fn set_up() -> (Fake, TempDir) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    setup_ok(&setup_with(
        &fake,
        &dir,
        &SetupOptions::default(),
        &migrations::bundled(),
        &Text::new("en"),
    ));
    fake.exec(
        DB,
        "INSERT INTO users (id, login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES (1, 'steven', 'steven', 'Steven', 'owner', 'pw', 1, 1), \
         (2, 'wanda', 'wanda', 'Wanda', 'writer', 'pw', 1, 1);",
    );
    (fake, dir)
}

fn tokens(fake: &Fake) -> Vec<Map<String, Value>> {
    fake.sql(DB, "SELECT * FROM api_tokens ORDER BY id")
}

// --- planted pictures ---

fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut c = kind.to_vec();
    c.extend(u32::try_from(data.len()).unwrap().to_le_bytes());
    c.extend(data);
    if data.len() % 2 == 1 {
        c.push(0);
    }
    c
}

/// A WebP the stripper accepts and rewrites (its EXIF chunk goes). The fake keeps object
/// bodies as text, so every byte is below 0x80: short chunks, ASCII data, no JPEG or PNG
/// signature (they start with a byte above 0x7f).
fn webp(tag: &str) -> String {
    assert!(tag.len() <= 16, "keep every length byte ASCII");
    let mut body = chunk(*b"VP8X", &[0x08, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    body.extend(chunk(*b"VP8L", format!("/{tag}").as_bytes()));
    body.extend(chunk(*b"EXIF", format!("owner {tag}").as_bytes()));
    let mut f = b"RIFF".to_vec();
    f.extend(u32::try_from(4 + body.len()).unwrap().to_le_bytes());
    f.extend(b"WEBP");
    f.extend(body);
    String::from_utf8(f).expect("ASCII")
}

/// The size of a planted picture once cleaned.
fn cleaned_len(body: &str) -> i64 {
    let out = strip_with("image/webp", body.as_bytes(), Mode::All).unwrap();
    i64::try_from(out.bytes.expect("the planted picture has metadata").len()).unwrap()
}

fn original_key(id: i64) -> String {
    format!("media/{id}/photo.webp")
}

fn size_key(id: i64, v: usize) -> String {
    format!("media/{id}/photo-{}.webp", 480 + v)
}

/// Item `id` as an upload before the mode left it: a row, its original and `sizes` sizes in R2.
fn plant(fake: &Fake, id: i64, sizes: usize) {
    let body = webp(&format!("o{id}"));
    put_object(fake, &original_key(id), &body, None);
    let mut vs = Vec::new();
    for v in 0..sizes {
        let b = webp(&format!("s{id}{v}"));
        put_object(fake, &size_key(id, v), &b, None);
        vs.push(
            json!({"key": size_key(id, v), "width": 480 + v, "height": 10,
                       "bytes": b.len(), "mime": "image/webp"}),
        );
    }
    fake.exec(
        DB,
        &format!(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, created_at) \
             VALUES ({id}, '{}', 'image/webp', {}, 10, 10, '{}', 1)",
            original_key(id),
            body.len(),
            Value::Array(vs)
        ),
    );
}

fn anonymity_on(fake: &Fake) {
    fake.exec(
        DB,
        "INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', 1)",
    );
}

/// Anonymity mode on and items 1..=n with `sizes` sizes each.
fn site_with(n: i64, sizes: usize) -> (Fake, TempDir) {
    let (fake, dir) = set_up();
    anonymity_on(&fake);
    for id in 1..=n {
        plant(&fake, id, sizes);
    }
    (fake, dir)
}

/// A published post whose text, revision and search row name `/media/1/photo.webp` and item 2's.
fn post_naming(fake: &Fake, markdown: &str) {
    fake.exec(
        DB,
        &format!(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
             author_id, title, markdown, html, created_at, updated_at) VALUES \
             (1, 'post', 1, 'en', 'p', 'published', 10, 1, 'P', '{markdown}', '<p>{markdown}</p>', 10, 11); \
             INSERT INTO posts_fts (rowid, title, body) VALUES (1, 'P', '{markdown}'); \
             INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (1, 'P', '{markdown}', 10);"
        ),
    );
}

// --- the run ---

/// A clock the injected sleep moves forward; every sleep is recorded.
struct Clock {
    now: Cell<i64>,
    slept: RefCell<Vec<Duration>>,
}

impl Clock {
    fn new() -> Self {
        Self {
            now: Cell::new(NOW),
            slept: RefCell::new(Vec::new()),
        }
    }
}

/// What a test acts on between the run's steps.
struct Watch<'a> {
    read: &'a dyn Fn(),
    batch: &'a dyn Fn(&[String]),
    commit: &'a dyn Fn(),
}

fn nop() {}
fn nop_keys(_: &[String]) {}

impl Watch<'static> {
    fn none() -> Self {
        Self {
            read: &nop,
            batch: &nop_keys,
            commit: &nop,
        }
    }
}

struct Ran {
    result: Result<Summary, Failure>,
    out: String,
}

fn run_with(fake: &Fake, dir: &TempDir, clock: &Clock, yes: bool, watch: &Watch) -> Ran {
    // The backup's file is named by the second: a re-run needs a later clock.
    clock.now.set(clock.now.get() + 10_000);
    let sleep = |d: Duration| {
        clock.slept.borrow_mut().push(d);
        clock
            .now
            .set(clock.now.get() + i64::try_from(d.as_millis()).unwrap());
    };
    let now = || clock.now.get();
    let hooks = Hooks {
        after_read: watch.read,
        after_batch: watch.batch,
        after_commit: watch.commit,
        sleep: &sleep,
        now_ms: &now,
    };
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: now(),
        text: &text,
    };
    let mut buf = Vec::new();
    let opts = Options { login: None, yes };
    let result = media_clean_run::run(&mut c, None, &cx, &mut buf, &opts, &hooks);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    }
}

fn go(fake: &Fake, dir: &TempDir, clock: &Clock, yes: bool) -> Ran {
    run_with(fake, dir, clock, yes, &Watch::none())
}

fn ok(r: &Ran) -> &Summary {
    r.result
        .as_ref()
        .unwrap_or_else(|e| panic!("{:?}: {}\n{}", e.code, e.message, r.out))
}

// --- what a test reads back ---

fn media(fake: &Fake) -> Vec<Map<String, Value>> {
    fake.sql(
        DB,
        "SELECT id, r2_key, bytes, variants_json, sha256, stripped, clean_run FROM media ORDER BY id",
    )
}

/// An item's keys: its original, then its sizes.
fn keys_of(row: &Map<String, Value>) -> Vec<String> {
    let sizes: Vec<Value> = serde_json::from_str(row["variants_json"].as_str().unwrap()).unwrap();
    std::iter::once(row["r2_key"].as_str().unwrap().to_string())
        .chain(sizes.iter().map(|s| s["key"].as_str().unwrap().to_string()))
        .collect()
}

fn has_object(fake: &Fake, key: &str) -> bool {
    fake.state()
        .objects
        .contains_key(&format!("{BUCKET}/{key}"))
}

fn object_body(fake: &Fake, key: &str) -> String {
    fake.state().objects[&format!("{BUCKET}/{key}")]
        .body
        .clone()
}

/// Every object under `media-clean/`.
fn clean_objects(fake: &Fake) -> Vec<String> {
    let prefix = format!("{BUCKET}/media-clean/");
    let mut keys: Vec<String> = fake
        .state()
        .objects
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .map(|k| k[BUCKET.len() + 1..].to_string())
        .collect();
    keys.sort();
    keys
}

fn trash_keys(fake: &Fake) -> Vec<String> {
    fake.sql(DB, "SELECT key FROM media_trash ORDER BY key")
        .iter()
        .map(|r| r["key"].as_str().unwrap().to_string())
        .collect()
}

/// The `system_log` rows the clean's commits wrote.
fn commit_logs(fake: &Fake) -> Vec<Map<String, Value>> {
    fake.sql(
        DB,
        "SELECT request_id, kind, actor_id, detail FROM system_log \
         WHERE request_id LIKE 'cli-media-clean-%' ORDER BY rowid",
    )
}

/// R2 writes the run has made.
fn puts(fake: &Fake) -> usize {
    fake.requests()
        .iter()
        .filter(|r| r.method == "PUT" && r.path.contains("/objects/"))
        .count()
}

fn post_markdown(fake: &Fake) -> String {
    fake.sql(DB, "SELECT markdown FROM posts WHERE id = 1")[0]["markdown"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The upload cap the run reads (a number of bytes a day).
fn set_cap(fake: &Fake, bytes: i64) {
    fake.exec(
        DB,
        &format!(
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('upload_daily_bytes', '{bytes}', 1)"
        ),
    );
}
