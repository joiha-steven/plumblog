//! `blog guide contract` prints exactly what the generator builds.

use plumblog_cli::text::Text;
use std::process::Command;

fn blog(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_blog"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn guide_contract_is_the_generated_page() {
    let page = blog(&["guide", "contract"]);
    assert_eq!(
        page.trim_end(),
        plumblog_cli::theme::contract::reference(&Text::new("en")).trim_end()
    );
    assert!(blog(&["guide"]).contains("contract"));
}
