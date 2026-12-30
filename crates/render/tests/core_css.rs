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
    assert_eq!(
        core_css_names(),
        ["motion", "comments", "gallery", "text", "layout"]
    );
}

/// What every opted-in page pays; run with `--nocapture` to read it.
#[test]
fn the_motion_sheet_stays_small() {
    let added = css("core_css = [\"motion\"]").unwrap().len() - css("").unwrap().len();
    println!("motion sheet inlined: {added} bytes");
    assert!(added < 700, "{added}");
}

/// The faults a reader would see: each is a rule the renderer's output depends on.
#[test]
fn the_text_sheet_styles_what_the_renderer_writes() {
    let out = css("core_css = [\"text\"]").unwrap();
    for part in [
        // A long formula scrolls instead of widening a phone.
        ".math-scroll{--bg:var(--ty-scroll-bg,var(--c-bg));",
        // Column alignment is written as data-align, never align.
        "[data-align=\"right\"]{text-align:right}",
        // aligned, cases and matrices.
        ".menv-alignlike mtd:nth-child(odd)",
        ".menv-cases mtd:first-child",
        // A list number sits on its formula's baseline.
        ".prose li > .math-scroll{display:inline-grid;width:100%;vertical-align:baseline}",
        // Only a formula that fits a line reaches into the leading.
        ":has(mfrac mfrac,munderover,mtable,[displaystyle=\"true\"])){margin-block:-.15em}",
        // Punctuation stays with inline math.
        ".nowrap{white-space:nowrap}",
    ] {
        assert!(out.contains(part), "{part} not in {out}");
    }
    // WebKit drops root and integral glyphs when every number takes a text font.
    assert!(!out.contains("math mn"), "{out}");
}

/// What every opted-in page pays; run with `--nocapture` to read it.
#[test]
fn the_text_sheet_stays_small() {
    let added = css("core_css = [\"text\"]").unwrap().len() - css("").unwrap().len();
    println!("text sheet inlined: {added} bytes");
    // 5249 B on main; the element tokens (h3 look, quote, caption font) add their defaults and the rules that read them: 5849 B, +600 B; the compact context for comment text adds one rule: 5976 B.
    // The pen variations (data-pen) and the ring look add the rest: 7351 B.
    // The orange and blue inks are a rule each, with a yellow fallback for older themes: 7496 B.
    assert!(added < 7505, "{added}");
}

/// A theme that opts into the text sheet and styles `h3` itself keeps its look: the sheet sets the
/// h3 family and style at no specificity, so a bare `h3 { font-style: italic }` wins.
#[test]
fn a_themes_own_h3_family_and_style_beat_the_text_sheet() {
    let out = css("core_css = [\"text\"]").unwrap();
    assert!(
        out.contains(
            ":where(.prose h3){font-family:var(--ty-h3-font);font-style:var(--ty-h3-style)}"
        ),
        "{out}"
    );
    assert!(!out.contains(".prose h3{font-family"), "{out}");
    assert!(!out.contains(".prose h3{font-style"), "{out}");
}

/// The classes the renderer writes for room beyond the column (`figure.wide|full`, `.code.wide`,
/// the table box) are the ones the layout sheet styles, and nothing reaches past the hinge.
#[test]
fn the_layout_sheet_styles_what_the_renderer_writes() {
    let out = css("core_css = [\"layout\"]").unwrap();
    for part in [
        ".prose > figure.wide{margin-inline:calc((100% - var(--lay-x)) / 2)}",
        ".prose > figure.full{margin-inline:calc(50% - 50vw)}",
        ".prose > .table.wide{margin-inline:calc((100% - var(--lay-x)) / 2);padding-inline:calc((var(--lay-x) - 100%) / 2)}",
        ".prose > .code.wide{margin-inline:calc((100% - var(--lay-x)) / 2)}",
        "@media (horizontal-viewport-segments:2)",
        "env(safe-area-inset-left,0px)",
    ] {
        assert!(out.contains(part), "{part} not in {out}");
    }
}

/// What every opted-in page pays; run with `--nocapture` to read it.
#[test]
fn the_layout_sheet_stays_small() {
    let added = css("core_css = [\"layout\"]").unwrap().len() - css("").unwrap().len();
    println!("layout sheet inlined: {added} bytes");
    assert!(added < 1700, "{added}");
}

/// Comment text is the engine's compact context: one step down (`--ty-sm`), with the line and the
/// gap recomputed from it so spacing follows the size. A theme no longer sets it by hand.
#[test]
fn comment_text_is_the_compact_context() {
    let out = css("core_css = [\"text\", \"comments\"]").unwrap();
    assert!(
        out.contains(":where(.comment-body){--ty-size:var(--ty-sm);--ty-line:calc(var(--ty-size) * var(--ty-lh));--ty-gap:calc(var(--ty-line) * .75)}"),
        "{out}"
    );
    assert!(
        !out.contains(".comment-body{font-size:var(--ty-sm)}"),
        "no hard-coded size"
    );
}

/// The gallery sheet styles what the Markdown renderer writes (`ul.gallery` of linked, 3:2
/// pictures), and what a page that opts in pays stays small.
#[test]
fn the_gallery_sheet_styles_what_the_renderer_writes_and_stays_small() {
    let out = css("core_css = [\"gallery\"]").unwrap();
    for part in [
        "ul.gallery[class]",
        "aspect-ratio:3/2",
        "object-fit:cover",
        ".gallery a",
    ] {
        assert!(out.contains(part), "{part} not in {out}");
    }
    let added = out.len() - css("").unwrap().len();
    println!("gallery sheet inlined: {added} bytes");
    assert!(added < 900, "{added}");
}
