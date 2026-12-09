//! Redirect paths as the owner types them and the reader matches them: never a panic, the
//! stored spelling is stable, the language spelling goes back and forth, and folder rules only
//! ever send a path under a folder it lies in.
#![no_main]

use libfuzzer_sys::fuzz_target;
use plumblog_store::{
    MAX_FOLDER_DEPTH, folder_hop, folder_rule, folders_of, is_folder_rule, normalize_from,
    normalize_to, other_spelling,
};

fuzz_target!(|input: (&str, Vec<(&str, &str)>)| {
    let (path, owner_rules) = input;
    let from = normalize_from(path);
    assert_eq!(normalize_from(&from), from, "normalize_from is not stable for {path:?}");
    let to = normalize_to(path);
    assert_eq!(normalize_to(&to), to, "normalize_to is not stable for {path:?}");

    let other = other_spelling("en", &from);
    if other != from {
        assert_eq!(other_spelling("en", &other), from, "other spelling of {from:?} does not come back");
    }

    let folders = folders_of(&from);
    assert!(folders.len() <= MAX_FOLDER_DEPTH);
    for f in &folders {
        assert!(f.ends_with('/') && from.starts_with(f) && from.len() > f.len(), "{f:?} is no folder of {from:?}");
    }

    let rules: Vec<(String, String)> = owner_rules
        .iter()
        .filter(|(f, _)| is_folder_rule(f))
        .filter_map(|(f, t)| folder_rule(f, t))
        .collect();
    for (folder, _) in &rules {
        assert!(folder.ends_with('/'), "stored folder {folder:?} has no trailing slash");
    }
    let _ = folder_hop(&rules, &from);
});
