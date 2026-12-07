//! `core_css` in theme.toml: which pages get a core sheet, and where in the stylesheet.

mod common;

use common::runtime;
use plumblog_render::{Theme, core_css_names};

const MANIFEST: &str =
    "name = \"t\"\n[colors.light]\nbg = \"#fff\"\n[colors.dark]\nbg = \"#000\"\n";
const STYLE: &str = ".mine { color: var(--c-bg); }";

fn css(core_css: &str) -> Result<String, String> {
    let manifest = format!("{core_css}\n{MANIFEST}");
    let files = runtime([("theme.toml", manifest.as_str()), ("style.css", STYLE)]);
    Theme::load(&files, None, Vec::new(), "/_theme")
        .map(|t| t.css().to_owned())
        .map_err(|e| e.detail)
}

#[test]
fn opted_in_sheet_sits_between_the_colour_tokens_and_the_theme_style() {
    let out = css("core_css = [\"motion\"]").unwrap();
    let at = |s: &str| out.find(s).unwrap_or_else(|| panic!("{s} not in {out}"));
    assert!(at("--c-bg:") < at("--dur-1:120ms"), "{out}");
    assert!(at("prefers-reduced-motion") < at(".mine{"), "{out}");
    for part in [
        "--state:var(--dur-1) var(--ease)",
        "@keyframes rise{",
        "@view-transition{navigation:none}",
        "--zoom:1 !important",
    ] {
        at(part);
    }
    let twice = css("core_css = [\"motion\", \"motion\"]").unwrap();
    assert_eq!(twice, out);
}

#[test]
fn a_theme_that_does_not_ask_gets_the_same_css_as_before() {
    let plain = ":root{--c-bg:light-dark(#fff,#000);}.mine{color:var(--c-bg)}";
    assert_eq!(css("").unwrap(), plain);
    assert_eq!(css("core_css = []").unwrap(), plain);
}

/// A theme written for a later core still loads here, with the sheets this one has.
#[test]
fn an_unknown_name_is_skipped_and_reported() {
    let asked = "core_css = [\"motion\", \"nope\", \"nope\"]";
    assert_eq!(css(asked).unwrap(), css("core_css = [\"motion\"]").unwrap());
    let manifest = format!("{asked}\n{MANIFEST}");
    let files = runtime([("theme.toml", manifest.as_str()), ("style.css", STYLE)]);
    let theme = Theme::load(&files, None, Vec::new(), "/_theme").map_err(|e| e.detail);
    assert_eq!(theme.unwrap().unknown_core_css(), ["nope"]);
    assert_eq!(core_css_names(), ["motion"]);
}

/// What every opted-in page pays; run with `--nocapture` to read it.
#[test]
fn the_motion_sheet_stays_small() {
    let added = css("core_css = [\"motion\"]").unwrap().len() - css("").unwrap().len();
    println!("motion sheet inlined: {added} bytes");
    assert!(added < 700, "{added}");
}
