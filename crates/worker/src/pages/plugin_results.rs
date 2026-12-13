//! What plugins' server parts stored, for `plugins.<name>` in page data. Read once per page,
//! only on a site with a switched-on server part; a failed read draws the page without them
//! and keeps it out of the cache.

use super::source::ReaderSource;
use super::{Pages, warn};
use plumblog_model::plugin_server::ResultKey;
use plumblog_render::{PluginResult, PluginResults};

impl<S: ReaderSource> Pages<'_, S> {
    /// Reads the results of `site` and, on a post's page, `post:<id>`. The first call wins:
    /// a post page calls it with its id before the menu read calls it without.
    pub(super) async fn ensure_results(&self, post: Option<i64>) {
        if self.results.borrow().is_some() {
            return;
        }
        let names = self.theme.server_plugins();
        // Inserted one by one: `collect` into a BTreeMap sorts first, ~3 KB of wasm.
        let mut out = PluginResults::new();
        for n in &names {
            out.insert((*n).to_owned(), PluginResult::default());
        }
        if !names.is_empty() {
            let mut keys = vec![String::from(ResultKey::Site)];
            keys.extend(post.map(|id| String::from(ResultKey::Post(id))));
            let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
            match self.src.plugin_results(&names, &keys).await {
                Ok(rows) => {
                    for r in rows {
                        let (Some(slot), Ok(v)) =
                            (out.get_mut(&r.plugin), serde_json::from_str(&r.value_json))
                        else {
                            continue;
                        };
                        if r.key == "site" {
                            slot.site = Some(v);
                        } else {
                            slot.post = Some(v);
                        }
                    }
                }
                Err(e) => {
                    warn(&format!("plugin.results_read_failed detail={e}"));
                    self.complete.set(false);
                }
            }
        }
        *self.results.borrow_mut() = Some(out);
    }
}
