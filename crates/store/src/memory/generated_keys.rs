use plumblog_model::Result;

use super::MemoryStore;
use crate::{GeneratedKeyStore, check_generated_key};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl GeneratedKeyStore for MemoryStore {
    async fn generated_key(&self, name: &str) -> Result<Option<String>> {
        check_generated_key(name, None)?;
        Ok(self.read(|s| s.generated_keys.get(name).cloned()))
    }

    async fn ensure_generated_key(&self, name: &str, value: &str, _now: i64) -> Result<String> {
        check_generated_key(name, Some(value))?;
        self.write(|s| {
            Ok(s.generated_keys
                .entry(name.to_owned())
                .or_insert_with(|| value.to_owned())
                .clone())
        })
    }
}
