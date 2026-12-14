//! Embeds the default theme's text files, bundled plugins and the sample posts, so the Worker renders pages
//! with no storage at all. Fonts and JS are served as static assets, not embedded (they would
//! only grow the wasm). TOML files are embedded as JSON under `<name>.json`: the Worker
//! links no TOML parser (docs/ARCHITECTURE.md, Budgets).
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

// Shared with the `reader_locales` example, which writes the languages left out here.
#[path = "../locales_embed.rs"]
mod locales_embed;
// The stamp in the bundled assets' URLs, shared with scripts/assemble-assets.
#[path = "../asset_stamp.rs"]
mod asset_stamp;

fn main() {
    let crate_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = crate_dir.join("../..");
    let theme = root.join("themes/spring");
    let sample = crate_dir.join("sample");
    for dir in [&theme, &sample, &root.join("locales")] {
        println!("cargo:rerun-if-changed={}", dir.display());
    }
    println!("cargo:rerun-if-changed=../locales_embed.rs");
    println!("cargo:rerun-if-changed=../asset_stamp.rs");
    println!("cargo:rerun-if-changed={}", root.join("plugins").display());

    println!(
        "cargo:rustc-env=PLUMBLOG_ASSET_STAMP={}",
        asset_stamp::asset_stamp(&root)
    );

    let mut out = String::new();

    let mut files = Vec::new();
    walk(&theme, &mut files);
    files.retain(|p| {
        let rel = rel(&theme, p);
        let text = matches!(
            p.extension().and_then(|e| e.to_str()),
            Some("html" | "toml" | "css")
        );
        text && (!rel.starts_with("assets/") || rel == "assets/fonts/faces.css")
            && !locales_embed::is_extra(&rel, locales_embed::EMBEDDED_LANGS)
    });
    files.sort();
    out.push_str("pub static THEME_FILES: &[(&str, &str)] = &[\n");
    for p in &files {
        writeln!(out, "    {},", entry(&rel(&theme, p), p)).unwrap();
    }
    out.push_str("];\n");

    embed_plugins(&root.join("plugins"), &mut out);

    embed_locales(&root.join("locales"), &mut out);

    let sample_out = embed_sample(&sample);

    embed_admin_preload(&root, &mut out);

    fs::write(
        PathBuf::from(env::var("OUT_DIR").unwrap()).join("embedded.rs"),
        out,
    )
    .unwrap();
    fs::write(
        PathBuf::from(env::var("OUT_DIR").unwrap()).join("sample.rs"),
        sample_out,
    )
    .unwrap();
}

/// One `pub static <list>: &[SamplePost]` for the `.txt` posts under `dir`.
fn embed_posts(out: &mut String, list: &str, dir: &Path) {
    let mut posts = Vec::new();
    walk(dir, &mut posts);
    posts.retain(|p| p.extension().is_some_and(|e| e == "txt") && !p.ends_with("site.txt"));
    posts.sort();
    writeln!(out, "pub static {list}: &[SamplePost] = &[").unwrap();
    for p in &posts {
        let text = fs::read_to_string(p).unwrap();
        let (head, body) = text
            .split_once("\n\n")
            .unwrap_or_else(|| panic!("{}: header, blank line, then Markdown", p.display()));
        let field = |name: &str| -> String {
            head.lines()
                .find_map(|l| l.strip_prefix(name).and_then(|r| r.strip_prefix(':')))
                .map(|v| v.trim().to_owned())
                .unwrap_or_default()
        };
        let slug = p.file_stem().unwrap().to_string_lossy();
        let tags: Vec<String> = field("tags")
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .collect();
        writeln!(
            out,
            "    SamplePost {{ slug: {slug:?}, title: {:?}, date: {:?}, pinned: {}, excerpt: {:?}, tags: &{tags:?}, lang: {:?}, translation_of: {:?}, markdown: {body:?} }},",
            field("title"),
            field("date"),
            field("pinned") == "yes",
            field("excerpt"),
            field("lang"),
            field("translation_of"),
        )
        .unwrap();
    }
    out.push_str("];\n");
}

/// The sample posts and site as Rust statics (`pages/sample.rs` includes them; test builds
/// only).
fn embed_sample(sample: &Path) -> String {
    let mut sample_out = String::new();
    embed_posts(&mut sample_out, "SAMPLE_POSTS", sample);
    // The specimen post, one file per language, kept apart so the sample's post counts stay put;
    // its pictures are served by the test routes only.
    let specimen = sample.with_file_name("specimen");
    println!("cargo:rerun-if-changed={}", specimen.display());
    embed_posts(&mut sample_out, "SPECIMEN_POSTS", &specimen);
    sample_out.push_str("#[allow(dead_code)] // served by the contract-tests build only\npub static SPECIMEN_ASSETS: &[(&str, &[u8])] = &[\n");
    let mut pics = Vec::new();
    walk(&specimen, &mut pics);
    pics.sort();
    for p in pics
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "svg"))
    {
        writeln!(
            sample_out,
            "    ({:?}, include_bytes!({:?})),",
            p.file_name().unwrap().to_string_lossy(),
            p.canonicalize().unwrap().to_str().unwrap()
        )
        .unwrap();
    }
    sample_out.push_str("];\n");

    let site = fs::read_to_string(sample.join("site.txt")).unwrap();
    let get = |name: &str| -> String {
        site.lines()
            .find_map(|l| l.strip_prefix(name).and_then(|r| r.strip_prefix(':')))
            .map(|v| v.trim().to_owned())
            .unwrap_or_default()
    };
    let languages: Vec<String> = get("languages")
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    writeln!(
        sample_out,
        "pub static SAMPLE_SITE: SampleSite = SampleSite {{ title: {:?}, description: {:?}, footer: {:?}, lang: {:?}, languages: &{languages:?}, per_page: {}, origin: {:?}, updated: {:?} }};",
        get("title"),
        get("description"),
        get("footer"),
        get("lang"),
        get("per_page").parse::<usize>().expect("sample/site.txt: per_page must be a number"),
        get("origin"),
        Some(get("updated"))
            .filter(|d| d.len() == 10)
            .expect("sample/site.txt: updated must be a YYYY-MM-DD date"),
    )
    .unwrap();
    sample_out
}

/// Bundled plugins (docs/ARCHITECTURE.md, Plugins and options). Text files are embedded;
/// other assets are served as static files, listed with empty text so the load check sees
/// that they exist.
fn embed_plugins(plugins_dir: &Path, out: &mut String) {
    println!("cargo:rerun-if-changed={}", plugins_dir.display());
    let mut names: Vec<PathBuf> = fs::read_dir(plugins_dir)
        .map(|d| {
            d.map(|e| e.unwrap().path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    out.push_str("pub static PLUGIN_FILES: &[(&str, &[(&str, &str)])] = &[\n");
    for dir in &names {
        let mut files = Vec::new();
        walk(dir, &mut files);
        files.sort();
        writeln!(
            out,
            "    ({:?}, &[",
            dir.file_name().unwrap().to_string_lossy()
        )
        .unwrap();
        for p in &files {
            let rel = rel(dir, p);
            if rel == "README.md" {
                continue; // docs for people, no wasm bytes
            }
            if locales_embed::is_extra(&rel, locales_embed::EMBEDDED_LANGS) {
                continue; // in the static asset (`/_i18n/reader.json`), not the wasm
            }
            // Server modules run in the plugin Worker: listed for the load check, never in this wasm.
            let embed = !rel.starts_with("server/")
                && (!rel.starts_with("assets/") || p.extension().is_some_and(|e| e == "css"));
            if embed {
                writeln!(out, "        {},", entry(&rel, p)).unwrap();
            } else {
                writeln!(out, "        ({rel:?}, \"\"),").unwrap();
            }
        }
        out.push_str("    ]),\n");
    }
    out.push_str("];\n");
}

/// `(path, text)` for the embedded table: a TOML file becomes its JSON under the name
/// `convert::json_name` gives; any other file is included as it is.
fn entry(rel: &str, p: &Path) -> String {
    match plumblog_render::convert::json_name(rel) {
        Some(name) => {
            let src = fs::read_to_string(p).unwrap();
            let json = plumblog_render::convert::file(rel, &src)
                .unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            format!("({name:?}, {json:?})")
        }
        None => format!("({rel:?}, include_str!({:?}))", p.display()),
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

/// Core UI text, for the few strings shown when the theme itself cannot render, for the
/// embedded languages; the others are in the static asset (`locales_embed`). `ALL_LANGS` lists
/// every language, the admin's included.
fn embed_locales(dir: &Path, out: &mut String) {
    let all = locales_embed::langs_in(dir);
    out.push_str("pub static CORE_LOCALES: &[(&str, &str)] = &[\n");
    for lang in all
        .iter()
        .filter(|l| locales_embed::EMBEDDED_LANGS.contains(&l.as_str()))
    {
        let p = dir.join(format!("{lang}.toml"));
        let json = locales_embed::core_json(lang, &fs::read_to_string(&p).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        writeln!(out, "    ({lang:?}, {json:?}),").unwrap();
    }
    out.push_str("];\n");
    writeln!(out, "pub static ALL_LANGS: &[&str] = &{all:?};").unwrap();
    writeln!(
        out,
        "pub static EMBEDDED_LANGS: &[&str] = &{:?};",
        locales_embed::EMBEDDED_LANGS
    )
    .unwrap();
}

/// The admin shell's static chunks (scripts/admin-build writes `<build>.preload`, one URL per
/// line), named by `PLUMBLOG_ADMIN_PRELOAD`. Unset (plain `cargo test`) means an empty list:
/// the shell then just loads them the slow way. Scripts that build the Worker for shipping or
/// serving build the admin first and set it, so a set but unreadable file fails the build
/// instead of shipping a shell that silently lost its preloads.
fn embed_admin_preload(root: &Path, out: &mut String) {
    println!("cargo:rerun-if-env-changed=PLUMBLOG_ADMIN_PRELOAD");
    let text = env::var_os("PLUMBLOG_ADMIN_PRELOAD")
        .map(|p| {
            let p = root.join(p);
            println!("cargo:rerun-if-changed={}", p.display());
            fs::read_to_string(&p).unwrap_or_else(|e| {
                panic!(
                    "PLUMBLOG_ADMIN_PRELOAD={}: {e} (run scripts/admin-build first)",
                    p.display()
                )
            })
        })
        .unwrap_or_default();
    let urls: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    writeln!(out, "pub static ADMIN_PRELOAD: &[&str] = &{urls:?};").unwrap();
}
