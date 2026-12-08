//! Installed plugin documents and a fake R2 for the slot's tests.

use plumblog_model::package_store::PackageRef;
use plumblog_render::{PushedPlugin, THEME_API};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::pin::Pin;

/// What a read gives.
type Doc = Result<Option<String>, String>;

/// A 64-hex hash whose first 16 digits differ per `n`.
pub fn hash(n: u8) -> String {
    format!("{n:02x}").repeat(32)
}

/// `steven/<name>@1.0.0#<hash16 of n>`.
pub fn value(name: &str, n: u8) -> String {
    format!("steven/{name}@1.0.0#{}", &hash(n)[..16])
}

/// A plugin document with a footer partial; `extra` is spliced into its manifest (`,"k":v`).
pub fn doc(name: &str, n: u8, extra: &str) -> String {
    let manifest = format!(r#"{{"name":"{name}","version":"1.0.0","slots":["footer"]{extra}}}"#);
    PushedPlugin {
        kind: "plugin".into(),
        api: THEME_API,
        name: name.into(),
        version: "1.0.0".into(),
        hash: hash(n),
        files: BTreeMap::from([
            ("plugin.toml.json".to_owned(), manifest),
            (
                "partials/footer.html".to_owned(),
                format!("<p class=\"pkg-{name}\">from {name}</p>"),
            ),
        ]),
        assets: BTreeMap::new(),
    }
    .to_json()
}

/// R2 as the slot reads it: documents by key, keys whose read fails, and a read count.
#[derive(Default)]
pub struct Fake {
    pub docs: HashMap<String, String>,
    pub failing: RefCell<HashSet<String>>,
    pub reads: Cell<u32>,
}

impl Fake {
    /// Stores `json` as the document `value` names (a plugin reference).
    pub fn put(&mut self, value: &str, json: String) {
        let r = PackageRef::parse(plumblog_model::package_store::PackageKind::Plugin, value)
            .expect("a plugin reference");
        self.docs.insert(r.doc_key(), json);
    }

    pub fn fetch(&self) -> impl Fn(PackageRef) -> Pin<Box<dyn Future<Output = Doc>>> + '_ {
        |r| -> Pin<Box<dyn Future<Output = Doc>>> {
            self.reads.set(self.reads.get() + 1);
            let key = r.doc_key();
            Box::pin(std::future::ready(
                if self.failing.borrow().contains(&key) {
                    Err("get: network".to_owned())
                } else {
                    Ok(self.docs.get(&key).cloned())
                },
            ))
        }
    }
}
