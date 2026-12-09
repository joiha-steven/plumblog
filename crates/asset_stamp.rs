//! The stamp in the path of the bundled theme and plugin assets (`/theme/spring/<stamp>/...`,
//! `/plugin/<name>/<stamp>/...`): a hash of every one of those files. Shared by the Worker's
//! build script (page links) and the `asset_stamp` example (`scripts/assemble-assets`, the
//! folder names), so the two cannot disagree. A changed file has a new path, so the files can be
//! cached for a year and an old page never receives a new file (or the other way round).
//! FNV-1a 64 over sorted paths and bytes: no dependency, the same on every machine.

use std::fs;
use std::path::{Path, PathBuf};

/// The stamp of the assets under `root` (the repo root).
pub fn asset_stamp(root: &Path) -> String {
    let mut dirs = vec![root.join("themes/spring/assets")];
    let mut plugins: Vec<PathBuf> = fs::read_dir(root.join("plugins"))
        .map(|d| d.map(|e| e.unwrap().path().join("assets")).collect())
        .unwrap_or_default();
    plugins.sort();
    dirs.extend(plugins.into_iter().filter(|p| p.is_dir()));
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            hash = (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for dir in &dirs {
        let mut files = Vec::new();
        collect(dir, &mut files);
        files.sort();
        for p in files {
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            eat(rel.as_bytes());
            eat(&fs::read(&p).unwrap());
        }
    }
    format!("{hash:016x}")
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let p = e.unwrap().path();
        if p.is_dir() {
            collect(&p, out);
        } else {
            out.push(p);
        }
    }
}
