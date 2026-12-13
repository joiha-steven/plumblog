//! Scheduled posts' `post.published`: the trigger of migration 0052 queues a post as the
//! schedule publishes it (`plugin_pending`); the cron's plugin step sends them here, oldest
//! first, before its hourly and daily events and inside the same per-run cap. A post over the
//! cap waits for the next run. A run out of calls mid-post sends that post again next run, to
//! every part; a post still unsent after a day is dropped.

use std::collections::BTreeMap;

use plumblog_model::Result;
use plumblog_model::plugin_server::{EventBody, EventKind, MAX_DISPATCHES_PER_RUN};

use super::plan::{self, Part};
use super::send::Sender;
use super::store;

/// How long a queued post waits for a plugin Worker that does not answer.
pub const STALE_MS: i64 = 24 * 3_600_000;

/// Sends the waiting posts' events at `now`; returns the events sent and the calls used.
pub async fn send(
    sender: &Sender<'_>,
    parts: &[Part],
    installed: &BTreeMap<String, String>,
    now: i64,
) -> Result<(usize, u32)> {
    let ids = store::pending(sender.store, MAX_DISPATCHES_PER_RUN, STALE_MS).await?;
    // This step's own reads come out of the calls the events may use: the read, the drop.
    let take = |n: u32| sender.left.set(sender.left.get().saturating_sub(n));
    take(2);
    let mut used = 1;
    if ids.is_empty() {
        // Only stale rows, if any: they go without being sent.
        store::drop_pending(sender.store, &[], STALE_MS).await?;
        return Ok((0, used + 1));
    }
    let to = plan::on_save(parts, installed, EventKind::PostPublished);
    let (mut sent, mut done) = (0, Vec::new());
    'posts: for id in ids {
        // Past the cap: next run. One post always goes, even to more parts than the cap.
        if !to.is_empty() && sent > 0 && sent + to.len() > MAX_DISPATCHES_PER_RUN as usize {
            break;
        }
        let post = if to.is_empty() {
            None
        } else {
            used += 1;
            take(1);
            store::get_post(sender.store, &sender.urls, id).await?
        };
        // Nothing wants it, or it is no longer published: nothing to tell.
        let Some(post) = post else {
            done.push(id);
            continue;
        };
        for part in &to {
            let body = EventBody::PostPublished {
                post: post.post.clone(),
            };
            let (_, cost) = sender.one(part, body, now).await;
            if cost == 0 {
                break 'posts;
            }
            used += cost;
        }
        sent += to.len();
        done.push(id);
    }
    store::drop_pending(sender.store, &done, STALE_MS).await?;
    Ok((sent, used + 1))
}
