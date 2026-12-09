//! Theme and plugin problems (`plumblog_render::Problem`) reach the owner in the owner's
//! language: every kind has its sentence in every locale, `blog theme check` and
//! `blog plugin pack` say them in Vietnamese, and the machine code stays stable.

use plumblog_cli::package::pack::{PackArgs, pack_as};
use plumblog_cli::problem_text::key_of;
use plumblog_cli::text::Text;
use plumblog_cli::theme::check::check_theme;
use plumblog_cli::theme::files::DirFiles;
use plumblog_cli::theme::finding::Kind;
use plumblog_cli::theme::{self};
use plumblog_model::package_store::PackageKind;
use plumblog_render::ProblemKind;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A scratch folder, removed after the test.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        let p =
            std::env::temp_dir().join(format!("plumblog-problems-{tag}-{}", std::process::id()));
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

/// The `{name}` placeholders of a sentence.
fn placeholders(text: &str) -> BTreeSet<String> {
    text.split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}').map(|(n, _)| n.to_owned()))
        .collect()
}

/// Every kind has a non-empty sentence in every language file, and each translation keeps
/// exactly the placeholders of the English one (a dropped `{host}` fails here).
#[test]
fn every_problem_kind_has_a_sentence_in_every_locale() {
    let dir = repo().join("locales");
    let load =
        |path: &Path| plumblog_i18n::parse_toml(&std::fs::read_to_string(path).unwrap()).unwrap();
    let en = load(&dir.join("en.toml"));
    let mut langs = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        let strings = load(&path);
        langs += 1;
        for kind in ProblemKind::ALL {
            let key = key_of(*kind).as_str();
            let text = strings
                .get(key)
                .unwrap_or_else(|| panic!("{path:?}: {key}"));
            assert!(!text.is_empty(), "{path:?}: {key}");
            assert_eq!(
                placeholders(text),
                placeholders(&en[key]),
                "{path:?}: {key}"
            );
        }
    }
    assert_eq!(langs, 7);
}

/// A `slot()` call the theme never declared fails when a page renders: the problem is typed
/// too, so `blog theme check` says it in Vietnamese.
#[test]
fn a_render_time_slot_problem_is_said_in_vietnamese() {
    let tmp = Temp::new("slot");
    let dir = tmp.0.join("t");
    theme::new(&Text::new("en"), &dir, None).unwrap();
    let home = dir.join("templates/home.html");
    let s = std::fs::read_to_string(&home).unwrap();
    std::fs::write(&home, format!("{s}\n{{{{ slot(\"sidebar\") }}}}\n")).unwrap();
    let findings = check_theme(&DirFiles::read(&dir).unwrap());
    let f = findings
        .iter()
        .find(|f| {
            f.problem
                .as_ref()
                .is_some_and(|p| p.kind == ProblemKind::SlotNotKnown)
        })
        .unwrap_or_else(|| panic!("{findings:?}"));
    let en = f.render(&Text::new("en"));
    assert!(en.contains("slot(\"sidebar\") is not a slot"), "{en}");
    let vi = f.render(&Text::new("vi"));
    assert!(
        vi.contains("slot(\"sidebar\")") && !vi.contains("is not a slot"),
        "{vi}"
    );
}

/// A theme problem: `blog theme check` says it in Vietnamese, with the machine code kept
/// on the finding's problem.
#[test]
fn a_theme_problem_is_said_in_vietnamese() {
    let tmp = Temp::new("theme");
    let dir = tmp.0.join("t");
    theme::new(&Text::new("en"), &dir, None).unwrap();
    let toml = dir.join("theme.toml");
    let s = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, s.replace(r#""footer"]"#, r#""footer", "nope"]"#)).unwrap();
    let findings = check_theme(&DirFiles::read(&dir).unwrap());
    let f = findings
        .iter()
        .find(|f| f.kind == Kind::ThemeLoad)
        .unwrap_or_else(|| panic!("{findings:?}"));
    let p = f.problem.as_ref().unwrap();
    assert_eq!(p.kind.code(), "slot.unknown");
    let vi = f.render(&Text::new("vi"));
    let en = f.render(&Text::new("en"));
    assert!(en.contains("unknown slot \"nope\""), "{en}");
    assert!(
        vi.contains("\"nope\"") && !vi.contains("unknown slot"),
        "{vi}"
    );
}

/// A plugin problem: `blog plugin pack` refuses a plugin that needs bindings, in Vietnamese.
#[test]
fn a_plugin_problem_is_said_in_vietnamese() {
    let tmp = Temp::new("plugin");
    let dir = tmp.0.join("hello");
    copy_dir(
        &repo().join("crates/render/tests/fixtures/plugins/hello"),
        &dir,
    );
    let toml = dir.join("plugin.toml");
    let s = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(
        &toml,
        s.replace("version = ", "requires = [\"STATS\"]\nversion = "),
    )
    .unwrap();
    let args = PackArgs {
        dir,
        key: None,
        out: tmp.0.clone(),
    };
    let e = pack_as(
        &Text::new("vi"),
        PackageKind::Plugin,
        &args,
        &mut Vec::new(),
    )
    .unwrap_err();
    assert_eq!(e.code.as_str(), "package.invalid");
    assert!(e.message.contains("(STATS)"), "{}", e.message);
    assert!(!e.message.contains("needs Worker"), "{}", e.message);
}
