//! The case table: each fixture's name, zip and expected answer.

use super::raw::{
    OTHER_SECRET, Raw, TEST_SECRET, built, key, members, plain, raw, raw_zip, set, sums_of,
};
use plumblog_cli::package::comment;
use plumblog_cli::package::pack::zip;
use plumblog_release::sha256_hex;
use serde_json::{Value, json};

/// Each case: name, zip, expected `{ok: {...}}` or `{error: reason}`.
pub fn cases() -> Vec<(&'static str, Vec<u8>, Value)> {
    let (test_key, other_key) = (key(TEST_SECRET), key(OTHER_SECRET));
    let theme = built(&[]);
    let signed = members(&theme, Some(&test_key));
    let unsigned = members(&theme, None);
    let ok = |signer: Value| json!({"ok": {"id": "test/paper", "version": "1.2.0", "files": 2, "signer": signer, "kind": "theme"}});
    let err = |r: &str| json!({"error": r});
    let blob = theme.files.keys().next().unwrap().clone();
    let mut out: Vec<(&'static str, Vec<u8>, Value)> = vec![
        (
            "signed",
            zip(&theme, Some(&test_key)),
            ok(json!("747365746D756C70")),
        ),
        ("unsigned", zip(&theme, None), ok(Value::Null)),
    ];
    // Tampering: a file, the document, the sums (re-hashed, signature kept), another key.
    let mut m = signed.clone();
    set(&mut m, &blob, b"body{color:red}".to_vec());
    out.push(("tampered-file", plain(&m), err("hash")));
    let mut m = signed.clone();
    set(
        &mut m,
        "package.json",
        built(&[("name", json!("evil"))]).body,
    );
    out.push(("tampered-document", plain(&m), err("hash")));
    let mut m = signed.clone();
    set(
        &mut m,
        "package.json",
        built(&[("name", json!("evil"))]).body,
    );
    let s = sums_of(&m);
    set(&mut m, "SHA256SUMS", s);
    out.push(("tampered-sums-old-signature", plain(&m), err("signature")));
    let mut m = signed.clone();
    let sig = other_key.sign(
        &m.iter().find(|x| x.name == "SHA256SUMS").unwrap().data,
        &comment("test/paper", "1.2.0"),
    );
    set(&mut m, "SHA256SUMS.minisig", sig.into_bytes());
    out.push(("signed-by-other-key", plain(&m), err("signature")));
    for (name, id, version) in [
        ("comment-other-package", "test/other", "1.2.0"),
        ("comment-other-version", "test/paper", "1.1.0"),
    ] {
        let mut m = signed.clone();
        let sums = m
            .iter()
            .find(|x| x.name == "SHA256SUMS")
            .unwrap()
            .data
            .clone();
        set(
            &mut m,
            "SHA256SUMS.minisig",
            test_key.sign(&sums, &comment(id, version)).into_bytes(),
        );
        out.push((name, plain(&m), err("comment")));
    }
    let half: Vec<Raw> = signed
        .iter()
        .filter(|x| x.name != "SHA256SUMS.minisig")
        .cloned()
        .collect();
    out.push(("half-signed", plain(&half), err("half_signed")));
    let mut m = signed.clone();
    set(
        &mut m,
        "minisign.pub",
        b"untrusted comment: x\nnot a key\n".to_vec(),
    );
    out.push(("bad-public-key", plain(&m), err("key")));
    out.extend(kinds(&test_key));
    out.extend(hostile(&unsigned, &blob));
    out.extend(encoding(&unsigned, &signed));
    out.extend(mismatch(&unsigned));
    out
}

/// The document's `kind`: "plugin" is read as a plugin, "widget" and a non-string are refused.
fn kinds(
    test_key: &plumblog_cli::release::minisign::SecretKey,
) -> Vec<(&'static str, Vec<u8>, Value)> {
    let plugin = |signer: Value| json!({"ok": {"id": "test/paper", "version": "1.2.0", "files": 2, "signer": signer, "kind": "plugin"}});
    let with = |kind: Value| built(&[("kind", kind)]);
    vec![
        (
            "plugin",
            zip(&with(json!("plugin")), None),
            plugin(Value::Null),
        ),
        (
            "plugin-signed",
            zip(&with(json!("plugin")), Some(test_key)),
            plugin(json!("747365746D756C70")),
        ),
        (
            "kind-theme",
            zip(&with(json!("theme")), None),
            json!({"ok": {"id": "test/paper", "version": "1.2.0", "files": 2, "signer": null, "kind": "theme"}}),
        ),
        (
            "kind-widget",
            zip(&with(json!("widget")), None),
            json!({"error": "document"}),
        ),
        (
            "kind-number",
            zip(&with(json!(7)), None),
            json!({"error": "document"}),
        ),
    ]
}

/// Container and name tricks, on the unsigned package (its sums still list every member).
fn hostile(unsigned: &[Raw], blob: &str) -> Vec<(&'static str, Vec<u8>, Value)> {
    let err = |r: &str| json!({"error": r});
    let mut c = Vec::new();
    for (case, name) in [
        ("path-dotdot", "../package.json"),
        ("path-absolute", "/etc/passwd"),
        ("path-folder", "files/aaaa"),
        ("path-backslash", "a\\b"),
    ] {
        let mut m = unsigned.to_vec();
        m.push(raw(name, b"x"));
        c.push((case, plain(&m), err("name")));
    }
    let mut m = unsigned.to_vec();
    m.iter_mut().find(|x| x.name == blob).unwrap().name = blob.to_uppercase();
    c.push(("path-uppercase-hash", plain(&m), err("name")));
    let mut m = unsigned.to_vec();
    m.push(m[0].clone());
    c.push(("duplicate-member", plain(&m), err("duplicate")));
    let one = |f: &dyn Fn(&mut Raw)| {
        let mut m = unsigned.to_vec();
        f(&mut m[0]);
        plain(&m)
    };
    c.push(("zip-bomb-deflate", one(&|x| x.method = 8), err("method")));
    c.push(("encrypted", one(&|x| x.flags = 1), err("flags")));
    c.push((
        "zip64-marker",
        one(&|x| x.size = Some(0xffff_ffff)),
        err("zip64"),
    ));
    c.push((
        "size-claim-huge",
        one(&|x| x.size = Some(0x7fff_0000)),
        err("layout"),
    ));
    c.push(("crc-wrong", one(&|x| x.crc = Some(1)), err("crc")));
    let mut m = unsigned.to_vec();
    m[1].offset = Some(0);
    c.push(("overlapping-entries", plain(&m), err("layout")));
    c.push((
        "hidden-bytes",
        raw_zip(unsigned, 7, b"", b""),
        err("layout"),
    ));
    c.push((
        "archive-comment",
        raw_zip(unsigned, 0, b"hi", b""),
        err("not_zip"),
    ));
    c.push((
        "trailing-bytes",
        raw_zip(unsigned, 0, b"", b"junk"),
        err("not_zip"),
    ));
    c.push((
        "not-a-zip",
        b"plain text, not a zip at all".to_vec(),
        err("not_zip"),
    ));
    let many: Vec<Raw> = (0..501).map(|i| raw(&format!("{i:064x}"), b"")).collect();
    c.push(("too-many-members", plain(&many), err("too_many")));
    c.extend(listing(unsigned, blob));
    c
}

/// The sums and the document against the members.
fn listing(unsigned: &[Raw], blob: &str) -> Vec<(&'static str, Vec<u8>, Value)> {
    let err = |r: &str| json!({"error": r});
    let resum = |mut m: Vec<Raw>| {
        let s = sums_of(&m);
        set(&mut m, "SHA256SUMS", s);
        plain(&m)
    };
    let without = |n: &str| {
        unsigned
            .iter()
            .filter(|x| x.name != n)
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut c = vec![
        (
            "missing-sums",
            plain(&without("SHA256SUMS")),
            err("missing"),
        ),
        (
            "missing-document",
            resum(without("package.json")),
            err("missing"),
        ),
        ("listed-file-absent", plain(&without(blob)), err("unlisted")),
    ];
    let extra = raw(&sha256_hex(b"extra"), b"extra");
    let mut m = unsigned.to_vec();
    m.push(extra.clone());
    c.push(("unlisted-file", plain(&m), err("unlisted")));
    let mut m = unsigned.to_vec();
    m.push(extra);
    c.push(("unused-file", resum(m), err("asset_extra")));
    c.push((
        "asset-not-in-zip",
        resum(without(blob)),
        err("asset_missing"),
    ));
    let mut m = unsigned.to_vec();
    set(&mut m, "SHA256SUMS", b"not a sums line\n".to_vec());
    c.push(("sums-malformed", plain(&m), err("sums")));
    for (case, body) in [
        ("document-not-json", b"{".to_vec()),
        (
            "document-no-id",
            serde_json::to_vec(&json!({"version": "1.0.0", "assets": {}})).unwrap(),
        ),
    ] {
        let mut m = unsigned.to_vec();
        set(&mut m, "package.json", body);
        c.push((case, resum(m), err("document")));
    }
    let mut m = unsigned.to_vec();
    set(&mut m, "package.json", vec![b' '; 257 * 1024 + 1]);
    c.push(("document-too-large", resum(m), err("too_large")));
    c
}

fn bom(data: &[u8]) -> Vec<u8> {
    [&[0xef, 0xbb, 0xbf][..], data].concat()
}

/// `n` levels of nesting in all: the document object, then arrays under `deep`.
fn nested(n: usize) -> Vec<u8> {
    let mut doc =
        serde_json::to_vec(&json!({"id": "test/paper", "version": "1.2.0", "assets": {}})).unwrap();
    doc.pop(); // the closing brace
    let arrays = n - 1;
    doc.extend_from_slice(b",\"deep\":");
    doc.extend(std::iter::repeat_n(b'[', arrays));
    doc.extend(std::iter::repeat_n(b']', arrays));
    doc.push(b'}');
    doc
}

/// Text the readers must decode the same way: a byte order mark (a JS `TextDecoder` drops it
/// unless told not to; Rust keeps it), JSON nesting at and past `serde_json`'s limit, and a lone
/// surrogate or a number past f64 (`JSON.parse` keeps them; `serde_json` refuses them).
fn encoding(unsigned: &[Raw], signed: &[Raw]) -> Vec<(&'static str, Vec<u8>, Value)> {
    let err = |r: &str| json!({"error": r});
    let ok = json!({"ok": {"id": "test/paper", "version": "1.2.0", "files": 0, "signer": null, "kind": "theme"}});
    let resum = |mut m: Vec<Raw>| {
        let s = sums_of(&m);
        set(&mut m, "SHA256SUMS", s);
        plain(&m)
    };
    let swap = |from: &[Raw], name: &str, f: &dyn Fn(&[u8]) -> Vec<u8>| {
        let mut m = from.to_vec();
        let old = m.iter().find(|x| x.name == name).unwrap().data.clone();
        set(&mut m, name, f(&old));
        m
    };
    let empty = |doc: Vec<u8>| {
        let m: Vec<Raw> = vec![raw("package.json", &doc), raw("SHA256SUMS", b"")];
        resum(m)
    };
    vec![
        (
            "bom-document",
            resum(swap(unsigned, "package.json", &bom)),
            err("document"),
        ),
        (
            "bom-sums",
            plain(&swap(unsigned, "SHA256SUMS", &bom)),
            err("sums"),
        ),
        (
            "bom-public-key",
            plain(&swap(signed, "minisign.pub", &bom)),
            err("key"),
        ),
        (
            "bom-signature",
            plain(&swap(signed, "SHA256SUMS.minisig", &bom)),
            err("signature"),
        ),
        ("document-depth-127", empty(nested(127)), ok),
        ("document-depth-128", empty(nested(128)), err("document")),
        ("document-depth-200", empty(nested(200)), err("document")),
        (
            "dup-key-valid-values",
            empty(br#"{"id":"a/b","version":"1.2.0","assets":{},"x":1,"x":2}"#.to_vec()),
            err("document"),
        ),
        (
            "dup-key-invalid-earlier",
            empty(br#"{"id":"a/b","version":"1.2.0","assets":{},"x":"\ud800","x":1}"#.to_vec()),
            err("document"),
        ),
        (
            "dup-key-overflow-earlier",
            empty(br#"{"id":"a/b","version":"1.2.0","assets":{},"x":1e400,"x":1}"#.to_vec()),
            err("document"),
        ),
        (
            "dup-key-id",
            empty(br#"{"id":"\ud800","id":"a/b","version":"1.2.0","assets":{}}"#.to_vec()),
            err("document"),
        ),
        (
            "dup-key-deep-earlier",
            empty(deep_then_dup()),
            err("document"),
        ),
        (
            "dup-key-escaped",
            empty(br#"{"id":"a/b","version":"1.2.0","assets":{},"x":1,"\u0078":2}"#.to_vec()),
            err("document"),
        ),
        (
            "dup-key-at-depth",
            empty(br#"{"id":"a/b","version":"1.2.0","assets":{},"d":[[{"y":1,"y":2}]]}"#.to_vec()),
            err("document"),
        ),
        (
            "document-lone-surrogate",
            empty(br#"{"id":"a/b\ud800","version":"1.2.0","assets":{}}"#.to_vec()),
            err("document"),
        ),
        (
            "document-number-overflow",
            empty(br#"{"id":"a/b","version":"1.2.0","assets":{},"n":1e400}"#.to_vec()),
            err("document"),
        ),
        (
            "two-faults-name-order",
            two_faults(unsigned),
            err("unlisted"),
        ),
    ]
}

/// A changed document (a `hash` fault) first in the file and an unlisted member last, whose
/// name sorts first: both readers check members in name order, so both say `unlisted`.
fn two_faults(unsigned: &[Raw]) -> Vec<u8> {
    let mut m = unsigned.to_vec();
    set(&mut m, "package.json", b"{}".to_vec());
    let doc = m.iter().position(|x| x.name == "package.json").unwrap();
    m.swap(0, doc);
    m.push(raw(&"0".repeat(64), b"unlisted"));
    plain(&m)
}

/// A local header that disagrees with its central directory entry.
fn mismatch(unsigned: &[Raw]) -> Vec<(&'static str, Vec<u8>, Value)> {
    let one = |f: &dyn Fn(&mut Raw)| {
        let mut m = unsigned.to_vec();
        f(&mut m[0]);
        plain(&m)
    };
    let err = json!({"error": "layout"});
    vec![
        (
            "local-method-differs",
            one(&|x| x.local_method = Some(8)),
            err.clone(),
        ),
        (
            "local-name-differs",
            one(&|x| x.local_name = Some(x.name.replace('a', "b").replace('p', "q"))),
            err.clone(),
        ),
        ("local-size-differs", one(&|x| x.local_size = Some(1)), err),
    ]
}

/// An `x` nested 200 levels deep, then `x` again with a plain value: only the last one survives
/// `JSON.parse`, but the first is still past `serde_json`'s nesting limit.
fn deep_then_dup() -> Vec<u8> {
    let mut doc = br#"{"id":"a/b","version":"1.2.0","assets":{},"x":"#.to_vec();
    doc.extend(std::iter::repeat_n(b'[', 199));
    doc.extend(std::iter::repeat_n(b']', 199));
    doc.extend_from_slice(br#","x":1}"#);
    doc
}
