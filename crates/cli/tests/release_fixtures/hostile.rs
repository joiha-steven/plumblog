//! Hostile update pack indexes, `pack/<name>.json`: the valid index edited as a JSON value (each
//! edit sets, adds or removes the value at a JSON pointer), then edits only text can make.

use super::generate::Files;
use serde_json::{Value, json};

/// An edit value that removes the key or element instead.
const REMOVE: &str = "__REMOVE__";

type Edit = (&'static str, Vec<(&'static str, Value)>);

fn set(v: &mut Value, ptr: &str, val: Value) {
    let (parent, key) = ptr.rsplit_once('/').expect("pointer");
    let remove = val == json!(REMOVE);
    match v.pointer_mut(parent).expect("parent") {
        Value::Object(m) if remove => drop(m.remove(key)),
        Value::Object(m) => drop(m.insert(key.into(), val)),
        Value::Array(a) if remove => drop(a.remove(key.parse().expect("index"))),
        Value::Array(a) => a[key.parse::<usize>().expect("index")] = val,
        _ => panic!("{ptr}: not in an object or array"),
    }
}

/// Quoted placeholders and the raw text that replaces them: what a JSON value cannot hold.
fn raw() -> Vec<(String, String)> {
    let mut raw: Vec<(String, String)> = [
        ("HUGE", "18446744073709551616"),
        ("FLOAT", "1.5"),
        ("EXP", "1e2"),
        ("NEG0", "-0"),
        ("ONEF", "1.0"),
        ("LONE", "\"\\ud800\""),
        ("ESC", "\"\\u0030123456789abcdef0123456789abcdef01234567\""),
        ("CTRL", "\"a\u{1}b\""),
        ("BADESC", "\"\\x\""),
        ("BADHEX", "\"\\u12G4\""),
    ]
    .iter()
    .map(|(k, r)| (format!("\"__RAW_{k}__\""), (*r).to_string()))
    .collect();
    // n nested arrays; the index object is one level more.
    for n in [99, 126, 127, 4999] {
        raw.push((
            format!("\"__RAW_DEEP{n}__\""),
            "[".repeat(n) + &"]".repeat(n),
        ));
    }
    raw
}

fn r(name: &str) -> Value {
    json!(format!("__RAW_{name}__"))
}

/// Edits the JSON reader must refuse (or, for serde's quirks, accept).
fn shape(i: &Value) -> Vec<Edit> {
    let g = |p: &str| i.pointer(p).expect("pointer").clone();
    let blob = [g("/blob/name"), g("/blob/sha256"), g("/blob/size")];
    let f2 = |extra: Value| vec![("/format", json!(2)), ("/extra", extra)];
    vec![
        ("unknown-field", vec![("/extra", json!(1))]),
        ("unknown-nested", vec![("/blob/extra", json!(true))]),
        ("missing-field", vec![("/commit", json!(REMOVE))]),
        ("format-2", vec![("/format", json!(2))]),
        ("format-2-unknown", f2(json!({"a": [1, 2]}))),
        ("format-string", vec![("/format", json!("1"))]),
        ("format-float", vec![("/format", r("ONEF"))]),
        ("format-missing", vec![("/format", json!(REMOVE))]),
        ("seq-blob", vec![("/blob", json!(blob))]),
        ("seq-blob-short", vec![("/blob", json!(blob[..2]))]),
        (
            "seq-blob-long",
            vec![("/blob", json!([blob[0], blob[1], blob[2], 1]))],
        ),
        ("headers-null", vec![("/assets/headers", Value::Null)]),
        ("headers-missing", vec![("/assets/headers", json!(REMOVE))]),
        ("huge-number", vec![("/blob/size", r("HUGE"))]),
        (
            "u64-max-offset",
            vec![("/assets/files/0/offset", json!(u64::MAX))],
        ),
        ("negative", vec![("/assets/files/0/offset", json!(-1))]),
        ("float", vec![("/assets/files/0/offset", r("FLOAT"))]),
        ("exponent", vec![("/assets/files/0/offset", r("EXP"))]),
        ("minus-zero", vec![("/worker/modules/0/offset", r("NEG0"))]),
        ("lone-surrogate", vec![("/commit", r("LONE"))]),
        ("lone-surrogate-ignored", f2(r("LONE"))),
        ("escaped-ok", vec![("/commit", r("ESC"))]),
        ("control-char", vec![("/commit", r("CTRL"))]),
        ("deep-ignored-100", f2(r("DEEP99"))),
        ("deep-ignored-127", f2(r("DEEP126"))),
        ("deep-ignored-128", f2(r("DEEP127"))),
        ("deep-ignored-5000", f2(r("DEEP4999"))),
        ("deep-unknown", vec![("/extra", r("DEEP4999"))]),
        ("ignored-control", f2(r("CTRL"))),
        ("ignored-bad-escape", f2(r("BADESC"))),
        ("ignored-bad-hex", f2(r("BADHEX"))),
        (
            "ignored-escapes-ok",
            f2(json!("\"\\/\u{8}\u{c}\n\r\t\u{1f}")),
        ),
    ]
}

/// Edits `Index::validate` must refuse, one rule each.
fn rules(i: &Value) -> Vec<Edit> {
    let g = |p: &str| i.pointer(p).expect("pointer").clone();
    let n = |p: &str| g(p).as_u64().expect("number");
    let mut out: Vec<Edit> = vec![
        (
            "gap",
            vec![("/migrations/0/offset", json!(n("/migrations/0/offset") + 1))],
        ),
        (
            "overlap",
            vec![("/migrations/0/offset", json!(n("/migrations/0/offset") - 1))],
        ),
        ("end-long", vec![("/blob/size", json!(n("/blob/size") + 1))]),
        (
            "end-short",
            vec![("/blob/size", json!(n("/blob/size") - 1))],
        ),
        (
            "bad-hash",
            vec![(
                "/blob/sha256",
                json!(g("/blob/sha256").as_str().unwrap().to_uppercase()),
            )],
        ),
        (
            "asset-bad-hash",
            vec![("/assets/files/0/hash", json!("0".repeat(31)))],
        ),
        ("min-from-gt", vec![("/min_from", json!("0.3.0"))]),
        ("min-from-v", vec![("/min_from", json!("v0.1.2"))]),
        ("version-v", vec![("/version", json!("v0.2.0"))]),
        ("version-bad", vec![("/version", json!("0.2"))]),
        (
            "blob-name",
            vec![("/blob/name", json!("plumblog-update-v0.1.0.blob"))],
        ),
        ("commit-bad", vec![("/commit", json!("0".repeat(39)))]),
        (
            "date-bad",
            vec![("/worker/compatibility_date", json!("2026-13-01"))],
        ),
        (
            "date-shape",
            vec![("/worker/compatibility_date", json!("2026/11/01"))],
        ),
        (
            "module-ext",
            vec![("/worker/modules/1/name", json!("index.txt"))],
        ),
        (
            "module-unsafe",
            vec![("/worker/modules/1/name", json!("../index.js"))],
        ),
        (
            "module-ct",
            vec![("/worker/modules/1/content_type", json!("text/javascript"))],
        ),
        (
            "main-missing",
            vec![("/worker/main_module", json!("nope.js"))],
        ),
        (
            "main-wasm",
            vec![("/worker/main_module", json!("index_bg.wasm"))],
        ),
        ("no-wasm", vec![("/worker/modules/2", json!(REMOVE))]),
        ("modules-empty", vec![("/worker/modules", json!([]))]),
        (
            "module-order",
            vec![
                ("/worker/modules/0", g("/worker/modules/1")),
                ("/worker/modules/1", g("/worker/modules/0")),
            ],
        ),
    ];
    out.extend(entry_rules(i));
    out
}

/// Edits of migrations and assets `Index::validate` must refuse, one rule each.
fn entry_rules(i: &Value) -> Vec<Edit> {
    let g = |p: &str| i.pointer(p).expect("pointer").clone();
    let n = |p: &str| g(p).as_u64().expect("number");
    let mut out: Vec<Edit> = vec![
        ("migrations-empty", vec![("/migrations", json!([]))]),
        (
            "migration-name",
            vec![("/migrations/0/name", json!("1_init.sql"))],
        ),
        (
            "migration-dup",
            vec![("/migrations/1/name", g("/migrations/0/name"))],
        ),
        (
            "asset-order",
            vec![
                ("/assets/files/0", g("/assets/files/1")),
                ("/assets/files/1", g("/assets/files/0")),
            ],
        ),
        (
            "asset-dup",
            vec![("/assets/files/1/path", g("/assets/files/0/path"))],
        ),
        (
            "asset-length",
            vec![(
                "/assets/files/0/length",
                json!(n("/assets/files/0/length") + 4),
            )],
        ),
        (
            "asset-ct",
            vec![(
                "/assets/files/0/content_type",
                json!("text/css; charset=utf-8"),
            )],
        ),
        (
            "asset-too-large",
            vec![("/assets/files/0/size", json!(25 * 1024 * 1024 + 1))],
        ),
        (
            "module-too-large",
            vec![("/worker/modules/1/length", json!(64 * 1024 * 1024 + 1))],
        ),
        (
            "blob-too-large",
            vec![("/blob/size", json!(1024 * 1024 * 1024 + 1))],
        ),
    ];
    for (name, p) in [
        ("path-traversal", "/../a.css"),
        ("path-pct", "/%2e%2e/a.css"),
        ("path-non-ascii", "/\u{e9}.css"),
        ("path-dot-segment", "/./a.css"),
        ("path-empty-segment", "//a.css"),
        ("path-relative", "a.css"),
        ("path-backslash", "/a\\b.css"),
    ] {
        out.push((name, vec![("/assets/files/0/path", json!(p))]));
    }
    out
}

/// Byte-level variants of `text` (the index JSON) that no JSON value can express.
fn text_level(text: &str, index: &Value) -> Files {
    let mut f2 = index.clone();
    f2["format"] = json!(2);
    f2["extra"] = json!("a\u{7f}b");
    let f2 = f2.to_string();
    // DEL is the marker: it occurs nowhere else in the index.
    let ff = |t: &str| {
        t.bytes()
            .map(|b| if b == 0x7F { 0xFF } else { b })
            .collect::<Vec<u8>>()
    };
    let mut bad = text.as_bytes().to_vec();
    let at = bad
        .windows(10)
        .position(|w| w == b"\"commit\":\"")
        .expect("commit")
        + 10;
    bad[at] = 0xFF;
    let out: [(&str, Vec<u8>); 14] = [
        ("format-dup", text.replacen('{', "{\"format\":1,", 1).into()),
        (
            "dup-key",
            text.replacen(
                '{',
                "{\"commit\":\"0123456789abcdef0123456789abcdef01234567\",",
                1,
            )
            .into(),
        ),
        ("array-top", b"[1]".to_vec()),
        ("empty", Vec::new()),
        ("null", b"null".to_vec()),
        ("trailing", format!("{text}x").into()),
        ("trailing-whitespace", format!("{text}\n\r\t ").into()),
        (
            "leading-zero",
            text.replacen("\"format\":1", "\"format\":01", 1).into(),
        ),
        ("bom", [&b"\xEF\xBB\xBF"[..], text.as_bytes()].concat()),
        ("invalid-utf8", bad),
        ("ignored-invalid-utf8", ff(&f2)),
        (
            "key-invalid-utf8",
            ff(&f2
                .replace("\"extra\"", "\"e\u{7f}tra\"")
                .replace("a\u{7f}b", "ab")),
        ),
        (
            "key-lone-surrogate",
            f2.replace("\"extra\"", "\"\\ud800\"")
                .replace("a\u{7f}b", "ab")
                .into(),
        ),
        (
            "key-escaped",
            text.replacen("\"commit\"", "\"c\\u006fmmit\"", 1).into(),
        ),
    ];
    out.into_iter()
        .map(|(n, b)| (format!("pack/{n}.json"), b))
        .collect()
}

/// Every hostile index, from the valid index as a JSON value.
pub fn files(index: &Value) -> Files {
    let raw = raw();
    let mut out = Files::new();
    for (name, edits) in shape(index).into_iter().chain(rules(index)) {
        let mut v = index.clone();
        for (ptr, val) in edits {
            set(&mut v, ptr, val);
        }
        let mut text = v.to_string();
        for (k, r) in &raw {
            text = text.replace(k, r);
        }
        out.push((format!("pack/{name}.json"), text.into_bytes()));
    }
    out.extend(text_level(&index.to_string(), index));
    out
}
