use super::*;

fn parts() -> Parts {
    let s = |x: &str| x.to_string();
    Parts {
        version: s("0.2.0"),
        commit: "a".repeat(40),
        compatibility_date: s("2026-11-01"),
        main_module: s("index.js"),
        // Out of order on purpose: build sorts.
        modules: vec![
            (s("index_bg.wasm"), s(WASM_MODULE), b"\0asm wasm".to_vec()),
            (s("index.js"), s(JS_MODULE), b"export default {}".to_vec()),
        ],
        migrations: vec![
            (s("0002_more.sql"), b"SELECT 2;".to_vec()),
            (s("0001_init.sql"), b"SELECT 1;".to_vec()),
        ],
        headers: Some(s("/*\n  X-Frame-Options: DENY\n")),
        assets: vec![
            (s("/b.js"), s("application/javascript"), b"x".to_vec()),
            (s("/a/empty.css"), s("text/css"), Vec::new()),
            (s("/a-b.css"), s("text/css"), b"body{}".to_vec()),
        ],
    }
}

fn good() -> (Index, Vec<u8>) {
    let (i, b) = build(parts());
    i.validate().unwrap();
    (i, b)
}

fn problem(i: &Index) -> (String, Problem) {
    let e = i.validate().unwrap_err();
    (e.at, e.problem)
}

#[test]
fn asset_hash_is_32_hex_of_sha256_of_base64_and_extension() {
    // sha256("YWJjcss"): base64 of "abc", then the extension.
    assert_eq!(
        asset_hash(b"abc", "/x.css"),
        "5e7a4fdea34797cbeffd3f18dfe70d37"
    );
    assert_ne!(asset_hash(b"abc", "/x.css"), asset_hash(b"abc", "/x.js"));
    assert_eq!(
        asset_hash(b"abc", "/x.css"),
        asset_hash(b"abc", "/other/y.css")
    );
    assert_ne!(asset_hash(b"", "/a.css"), asset_hash(b"", "/b.js"));
    assert_eq!(
        asset_hash(b"abc", "/x.css"),
        asset_hash_base64(b"YWJj", "/x.css")
    );
}

#[test]
fn a_built_pack_validates_round_trips_and_is_deterministic() {
    let (i, blob) = good();
    assert_eq!(i.blob.name, "plumblog-update-v0.2.0.blob");
    assert_eq!(i.min_from, MIN_FROM);
    assert_eq!(i.version(), Version(0, 2, 0));
    let names: Vec<_> = i.worker.modules.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["index.js", "index_bg.wasm"]);
    let paths: Vec<_> = i.assets.files.iter().map(|f| f.path.as_str()).collect();
    // Byte order, not folder walk order: '-' sorts before '/'.
    assert_eq!(paths, ["/a-b.css", "/a/empty.css", "/b.js"]);
    assert_eq!(
        Index::part(&blob, i.migrations[0].offset, i.migrations[0].length),
        b"SELECT 1;"
    );
    let a = &i.assets.files[0];
    assert_eq!(Index::part(&blob, a.offset, a.length), b"Ym9keXt9");
    assert_eq!(a.hash, asset_hash(b"body{}", "/a-b.css"));
    i.verify_blob(&blob).unwrap();
    assert_eq!(Index::parse(&i.to_bytes()).unwrap(), i);
    let mut shuffled = parts();
    shuffled.assets.reverse();
    shuffled.modules.reverse();
    let (j, blob2) = build(shuffled);
    assert_eq!(j.to_bytes(), i.to_bytes());
    assert_eq!(blob2, blob);
    let text = String::from_utf8(i.to_bytes()).unwrap();
    assert!(text.starts_with("{\"format\":1,\"version\":\"0.2.0\",\"commit\":"));
    assert!(text.contains("\"headers\":\"/*\\n  X-Frame-Options: DENY\\n\""));
}

#[test]
fn a_release_older_than_the_updater_is_its_own_min_from() {
    let mut p = parts();
    p.version = "0.1.1".into();
    let (i, _) = build(p);
    assert_eq!(i.min_from, "0.1.1");
    i.validate().unwrap();
}

#[test]
fn header_fields_are_checked() {
    let (i, _) = good();
    let with = |f: &dyn Fn(&mut Index)| {
        let mut j = i.clone();
        f(&mut j);
        problem(&j)
    };
    let p = |at: &str, pr: Problem| (at.to_string(), pr);
    assert_eq!(with(&|j| j.format = 2), p("format", Problem::Format(2)));
    assert_eq!(
        with(&|j| j.version = "v0.2.0".into()),
        p("version", Problem::Version)
    );
    assert_eq!(
        with(&|j| j.version = "0.2".into()),
        p("version", Problem::Version)
    );
    assert_eq!(
        with(&|j| j.min_from = "x".into()),
        p("min_from", Problem::Version)
    );
    assert_eq!(
        with(&|j| j.min_from = "0.2.1".into()),
        p("min_from", Problem::MinFrom)
    );
    assert_eq!(
        with(&|j| j.commit = "A".repeat(40)),
        p("commit", Problem::Commit)
    );
    assert_eq!(
        with(&|j| j.commit = "a".repeat(39)),
        p("commit", Problem::Commit)
    );
    assert_eq!(
        with(&|j| j.blob.name = "plumblog-update-v0.1.0.blob".into()),
        p("blob", Problem::BlobName)
    );
    assert_eq!(
        with(&|j| j.blob.sha256 = "A".repeat(64)),
        p("blob", Problem::Hash)
    );
    assert_eq!(
        with(&|j| j.blob.size = MAX_BLOB_BYTES + 1),
        p("blob", Problem::TooLarge)
    );
    for bad in [
        "2026-13-01",
        "2026-1-01",
        "2026-01-00",
        "26-01-01xx",
        "2026/01/01",
    ] {
        assert_eq!(
            with(&|j| j.worker.compatibility_date = bad.into()),
            p("worker", Problem::Date),
            "{bad}"
        );
    }
}

#[test]
fn modules_are_checked() {
    let (i, _) = good();
    let with = |f: &dyn Fn(&mut Worker)| {
        let mut j = i.clone();
        f(&mut j.worker);
        problem(&j)
    };
    let p = |at: &str, pr: Problem| (at.to_string(), pr);
    assert_eq!(
        with(&|w| w.modules[0].name = "../index.js".into()),
        p("module ../index.js", Problem::Name)
    );
    assert_eq!(
        with(&|w| w.modules[0].name = "index.txt".into()),
        p("module index.txt", Problem::Name)
    );
    assert_eq!(
        with(&|w| w.modules[1].content_type = JS_MODULE.into()),
        p("module index_bg.wasm", Problem::ContentType)
    );
    assert_eq!(
        with(&|w| w.modules[1].length = MAX_MODULE_BYTES + 1),
        p("module index_bg.wasm", Problem::TooLarge)
    );
    assert_eq!(
        with(&|w| w.main_module = "main.js".into()),
        p("module main.js", Problem::MainModule)
    );
    assert_eq!(
        with(&|w| w.main_module = "index_bg.wasm".into()),
        p("module index_bg.wasm", Problem::MainModule)
    );
    assert_eq!(
        with(&|w| {
            w.modules.truncate(1);
        }),
        p("worker", Problem::NoWasm)
    );
    assert_eq!(with(&|w| w.modules.clear()), p("worker", Problem::Empty));
    assert_eq!(
        with(&|w| w.modules.swap(0, 1)),
        p("module index.js", Problem::Order)
    );
    assert_eq!(
        with(&|w| w.modules[1].name = "index.js".into()),
        p("module index.js", Problem::ContentType)
    );
    assert_eq!(
        with(&|w| {
            w.modules[1].name = "index.js".into();
            w.modules[1].content_type = JS_MODULE.into();
        }),
        p("module index.js", Problem::Duplicate)
    );
}

#[test]
fn migrations_are_checked() {
    let (i, _) = good();
    let with = |f: &dyn Fn(&mut Vec<Migration>)| {
        let mut j = i.clone();
        f(&mut j.migrations);
        problem(&j)
    };
    for bad in [
        "1_init.sql",
        "0001-init.sql",
        "0001_init.SQL",
        "0001_.sql",
        "0001_a/b.sql",
        "0001_Init.sql",
    ] {
        assert_eq!(
            with(&|m| m[0].name = bad.into()),
            (format!("migration {bad}"), Problem::Name)
        );
    }
    assert_eq!(
        with(&|m| m[0].length = MAX_MIGRATION_BYTES + 1),
        ("migration 0001_init.sql".into(), Problem::TooLarge)
    );
    assert_eq!(with(&|m| m.clear()), ("migrations".into(), Problem::Empty));
    assert_eq!(
        with(&|m| m[1].name = "0001_init.sql".into()),
        ("migration 0001_init.sql".into(), Problem::Duplicate)
    );
    assert_eq!(
        with(&|m| m.swap(0, 1)),
        ("migration 0001_init.sql".into(), Problem::Order)
    );
}

#[test]
fn assets_are_checked() {
    let (i, _) = good();
    let with = |f: &dyn Fn(&mut Assets)| {
        let mut j = i.clone();
        f(&mut j.assets);
        problem(&j)
    };
    for bad in [
        "x.css",
        "/a/../b.css",
        "/a//b.css",
        "/./a.css",
        "/a\\b.css",
        "/a\nb.css",
        "/%2e%2e/x.css",
        "/a b.css",
        "/a?b.css",
        "/a#b.css",
        "/caf\u{e9}.css",
        "/",
        "/a/",
    ] {
        assert_eq!(
            with(&|a| a.files[0].path = bad.into()),
            (format!("asset {bad}"), Problem::Name),
            "{bad:?}"
        );
    }
    let at = "asset /a-b.css".to_string();
    assert_eq!(
        with(&|a| a.files[0].hash = "A".repeat(32)),
        (at.clone(), Problem::Hash)
    );
    assert_eq!(
        with(&|a| a.files[0].hash = "a".repeat(64)),
        (at.clone(), Problem::Hash)
    );
    assert_eq!(
        with(&|a| a.files[0].content_type = "text css".into()),
        (at.clone(), Problem::ContentType)
    );
    assert_eq!(
        with(&|a| a.files[0].size = MAX_ASSET_BYTES + 1),
        (at.clone(), Problem::TooLarge)
    );
    assert_eq!(
        with(&|a| a.files[0].size += 1),
        (at.clone(), Problem::Length)
    );
    assert_eq!(
        with(&|a| a.headers = Some("x".repeat(MAX_HEADERS_BYTES + 1))),
        ("assets.headers".into(), Problem::TooLarge)
    );
    assert_eq!(
        with(&|a| a.files[1].path = "/a-b.css".into()),
        (at.clone(), Problem::Duplicate)
    );
    assert_eq!(
        with(&|a| a.files.swap(0, 2)),
        ("asset /a/empty.css".into(), Problem::Order)
    );
}

#[test]
fn entries_must_tile_the_blob() {
    let (i, _) = good();
    let with = |f: &dyn Fn(&mut Index)| {
        let mut j = i.clone();
        f(&mut j);
        problem(&j)
    };
    // A gap before the wasm module, then an overlap with index.js.
    assert_eq!(
        with(&|j| j.worker.modules[1].offset += 1),
        ("module index_bg.wasm".into(), Problem::Gap)
    );
    assert_eq!(
        with(&|j| j.worker.modules[1].offset -= 1),
        ("module index_bg.wasm".into(), Problem::Overlap)
    );
    assert_eq!(
        with(&|j| j.worker.modules[0].offset = 1),
        ("module index.js".into(), Problem::Gap)
    );
    assert_eq!(
        with(&|j| j.migrations[0].length += 1),
        ("migration 0002_more.sql".into(), Problem::Overlap)
    );
    // The blob is longer than the entries, or shorter than the last one.
    assert_eq!(with(&|j| j.blob.size += 1), ("blob".into(), Problem::End));
    assert_eq!(
        with(&|j| j.blob.size -= 1),
        ("asset /b.js".into(), Problem::End)
    );
    assert_eq!(
        with(&|j| j.worker.modules[0].length = u64::MAX),
        ("module index.js".into(), Problem::TooLarge)
    );
}

#[test]
fn the_blob_must_match_the_index() {
    let (index, blob) = good();
    let mut flipped = blob.clone();
    flipped[3] ^= 1;
    assert_eq!(
        index.verify_blob(&flipped).unwrap_err().problem,
        Problem::BlobDiffers
    );
    assert_eq!(
        index.verify_blob(&blob[1..]).unwrap_err().problem,
        Problem::BlobDiffers
    );
    // A consistent index over a changed asset: the recomputed asset hash catches it.
    let mut changed_index = index.clone();
    let mut changed = blob.clone();
    let first = &changed_index.assets.files[0];
    let at = usize::try_from(first.offset).unwrap();
    changed[at..at + 8].copy_from_slice(b"Ym9keXx9");
    changed_index.blob.sha256 = sha256_hex(&changed);
    assert_eq!(
        changed_index.verify_blob(&changed).unwrap_err(),
        PackError {
            at: "asset /a-b.css".into(),
            problem: Problem::HashDiffers
        }
    );
    // Non-canonical base64 of the right length is refused even with a matching hash.
    let mut odd_index = index.clone();
    let mut odd = blob.clone();
    let last = odd_index
        .assets
        .files
        .iter_mut()
        .find(|f| f.path == "/b.js")
        .unwrap();
    let at = usize::try_from(last.offset).unwrap();
    // "eR==": the right length, but non-zero trailing bits.
    odd[at..at + 4].copy_from_slice(b"eR==");
    last.hash = asset_hash_base64(&odd[at..at + 4], "/b.js");
    odd_index.blob.sha256 = sha256_hex(&odd);
    assert_eq!(
        odd_index.verify_blob(&odd).unwrap_err().problem,
        Problem::HashDiffers
    );
}

#[test]
fn index_files_are_bounded_and_strict() {
    let (i, _) = good();
    let p = |b: &[u8]| Index::parse(b).unwrap_err().problem;
    assert_eq!(p(&vec![b' '; MAX_INDEX_BYTES + 1]), Problem::TooLarge);
    assert!(matches!(p(b"{"), Problem::Json(_)));
    assert_eq!(p(br#"{"format":2,"anything":true}"#), Problem::Format(2));
    let mut v: serde_json::Value = serde_json::from_slice(&i.to_bytes()).unwrap();
    v["extra"] = true.into();
    assert!(matches!(
        p(&serde_json::to_vec(&v).unwrap()),
        Problem::Json(_)
    ));
    v.as_object_mut().unwrap().remove("extra");
    v["assets"]["files"][0]["size"] = (-1).into();
    assert!(matches!(
        p(&serde_json::to_vec(&v).unwrap()),
        Problem::Json(_)
    ));
}
