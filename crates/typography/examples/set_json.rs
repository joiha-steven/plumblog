//! Prints a font set as JSON for `scripts/subset-fonts` (Python 3.9 has no TOML parser).
//! `cargo run -q -p plumblog-typography --example set_json -- writer`

fn main() {
    let name = std::env::args().nth(1).unwrap_or_default();
    if let Some(json) = plumblog_typography::set_json(&name) {
        println!("{json}");
    } else {
        eprintln!(
            "set_json: no set named {name:?} (known: {:?})",
            plumblog_typography::set_names()
        );
        std::process::exit(1);
    }
}
