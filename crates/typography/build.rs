//! Turns `typography/sets/*.toml` (plus each set's `.gen.toml`) and `typography/tokens.toml` into
//! JSON in `OUT_DIR`, reads the core defaults out of `typography/sheets/text.css`, and writes the
//! `include_str!` table the crate reads. The sets are data the owner edits as TOML; the runtime
//! parses JSON only, so no TOML parser reaches the Worker.
//!
//! The core defaults are not copied by hand: the text sheet's `:root` block is the one place
//! they live, and this script fails the build if a value there no longer has the shape the
//! engine understands, so a sheet edit can never leave the engine on stale numbers.

use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};

fn json_of(path: &Path) -> serde_json::Value {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let table: toml::Table =
        toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::to_value(table).expect("a TOML table is JSON")
}

/// `name: value` pairs of the sheet's first `:root` block, comments dropped.
fn root_block(css: &str) -> Vec<(String, String)> {
    let start = css.find(":root {").expect("text.css has a :root block") + ":root {".len();
    let end = start + css[start..].find("\n}").expect("the :root block ends");
    let mut body = String::new();
    let mut rest = &css[start..end];
    while let Some(open) = rest.find("/*") {
        body.push_str(&rest[..open]);
        let close = rest[open..].find("*/").expect("a comment ends") + open + 2;
        rest = &rest[close..];
    }
    body.push_str(rest);
    body.split(';')
        .filter_map(|decl| decl.split_once(':'))
        .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

fn px(value: &str, unit: &str) -> f64 {
    let n: f64 = value
        .trim()
        .strip_suffix(unit)
        .unwrap_or_else(|| panic!("text.css: '{value}' is not in {unit}"))
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("text.css: '{value}' is not a number"));
    if unit == "rem" { n * 16.0 } else { n }
}

fn size_shape(size: &str) -> ! {
    panic!("text.css: --ty-size is not clamp(<n>rem, <n>rem + <n>vw, <n>rem): {size}")
}

fn core_defaults(css: &str) -> serde_json::Value {
    let vars = root_block(css);
    let get = |name: &str| -> &str {
        vars.iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("text.css: :root has no {name}"))
            .1
            .as_str()
    };
    // --ty-size: clamp(Arem, Brem + Cvw, Drem): the fluid body size, min and max in px, the line
    // base in px and the slope in px per 100vw.
    let size = get("--ty-size");
    let inner = size
        .strip_prefix("clamp(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or_else(|| size_shape(size));
    let parts: Vec<&str> = inner.split(',').collect();
    if parts.len() != 3 {
        size_shape(size);
    }
    let (base, slope) = parts[1].split_once('+').unwrap_or_else(|| size_shape(size));
    let (min, max) = (px(parts[0], "rem"), px(parts[2], "rem"));
    let (base, slope) = (px(base, "rem"), px(slope, "vw"));
    let measure = get("--ty-measure");
    let measure_em: f64 = measure
        .strip_prefix("calc(")
        .and_then(|s| s.strip_suffix("* var(--ty-size))"))
        .unwrap_or_else(|| {
            panic!("text.css: --ty-measure is not calc(<n> * var(--ty-size)): {measure}")
        })
        .trim()
        .parse()
        .expect("--ty-measure factor is a number");
    let int = |name: &str| -> u64 {
        get(name)
            .parse()
            .unwrap_or_else(|_| panic!("text.css: {name} is not a whole number"))
    };
    serde_json::json!({
        "font": get("--ty-font"),
        "mono": get("--ty-mono"),
        "size": { "min_px": min, "max_px": max,
                  "min_at": (min - base) / slope * 100.0,
                  "max_at": (max - base) / slope * 100.0 },
        "leading": get("--ty-lh").parse::<f64>().expect("--ty-lh is a number"),
        "measure_em": measure_em,
        "track": get("--ty-track"),
        "h2_track": get("--ty-h2-track"),
        "h3_track": get("--ty-h3-track"),
        "strong": int("--ty-strong"),
        "head": int("--ty-head"),
        "elements": {
            "h2_size": get("--ty-lg"),
            "h3_style": get("--ty-h3-style"),
            "h3_weight": get("--ty-h3-weight"),
            "h3_font": get("--ty-h3-font"),
            "quote_font": get("--ty-quote-font"),
            "quote_style": get("--ty-quote-style"),
            "quote_weight": get("--ty-quote-weight"),
            "quote_size": get("--ty-quote-size"),
            "quote_lh": get("--ty-quote-lh"),
            "caption_font": get("--ty-caption-font"),
            "caption_style": get("--ty-caption-style"),
        },
    })
}

fn main() {
    // Runtime lookup, not `env!`: the compiled script is shared by worktrees on one target dir, so a
    // compile-time path would bake in the first worktree's directory (issue #938).
    let manifest = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let root = Path::new(&manifest).join("../../typography");
    let out = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).to_path_buf();
    println!("cargo:rerun-if-changed={}", root.display());
    // Belt and braces: a different worktree path always reruns the script.
    println!("cargo:rerun-if-env-changed=CARGO_MANIFEST_DIR");

    let mut names: Vec<String> = fs::read_dir(root.join("sets"))
        .expect("typography/sets")
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".toml").map(str::to_owned))
        .filter(|stem| Path::new(stem).extension().is_none())
        .collect();
    names.sort();

    let mut table = String::from("pub(crate) const SETS: &[(&str, &str)] = &[\n");
    for name in &names {
        let mut set = json_of(&root.join(format!("sets/{name}.toml")));
        let gen_path = root.join(format!("sets/{name}.gen.toml"));
        if gen_path.exists() {
            set["generated"] = json_of(&gen_path);
        }
        let file = out.join(format!("set-{name}.json"));
        fs::write(&file, set.to_string()).expect("write set json");
        let _ = writeln!(
            table,
            "    ({name:?}, include_str!({:?})),",
            file.display().to_string()
        );
    }
    table.push_str("];\n");
    let tokens = out.join("tokens.json");
    fs::write(&tokens, json_of(&root.join("tokens.toml")).to_string()).expect("write tokens json");
    let _ = writeln!(
        table,
        "pub(crate) const TOKENS: &str = include_str!({:?});",
        tokens.display().to_string()
    );
    let css = fs::read_to_string(root.join("sheets/text.css")).expect("typography/sheets/text.css");
    let core = out.join("core.json");
    fs::write(&core, core_defaults(&css).to_string()).expect("write core json");
    let _ = writeln!(
        table,
        "pub(crate) const CORE: &str = include_str!({:?});",
        core.display().to_string()
    );
    fs::write(out.join("embedded.rs"), table).expect("write embedded.rs");
}
