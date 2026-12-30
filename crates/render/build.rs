//! Minifies the core reader sheets once, at build time, so the Worker's wasm carries only the
//! minified bytes (no comments, no per-load minify). The minifier is the one the theme loader
//! uses: `src/css.rs`, included here as it is.

#[allow(dead_code)]
#[path = "src/css.rs"]
mod css;

const SHEETS: &[(&str, &str)] = &[
    ("motion", "core-css/motion.css"),
    ("comments", "core-css/comments.css"),
    ("gallery", "core-css/gallery.css"),
    ("text", "../../typography/sheets/text.css"),
    ("layout", "../../typography/sheets/layout.css"),
];

fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    for (name, path) in SHEETS {
        println!("cargo:rerun-if-changed={path}");
        let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        std::fs::write(out.join(format!("{name}.css")), css::minify_marked(&src))
            .unwrap_or_else(|e| panic!("write {name}.css: {e}"));
    }
    println!("cargo:rerun-if-changed=src/css.rs");
    // Core scripts: no comment lines and no indentation (there is no JS minifier here; the
    // newlines stay, so no statement ever joins another).
    let name = "comments";
    let path = format!("core-js/{name}.js");
    println!("cargo:rerun-if-changed={path}");
    let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let mut lean = src
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    lean.push('\n');
    assert!(
        !lean.contains("</script"),
        "{path} must not hold a closing script tag"
    );
    std::fs::write(out.join(format!("{name}.js")), lean)
        .unwrap_or_else(|e| panic!("write {name}.js: {e}"));
}
