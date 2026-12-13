//! `blog plugin pack | keygen | verify` end to end (docs/decisions/2026-12-08-package-zip.md,
//! 2026-12-08-plugin-package-format.md): the same zip as a theme's, with a plugin document.

use plumblog_cli::package::pack::{
    KeygenArgs, PackArgs, VerifyArgs, keygen_to, pack_as, pack_to, verify_to,
};
use plumblog_cli::text::Text;
use plumblog_model::package_store::PackageKind;
use plumblog_render::{Plugin, PushedPlugin};
use std::path::{Path, PathBuf};

/// A scratch folder, removed after the test.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("plumblog-ppack-{tag}-{}", std::process::id()));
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

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// The small `hello` fixture plugin (not a bundled name) copied into `tmp/hello`.
fn hello(tmp: &Temp) -> PathBuf {
    let dir = tmp.0.join("hello");
    copy_dir(
        &repo().join("crates/render/tests/fixtures/plugins/hello"),
        &dir,
    );
    dir
}

fn args(dir: &Path, key: Option<PathBuf>, out: &Path) -> PackArgs {
    PackArgs {
        dir: dir.to_path_buf(),
        key,
        out: out.to_path_buf(),
    }
}

fn pack_plugin(dir: &Path, key: Option<PathBuf>, out: &Path) -> Result<PathBuf, String> {
    let mut sink = Vec::new();
    pack_as(
        &Text::new("en"),
        PackageKind::Plugin,
        &args(dir, key, out),
        &mut sink,
    )
    .map_err(|f| format!("{}: {}", f.code.as_str(), f.message))
}

/// A signed plugin pack reads back as a plugin with its id and version; its document parses,
/// its hash matches, the loader takes it, README.md stays behind and the signature verifies.
#[test]
fn pack_signed_plugin_round_trips() {
    let text = Text::new("en");
    let tmp = Temp::new("round-trip");
    let dir = hello(&tmp);
    let keys = tmp.0.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    let mut out = Vec::new();
    keygen_to(&text, &KeygenArgs { dir: keys.clone() }, &mut out).unwrap();
    let zip = pack_plugin(&dir, Some(keys.join("package.key")), &tmp.0).unwrap();
    assert_eq!(zip.file_name().unwrap(), "test-author-hello-0.1.0.zip");

    let p = plumblog_cli::package::read(&std::fs::read(&zip).unwrap()).unwrap();
    assert_eq!(p.kind, PackageKind::Plugin);
    assert_eq!(
        (p.id.as_str(), p.version.as_str()),
        ("test-author/hello", "0.1.0")
    );
    let public = std::fs::read_to_string(keys.join("minisign.pub")).unwrap();
    assert_eq!(p.signer.map(|s| s.public_key), Some(public));

    let json = String::from_utf8(p.document).unwrap();
    let doc = PushedPlugin::parse(&json, "hello").unwrap();
    let sha = plumblog_release::sha256_hex(&doc.hash_input());
    assert_eq!(doc.hash, sha);
    assert!(
        doc.files.contains_key("plugin.toml.json"),
        "{:?}",
        doc.files.keys()
    );
    assert!(doc.files.keys().any(|k| k.starts_with("partials/")));
    assert!(
        doc.files
            .keys()
            .any(|k| k.starts_with("locales/") && k.ends_with(".toml.json"))
    );
    assert!(!doc.files.contains_key("README.md") && !doc.files.contains_key("plugin.toml"));
    assert!(
        doc.files.contains_key("assets/hello.css") && doc.files.contains_key("assets/hello.js")
    );
    assert_eq!(doc.assets.len(), 2, "{:?}", doc.assets);
    for sha in doc.assets.values() {
        assert!(p.files.contains_key(sha), "member for {sha}");
    }
    let plugin = Plugin::load("hello", &doc, "/plugin/hello").unwrap();
    assert_eq!(plugin.name(), "hello");

    verify_to(&text, &VerifyArgs { zip }, &mut out).unwrap();
    let said = String::from_utf8(out).unwrap();
    assert!(said.contains("plugin test-author/hello 0.1.0"), "{said}");
    assert!(said.contains("signed with key"), "{said}");
}

/// Unsigned packs are allowed and say so.
#[test]
fn pack_unsigned_plugin_says_so() {
    let tmp = Temp::new("unsigned");
    let dir = hello(&tmp);
    let zip = pack_plugin(&dir, None, &tmp.0).unwrap();
    let p = plumblog_cli::package::read(&std::fs::read(zip).unwrap()).unwrap();
    assert_eq!(p.signer, None);
}

/// A plugin that needs Worker bindings is server code: refused with the plain reason.
#[test]
fn pack_refuses_requires_and_bundled_names() {
    let tmp = Temp::new("requires");
    let dir = hello(&tmp);
    let toml = dir.join("plugin.toml");
    let s = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(
        &toml,
        s.replace("version = ", "requires = [\"STATS\"]\nversion = "),
    )
    .unwrap();
    let e = pack_plugin(&dir, None, &tmp.0).unwrap_err();
    assert!(
        e.starts_with("package.invalid") && e.contains("Worker bindings"),
        "{e}"
    );

    // The bundled stats plugin: both reasons, nothing written.
    let stats = tmp.0.join("stats");
    copy_dir(&repo().join("plugins/stats"), &stats);
    let e = pack_plugin(&stats, None, &tmp.0).unwrap_err();
    assert!(
        e.contains("Worker bindings") && e.contains("bundled plugin"),
        "{e}"
    );
    assert!(!tmp.0.join("plumblog-stats-0.1.0.zip").exists());
}

/// A host the plugin names without declaring it is refused, and named.
#[test]
fn pack_refuses_an_undeclared_host() {
    let tmp = Temp::new("host");
    let dir = hello(&tmp);
    let partial = dir.join("partials/footer.html");
    let s = std::fs::read_to_string(&partial).unwrap();
    std::fs::write(
        &partial,
        format!("{s}\n<img src=\"https://cdn.undeclared.test/x.png\" alt=\"\">"),
    )
    .unwrap();
    let e = pack_plugin(&dir, None, &tmp.0).unwrap_err();
    assert!(e.contains("cdn.undeclared.test"), "{e}");
}

/// A sound server part is packed with its module; anything wrong in `[server]` refuses the pack
/// (issue #856).
#[test]
fn pack_carries_a_server_part_and_refuses_a_bad_one() {
    let tmp = Temp::new("server");
    let dir = hello(&tmp);
    std::fs::create_dir_all(dir.join("server")).unwrap();
    std::fs::write(dir.join("server/jobs.mjs"), "export default {};\n").unwrap();
    let toml = dir.join("plugin.toml");
    let base = std::fs::read_to_string(&toml).unwrap();
    let table = "[server]\nentry = \"server/jobs.mjs\"\napi = { min = 1, max = 1 }\n";

    std::fs::write(&toml, format!("{base}\n{table}events = [\"weekly\"]\n")).unwrap();
    let e = pack_plugin(&dir, None, &tmp.0).unwrap_err();
    assert!(e.contains("unknown event \"weekly\""), "{e}");

    std::fs::write(&toml, format!("{base}\n{table}plan = \"team\"\n")).unwrap();
    let e = pack_plugin(&dir, None, &tmp.0).unwrap_err();
    assert!(e.contains("plugin.toml [server]"), "{e}");

    std::fs::write(&toml, format!("{base}\n{table}")).unwrap();
    let zip = pack_plugin(&dir, None, &tmp.0).unwrap();
    let bytes = std::fs::read(zip).unwrap();
    let name = b"server/jobs.mjs";
    assert!(bytes.windows(name.len()).any(|w| w == name));
}

/// A folder of the other kind gets the command that fits it, before anything is checked.
#[test]
fn pack_refuses_the_other_kind() {
    let text = Text::new("en");
    let tmp = Temp::new("kind");
    let plugin = hello(&tmp);
    let e = pack_to(&text, &args(&plugin, None, &tmp.0), &mut Vec::new()).unwrap_err();
    assert_eq!(e.code.as_str(), "package.invalid");
    assert!(
        e.message.contains("is a plugin, not a theme") && e.message.contains("blog plugin pack"),
        "{}",
        e.message
    );

    let theme = repo().join("themes/spring");
    let e = pack_plugin(&theme, None, &tmp.0).unwrap_err();
    assert!(
        e.contains("is a theme, not a plugin") && e.contains("blog theme pack"),
        "{e}"
    );
}
