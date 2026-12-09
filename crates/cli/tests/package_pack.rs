//! `blog theme pack | keygen | verify` end to end on the bundled theme
//! (docs/decisions/2026-12-08-package-zip.md).

use plumblog_cli::package;
use std::path::PathBuf;

/// A scratch folder, removed after the test.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("plumblog-pack-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The bundled theme, packed and signed with a fresh key, reads back with every file and the
/// key that signed it; the same folder packed unsigned reads as unsigned; a second keygen in
/// the same folder never overwrites the key.
#[test]
fn pack_keygen_verify_round_trip() {
    use plumblog_cli::package::pack::{
        KeygenArgs, PackArgs, VerifyArgs, keygen_to, pack_to, verify_to,
    };
    use plumblog_cli::text::Text;
    let text = Text::new("en");
    let tmp = Temp::new("round-trip");
    let spring = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    let mut out = Vec::new();
    keygen_to(&text, &KeygenArgs { dir: tmp.0.clone() }, &mut out).unwrap();
    let again = keygen_to(&text, &KeygenArgs { dir: tmp.0.clone() }, &mut out).unwrap_err();
    assert_eq!(again.code.as_str(), "package.key_exists");
    let key = Some(tmp.0.join("package.key"));
    let a = PackArgs {
        dir: spring.clone(),
        key,
        out: tmp.0.clone(),
    };
    let zip_path = pack_to(&text, &a, &mut out).unwrap();
    let p = package::read(&std::fs::read(&zip_path).unwrap()).unwrap();
    assert_eq!(p.id, "plumblog/spring");
    assert!(!p.files.is_empty());
    let public = std::fs::read_to_string(tmp.0.join("minisign.pub")).unwrap();
    assert_eq!(p.signer.map(|s| s.public_key), Some(public));
    verify_to(&text, &VerifyArgs { zip: zip_path }, &mut out).unwrap();
    let a = PackArgs {
        dir: spring,
        key: None,
        out: tmp.0.clone(),
    };
    let unsigned = pack_to(&text, &a, &mut out).unwrap();
    assert_eq!(
        package::read(&std::fs::read(unsigned).unwrap())
            .unwrap()
            .signer,
        None
    );
    let said = String::from_utf8(out).unwrap();
    assert!(
        said.contains("signed with key") && said.contains("unsigned"),
        "{said}"
    );
}

/// The secret is owner-only; a half pair left by a stopped run names the file to delete, and a
/// full pair is never overwritten.
#[cfg(unix)]
#[test]
fn keygen_secret_is_private_and_half_pairs_are_named() {
    use plumblog_cli::package::pack::{KeygenArgs, keygen_to};
    use std::os::unix::fs::PermissionsExt;
    let text = plumblog_cli::text::Text::new("en");
    let tmp = Temp::new("keygen");
    let a = KeygenArgs { dir: tmp.0.clone() };
    keygen_to(&text, &a, &mut Vec::new()).unwrap();
    let mode = std::fs::metadata(tmp.0.join("package.key"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let both = keygen_to(&text, &a, &mut Vec::new()).unwrap_err();
    assert!(
        both.message.contains("minisign.pub") && both.message.contains("package.key"),
        "{}",
        both.message
    );
    std::fs::remove_file(tmp.0.join("minisign.pub")).unwrap();
    let half = keygen_to(&text, &a, &mut Vec::new()).unwrap_err();
    assert_eq!(half.code.as_str(), "package.key_exists");
    assert!(
        half.message.contains("stopped halfway") && half.message.contains("Delete"),
        "{}",
        half.message
    );
}

/// A theme with more files than a package holds fails in `pack`, with the reason, and writes no
/// zip: a blog would refuse it anyway.
#[test]
fn pack_refuses_what_a_blog_would() {
    use plumblog_cli::package::pack::{PackArgs, pack_to};
    let text = plumblog_cli::text::Text::new("en");
    let tmp = Temp::new("too-many");
    let theme = tmp.0.join("spring");
    let spring = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    copy_dir(&spring, &theme);
    // Each member costs about 96 bytes of theme.json, so 500 of them cross the document limit
    // whenever the theme's own text is large. This test is about the member rule only: shrink the
    // sheets in the copy (Spring's real size has its own test below).
    shrink_css(&theme);
    for i in 0..package::MAX_MEMBERS {
        std::fs::write(theme.join(format!("assets/extra-{i}.txt")), format!("{i}")).unwrap();
    }
    let a = PackArgs {
        dir: theme,
        key: None,
        out: tmp.0.clone(),
    };
    let e = pack_to(&text, &a, &mut Vec::new()).unwrap_err();
    assert_eq!(e.code.as_str(), "package.invalid", "{}", e.message);
    assert!(e.message.contains("more than 500 files"), "{}", e.message);
    let zips = std::fs::read_dir(&tmp.0)
        .unwrap()
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|x| x == "zip"))
        .count();
    assert_eq!(zips, 0);
}

/// Shrinks every `.css` file under `dir` to a stub, so the copy's text stays small.
fn shrink_css(dir: &std::path::Path) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let path = e.path();
        if e.file_type().unwrap().is_dir() {
            shrink_css(&path);
        } else if path.extension().is_some_and(|x| x == "css") {
            // A style file needs its `{value}` slot to load.
            std::fs::write(&path, "/* {value} */").unwrap();
        }
    }
}

/// The bundled theme's `theme.json` stays under the Worker's limit, measured as `blog theme
/// check` measures it (text files as JSON plus 96 bytes per asset), and says how close it is.
#[test]
fn spring_document_stays_under_the_limit() {
    use plumblog_cli::theme::files::DirFiles;
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    let files = DirFiles::read(&dir).unwrap();
    let text = serde_json::to_string(&files.document()).unwrap().len();
    let assets = files
        .sizes
        .keys()
        .filter(|p| p.starts_with("assets/"))
        .count();
    let size = text + assets * 96;
    let max = plumblog_render::pushed::MAX_DOCUMENT;
    println!(
        "spring theme.json: {size} bytes of {max} ({} left)",
        max.saturating_sub(size)
    );
    assert!(
        size <= max,
        "spring's theme.json is {size} bytes, over the {max} limit"
    );
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// `verify` refuses a file over the cap from its size alone: the file is unreadable (mode 000),
/// so any read would fail with a read error instead of "too large".
#[cfg(unix)]
#[test]
fn verify_checks_the_size_first() {
    use plumblog_cli::package::pack::{VerifyArgs, verify_to};
    use std::os::unix::fs::PermissionsExt;
    let text = plumblog_cli::text::Text::new("en");
    let tmp = Temp::new("big");
    let zip = tmp.0.join("big.zip");
    let f = std::fs::File::create(&zip).unwrap();
    f.set_len(package::MAX_ZIP as u64 + 1).unwrap();
    std::fs::set_permissions(&zip, std::fs::Permissions::from_mode(0o000)).unwrap();
    let e = verify_to(&text, &VerifyArgs { zip }, &mut Vec::new()).unwrap_err();
    assert_eq!(e.code.as_str(), "package.invalid", "{}", e.message);
    assert!(e.message.contains("too large"), "{}", e.message);
}

/// A failed keygen removes only what it created: here `minisign.pub` is a dangling link (so it
/// "does not exist", yet cannot be created). The new `package.key` goes; the link stays.
#[cfg(unix)]
#[test]
fn keygen_cleanup_keeps_what_it_did_not_create() {
    use plumblog_cli::package::pack::{KeygenArgs, keygen_to};
    let text = plumblog_cli::text::Text::new("en");
    let tmp = Temp::new("dangling");
    let link = tmp.0.join("minisign.pub");
    std::os::unix::fs::symlink(tmp.0.join("nowhere"), &link).unwrap();
    let e = keygen_to(&text, &KeygenArgs { dir: tmp.0.clone() }, &mut Vec::new()).unwrap_err();
    assert_eq!(e.code.as_str(), "package.file_failed", "{}", e.message);
    assert!(e.message.contains("minisign.pub"), "{}", e.message);
    assert!(
        !tmp.0.join("package.key").exists(),
        "the key this run made is removed"
    );
    assert!(
        std::fs::symlink_metadata(&link).is_ok(),
        "the user's link is kept"
    );
}
