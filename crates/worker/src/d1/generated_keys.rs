//! `generated_keys` (migration 0035): keys the Worker makes when a secret is missing.

use std::collections::HashMap;

use plumblog_model::Result;
use plumblog_store::{GeneratedKeyStore, check_generated_key};

use super::{D1Store, int, storage, text};

const READ_SQL: &str = "SELECT value FROM generated_keys WHERE name = ?";

impl GeneratedKeyStore for D1Store {
    async fn generated_key(&self, name: &str) -> Result<Option<String>> {
        check_generated_key(name, None)?;
        let s = self.stmt("generated_key", READ_SQL, &[text(name)])?;
        match self.row(s).await? {
            Some(mut r) => Ok(Some(r.text()?)),
            None => Ok(None),
        }
    }

    async fn ensure_generated_key(&self, name: &str, value: &str, now: i64) -> Result<String> {
        check_generated_key(name, Some(value))?;
        // Insert-if-absent and the read in one batch (one transaction): of two first requests
        // racing, the loser's insert does nothing and its read returns the winner's key.
        let insert = self.stmt(
            "ensure_generated_key",
            "INSERT INTO generated_keys (name, value, created_at) VALUES (?, ?, ?) \
             ON CONFLICT (name) DO NOTHING",
            &[text(name), text(value), int(now)?],
        )?;
        let read = self.stmt("ensure_generated_key_read", READ_SQL, &[text(name)])?;
        let results = self
            .batch("ensure_generated_key", vec![insert, read])
            .await?;
        let rows: Vec<HashMap<String, String>> = results
            .get(1)
            .ok_or_else(|| storage("ensure_generated_key", "batch returned no read result"))?
            .results()
            .map_err(|e| storage("ensure_generated_key", &format!("{e}")))?;
        rows.into_iter()
            .next()
            .and_then(|mut r| r.remove("value"))
            .ok_or_else(|| storage("ensure_generated_key", "key missing after insert"))
    }
}
