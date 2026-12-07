//! The deploy smoke check with an installed theme active (issue #456): `/` must answer
//! `x-plumblog-package` with the hash D1 names; a fallback to the bundled theme is a warning,
//! another package hash rolls back.

use super::{V2, active, code, deploy, load, ok, set_up};
use plumblog_cli::migrations;
use plumblog_cli::text::Code;

const H: &str = "0123456789abcdef";

fn installed(fake: &crate::fake_cf::Fake) {
    fake.exec(
        "db-1",
        &format!("UPDATE site SET theme_package = 'steven/paper@1.0.0#{H}'"),
    );
}

#[test]
fn a_deploy_passes_while_the_installed_theme_renders() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    installed(&fake);
    fake.state().site.package = Some(H.into());
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(active(&fake), V2);
    assert_eq!(load(&dir).deploys[0].outcome, "deployed");
}

/// The site fell back to the bundled theme (a document missing in R2, or a core update that
/// leaves the package's API range): a warning, never a rollback; the deploy may be the fix.
#[test]
fn the_bundled_theme_instead_of_the_installed_one_warns_and_keeps_the_deploy() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    installed(&fake);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(active(&fake), V2);
    assert_eq!(load(&dir).deploys[0].outcome, "deployed");
    let warn = r
        .out
        .lines()
        .find(|l| l.starts_with("Warning: the installed theme"))
        .unwrap_or_else(|| panic!("no warning in:\n{}", r.out));
    assert!(
        warn.contains(&format!("steven/paper@1.0.0#{H}"))
            && warn.contains("theme.package_invalid")
            && warn.contains("blog theme use")
            && warn.contains("blog theme install"),
        "{warn}"
    );
}

#[test]
fn no_warning_while_the_installed_theme_renders() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    installed(&fake);
    fake.state().site.package = Some(H.into());
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(!r.out.contains("Warning: the installed theme"), "{}", r.out);
}

#[test]
fn another_installed_theme_or_one_d1_does_not_name_rolls_back() {
    let other = "fedcba9876543210";
    // D1 names H; the site renders another installed version.
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    installed(&fake);
    fake.state().site.package = Some(other.into());
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::SmokeFailed);
    assert_eq!(
        load(&dir).deploys[0].smoke.as_deref(),
        Some(format!("/ package {other}").as_str())
    );
    // No installed theme in D1, yet the page says one rendered: not the version's theme.
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().site.package = Some(other.into());
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::SmokeFailed);
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(
        msg.contains(other) && msg.contains("default theme"),
        "{msg}"
    );
}
