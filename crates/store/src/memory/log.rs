use plumblog_model::Result;
use plumblog_syslog::{Event, LogSink, Severity};

use super::{MemoryStore, count, invalid, next_rowid};
use crate::{Counted, DayCap, LogEntry, LogQuery, LogStore, WriteSlot, day_cap_of, probe_len};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl LogStore for MemoryStore {
    async fn append(&self, event: Event) -> Result<i64> {
        self.write(|s| {
            // As D1's insert: anonymity mode stores no sign-in kind; 0 is no row.
            if event.kind().is_sign_in() && s.anonymous() {
                return Ok(0);
            }
            if let Some(a) = event.actor_id()
                && !s.user_exists(a)
            {
                return Err(invalid(format!("log actor {} does not exist", a.0)));
            }
            // As D1's insert: a `plugin.log` keeps its anonymous form (no plugin `detail`).
            let event = match event.anonymous_detail() {
                Some(kept) if s.anonymous() => Event::restore(
                    event.at_ms(),
                    event.request_id().clone(),
                    event.kind(),
                    event.actor_id(),
                    event.error_code(),
                    &kept,
                ),
                _ => event,
            };
            let id = next_rowid(&s.log);
            s.log.insert(id, event);
            Ok(id)
        })
    }

    async fn query_log(&self, q: LogQuery<'_>) -> Result<Vec<LogEntry>> {
        let needle = q
            .text
            .map(|t| plumblog_syslog::escape(t).to_ascii_lowercase());
        let min = q.min_severity.unwrap_or(Severity::Info);
        Ok(self.read(|s| {
            let mut rows: Vec<(&i64, &Event)> = s
                .log
                .iter()
                .filter(|(_, e)| q.kind.is_none_or(|k| e.kind() == k))
                .filter(|(_, e)| e.severity() >= min)
                .filter(|(_, e)| q.error_code.is_none_or(|c| e.error_code() == Some(c)))
                .filter(|(_, e)| {
                    needle.as_ref().is_none_or(|n| {
                        e.request_id().as_str() == q.text.unwrap_or_default()
                            || e.detail().to_ascii_lowercase().contains(n.as_str())
                    })
                })
                .filter(|(_, e)| q.actor.is_none_or(|a| e.actor_id() == Some(a)))
                .filter(|(_, e)| q.from_ms.is_none_or(|t| e.at_ms() >= t))
                .filter(|(_, e)| q.to_ms.is_none_or(|t| e.at_ms() < t))
                .filter(|(id, e)| q.before.is_none_or(|b| (e.at_ms(), **id) < b))
                .collect();
            rows.sort_by(|(ia, a), (ib, b)| (b.at_ms(), *ib).cmp(&(a.at_ms(), *ia)));
            rows.into_iter()
                .take(probe_len(q.limit))
                .map(|(id, e)| LogEntry {
                    id: *id,
                    event: e.clone(),
                    actor_name: e
                        .actor_id()
                        .and_then(|a| s.users.get(&a))
                        .map(|u| u.display_name.clone()),
                })
                .collect()
        }))
    }

    async fn prune_log(&self, older_than_ms: u64, keep_max: u32, limit: u32) -> Result<u64> {
        self.write(|s| {
            let mut newest: Vec<(u64, i64)> =
                s.log.iter().map(|(id, e)| (e.at_ms(), *id)).collect();
            newest.sort_unstable_by(|a, b| b.cmp(a));
            let keep = usize::try_from(keep_max).unwrap_or(usize::MAX);
            let mut doomed: Vec<(u64, i64)> = newest
                .iter()
                .enumerate()
                .filter(|(rank, (at, _))| *at < older_than_ms || *rank >= keep)
                .map(|(_, row)| *row)
                .collect();
            doomed.sort_unstable();
            doomed.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            for (_, id) in &doomed {
                s.log.remove(id);
            }
            Ok(count(doomed.len()))
        })
    }

    async fn claim_log_minute(&self, key: &str, minute: i64) -> Result<bool> {
        self.write(|s| {
            s.log_claims.retain(|(_, m)| *m >= minute - 1);
            Ok(s.log_claims.insert((key.to_owned(), minute)))
        })
    }

    async fn count_write(&self, slot: &WriteSlot<'_>) -> Result<Counted> {
        self.write(|s| {
            let cap = match slot.day_cap {
                DayCap::None => None,
                DayCap::Setting(d) => Some(day_cap_of(
                    &d,
                    s.settings.get(d.key).map(|(v, _)| v.as_str()),
                )),
            };
            let old = s.rate_counts.get(slot.key).copied();
            let (minute, n, day, day_rows) = old.unwrap_or((slot.minute, 0, slot.day, 0));
            let (minute, n) = if slot.minute > minute {
                (slot.minute, 0)
            } else {
                (minute, n)
            };
            let (day, day_rows) = if slot.day > day {
                (slot.day, 0)
            } else {
                (day, day_rows)
            };
            if n >= i64::from(slot.minute_limit) {
                return Ok(Counted::Minute);
            }
            let reserve = if cap.is_some() { slot.reserve } else { 0 };
            if cap.is_some_and(|c| day_rows.saturating_add(reserve) > c) {
                return Ok(Counted::Day);
            }
            s.rate_counts.insert(
                slot.key.to_owned(),
                (minute, n + 1, day, day_rows.saturating_add(reserve)),
            );
            Ok(Counted::Allowed)
        })
    }

    async fn add_day_rows(&self, key: &str, day: i64, rows: i64) -> Result<()> {
        self.write(|s| {
            if let Some(r) = s.rate_counts.get_mut(key)
                && r.2 == day
            {
                r.3 = r.3.saturating_add(rows).max(0);
            }
            Ok(())
        })
    }
}

impl LogSink for MemoryStore {
    async fn store_event(&self, event: Event) -> Result<()> {
        self.append(event).await.map(drop)
    }
}
