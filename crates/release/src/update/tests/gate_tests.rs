use super::*;

fn check(
    running: Version,
    release: Version,
    sums: &Sums,
    c: &str,
    index: Option<&[u8]>,
) -> Result<Option<Index>, Refusal> {
    gate(&Gate {
        running,
        release,
        sums,
        trusted_comment: c,
        index,
    })
}

#[test]
fn a_newer_signed_release_passes_with_and_without_its_index() {
    let (index, _) = pack();
    let bytes = index.to_bytes();
    let sums = sums_for(&bytes, &index);
    let c = comment("0.2.0");
    assert_eq!(check(RUNNING, RELEASE, &sums, &c, None), Ok(None));
    assert_eq!(
        check(RUNNING, RELEASE, &sums, &c, Some(&bytes)),
        Ok(Some(index))
    );
}

/// A taken-over admin replays an older (or the same) genuinely signed release: refused before
/// anything else, whatever the pack says.
#[test]
fn older_and_same_releases_are_refused_even_when_validly_signed() {
    let (index, _) = pack_of("0.1.2", Some("0.1.0"));
    let bytes = index.to_bytes();
    let sums = sums_for(&bytes, &index);
    let c = comment("0.1.2");
    let older = check(Version(0, 2, 0), Version(0, 1, 2), &sums, &c, Some(&bytes));
    assert_eq!(older, Err(Refusal::Older));
    let same = check(Version(0, 1, 2), Version(0, 1, 2), &sums, &c, Some(&bytes));
    assert_eq!(same, Err(Refusal::Same));
    for r in [Refusal::Older, Refusal::Same] {
        assert_eq!(r.code(), Code::OlderRelease);
    }
    assert_eq!(Refusal::Older.blocked(), Some(Blocked::Older));
    assert_eq!(Refusal::Same.blocked(), Some(Blocked::Same));
}

#[test]
fn the_trusted_comment_must_name_the_release_version() {
    let (index, _) = pack();
    let bytes = index.to_bytes();
    let sums = sums_for(&bytes, &index);
    for c in [
        comment("0.1.9"),
        "timestamp:1\tfile:SHA256SUMS".to_string(),
        format!("{}\tversion:0.2.0", comment("0.2.0")),
        comment("v0.2.0x"),
    ] {
        let r = check(RUNNING, RELEASE, &sums, &c, Some(&bytes));
        assert_eq!(r, Err(Refusal::Signature), "{c}");
        assert_eq!(Refusal::Signature.code(), Code::SignatureInvalid);
        assert_eq!(Refusal::Signature.blocked(), None);
    }
}

#[test]
fn a_release_without_a_pack_is_blocked() {
    let sums = Sums::parse(&format!("{}  plumblog-v0.2.0.tar.gz\n", "0".repeat(64))).unwrap();
    let r = check(RUNNING, RELEASE, &sums, &comment("0.2.0"), None);
    assert_eq!(r, Err(Refusal::NoPack));
    assert_eq!(Refusal::NoPack.blocked(), Some(Blocked::NoPack));
    assert_eq!(Refusal::NoPack.code(), Code::PackInvalid);
}

#[test]
fn the_index_must_hash_to_its_signed_line() {
    let (index, _) = pack();
    let bytes = index.to_bytes();
    let sums = sums_for(&bytes, &index);
    let mut other = bytes.clone();
    other.insert(0, b' ');
    let r = check(RUNNING, RELEASE, &sums, &comment("0.2.0"), Some(&other));
    assert_eq!(r, Err(Refusal::IndexHash));
    assert_eq!(Refusal::IndexHash.code(), Code::HashMismatch);
}

#[test]
fn the_blob_must_be_the_signed_one() {
    let (mut index, _) = pack();
    index.blob.sha256 = "1".repeat(64);
    let bytes = index.to_bytes();
    // SUMS lists this index, but the blob line keeps the real blob's hash.
    let (real, _) = pack();
    let sums = Sums::parse(&format!(
        "{}  {}\n{}  {}\n",
        crate::sha256_hex(&bytes),
        pack::index_name(RELEASE),
        real.blob.sha256,
        pack::blob_name(RELEASE)
    ))
    .unwrap();
    let r = check(RUNNING, RELEASE, &sums, &comment("0.2.0"), Some(&bytes));
    assert_eq!(r, Err(Refusal::BlobHash));
    assert_eq!(Refusal::BlobHash.code(), Code::HashMismatch);
}

#[test]
fn min_from_above_running_is_blocked() {
    let (index, _) = pack_of("0.2.0", Some("0.1.5"));
    let bytes = index.to_bytes();
    let sums = sums_for(&bytes, &index);
    let r = check(RUNNING, RELEASE, &sums, &comment("0.2.0"), Some(&bytes));
    assert_eq!(r, Err(Refusal::MinFrom("0.1.5".into())));
    let r = r.unwrap_err();
    assert_eq!(
        (r.code(), r.blocked()),
        (Code::MinFrom, Some(Blocked::MinFrom))
    );
    // Equal is fine.
    let ok = check(
        Version(0, 1, 5),
        RELEASE,
        &sums,
        &comment("0.2.0"),
        Some(&bytes),
    );
    assert!(ok.is_ok());
}

#[test]
fn an_unknown_format_and_a_broken_or_mislabelled_index_are_refused() {
    let (index, _) = pack();
    let v = |bytes: &[u8]| {
        let sums = sums_for(bytes, &index);
        check(RUNNING, RELEASE, &sums, &comment("0.2.0"), Some(bytes))
    };
    let mut json: serde_json::Value = serde_json::from_slice(&index.to_bytes()).unwrap();
    json["format"] = 2.into();
    let r = v(json.to_string().as_bytes()).unwrap_err();
    assert_eq!(r, Refusal::Format(2));
    assert_eq!(
        (r.code(), r.blocked()),
        (Code::PackInvalid, Some(Blocked::Format))
    );
    let r = v(b"{\"format\":1}").unwrap_err();
    assert!(matches!(r, Refusal::Pack(_)), "{r:?}");
    assert_eq!((r.code(), r.blocked()), (Code::PackInvalid, None));
    // A valid pack of another version listed under this release's name.
    let (other, _) = pack_of("0.3.0", None);
    let r = v(&other.to_bytes()).unwrap_err();
    assert_eq!(r, Refusal::Pack("index version 0.3.0".into()));
}
