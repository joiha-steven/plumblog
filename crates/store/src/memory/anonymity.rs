//! Anonymity mode in the test store: migration 0027's triggers and the sweep, as D1 runs them.

use plumblog_model::Result;
use plumblog_model::api::ANONYMITY_SETTING;

use super::{MemoryStore, State, count};
use crate::anonymity::{AnonymityStore, Swept, ZONE_SETTING, is_on, log_cut_ms};

impl State {
    pub(super) fn anonymous(&self) -> bool {
        is_on(
            self.settings
                .get(ANONYMITY_SETTING)
                .map(|(v, _)| v.as_str()),
        )
    }
}

/// Migration 0027's triggers, run after every write on the rows that write changed: a token
/// newly revoked and an invite newly used are deleted, a passkey inserted or updated with a
/// name or last-used time has both cleared. Rows the write left alone stay, as in D1.
pub(super) fn triggers(old: &State, new: &mut State) {
    if !new.anonymous() {
        return;
    }
    new.tokens.retain(|id, t| {
        t.revoked_at.is_none() || old.tokens.get(id).is_some_and(|o| o.revoked_at.is_some())
    });
    new.invites.retain(|id, i| {
        i.used_at.is_none() || old.invites.get(id).is_some_and(|o| o.used_at.is_some())
    });
    for (id, p) in &mut new.passkeys {
        let touched = old
            .passkeys
            .get(id)
            .is_none_or(|o| o.name != p.name || o.last_used_at != p.last_used_at);
        if touched {
            p.name.clear();
            p.last_used_at = None;
        }
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl AnonymityStore for MemoryStore {
    async fn anonymity_sweep(&self, now_ms: u64, limit: u32) -> Result<Swept> {
        self.write(|s| {
            if !s.anonymous() {
                return Ok(Swept::default());
            }
            if s.settings.remove(ZONE_SETTING).is_some() {
                s.bump();
            }
            s.tokens.retain(|_, t| t.revoked_at.is_none());
            s.invites.retain(|_, i| i.used_at.is_none());
            for p in s.passkeys.values_mut() {
                p.name.clear();
                p.last_used_at = None;
            }
            let cut = log_cut_ms(now_ms);
            let mut doomed: Vec<(u64, i64)> = s
                .log
                .iter()
                .filter(|(_, e)| e.kind().is_sign_in() || e.at_ms() < cut)
                .map(|(id, e)| (e.at_ms(), *id))
                .collect();
            doomed.sort_unstable();
            doomed.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            for (_, id) in &doomed {
                s.log.remove(id);
            }
            Ok(Swept {
                log: count(doomed.len()),
            })
        })
    }
}
