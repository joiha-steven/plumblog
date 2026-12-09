//! Prints the asset stamp (`crates/asset_stamp.rs`) of the repo at `REPO_ROOT`: the folder name
//! scripts/assemble-assets gives the bundled theme and plugin assets. Run as `cargo run -q -p
//! plumblog-render --example asset_stamp -- REPO_ROOT`.

#[path = "../../asset_stamp.rs"]
mod asset_stamp;

fn main() {
    let Some(root) = std::env::args().nth(1) else {
        eprintln!("usage: asset_stamp REPO_ROOT");
        std::process::exit(2);
    };
    println!("{}", asset_stamp::asset_stamp(std::path::Path::new(&root)));
}
