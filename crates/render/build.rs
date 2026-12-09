//! Minifies the core reader sheets once, at build time, so the Worker's wasm carries only the
//! minified bytes (no comments, no per-load minify). The minifier is the one the theme loader
//! uses: `src/css.rs`, included here as it is.

#[allow(dead_code)]
#[path = "src/css.rs"]
mod css;

const SHEETS: &[(&str, &str)] = &[
    ("motion", "core-css/motion.css"),
    ("comments", "core-css/comments.css"),
    ("text", "../../typography/sheets/text.css"),
    ("layout", "../../typography/sheets/layout.css"),
];

fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    for (name, path) in SHEETS {
        println!("cargo:rerun-if-changed={path}");
        let src = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        std::fs::write(out.join(format!("{name}.css")), css::minify(&src))
            .unwrap_or_else(|e| panic!("write {name}.css: {e}"));
    }
    println!("cargo:rerun-if-changed=src/css.rs");
}
