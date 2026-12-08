//! Writes `/_i18n/reader.json`: the reader text (core, default theme, bundled plugins) of every
//! language the Worker does not embed, loaded once per isolate (docs/ARCHITECTURE.md, Budgets).
//! Run by scripts/assemble-assets: `cargo run -q -p plumblog-render --example reader_locales
//! -- REPO_ROOT OUT_FILE`. Converts with the code the Worker's build script embeds with.

#[path = "../../locales_embed.rs"]
mod locales_embed;

use std::path::Path;
use std::{env, fs, process};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let [root, out] = args.as_slice() else {
        eprintln!("usage: reader_locales REPO_ROOT OUT_FILE");
        process::exit(2);
    };
    let run = || -> Result<(), String> {
        let json = locales_embed::asset_json(Path::new(root), locales_embed::EMBEDDED_LANGS)?;
        if let Some(dir) = Path::new(out).parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        fs::write(out, json).map_err(|e| format!("{out}: {e}"))
    };
    if let Err(e) = run() {
        eprintln!("reader_locales: {e}");
        process::exit(1);
    }
}
