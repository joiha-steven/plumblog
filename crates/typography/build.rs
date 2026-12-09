//! Turns `typography/sets/*.toml` (plus each set's `.gen.toml`) and `typography/tokens.toml` into
//! JSON in `OUT_DIR`, and writes the `include_str!` table the crate reads. The sets are data
//! the owner edits as TOML; the runtime parses JSON only, so no TOML parser reaches the Worker.

use std::fmt::Write as _;
use std::path::Path;
use std::{env, fs};

fn json_of(path: &Path) -> serde_json::Value {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let table: toml::Table =
        toml::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::to_value(table).expect("a TOML table is JSON")
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../typography");
    let out = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).to_path_buf();
    println!("cargo:rerun-if-changed={}", root.display());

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
    fs::write(out.join("embedded.rs"), table).expect("write embedded.rs");
}
