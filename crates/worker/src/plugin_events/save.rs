//! Events a write causes (`post.published`, `post.updated`, `comment.approved`), sent after the
//! answer: the write's code has no `Context`, so it queues the work and the entry point hands it
//! to `ctx.wait_until` ([`take`]). Without a `JOBS` binding nothing is queued or read.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use plumblog_model::plugin_server::{EventBody, EventKind};
use plumblog_syslog::Scope;
use worker::js_sys::{Array, Promise};
use worker::wasm_bindgen::JsValue;
use worker::wasm_bindgen_futures::{JsFuture, future_to_promise};
use worker::{Env, console_error};

use super::send::{self, Sender};
use super::{parts, plan, rpc, store};
use crate::d1::D1Store;

/// What was written.
#[derive(Clone, Copy, Debug)]
pub enum Saved {
    /// A post saved as published: `first` when it was not published before this save.
    Post { id: i64, first: bool },
    /// A comment that may have become visible (arrived, replied, approved). Sent only if it is
    /// approved when the event is built: a pending or spam comment sends nothing.
    Comment { id: i64 },
}

type Work = std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;

thread_local! {
    static PENDING: RefCell<Vec<Work>> = const { RefCell::new(Vec::new()) };
}

/// The queued sends, for the caller's `ctx.wait_until`.
pub(crate) fn take() -> Vec<Work> {
    PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// What a request may still do after queueing an event, besides its D1 calls so far: the reads
/// of its answer, a Turnstile or mail fetch, a System log line.
const REQUEST_RESERVE: u32 = 8;

/// Queues the event for `saved`, unless the blog has no plugin Worker bound. `used`: the D1 calls
/// the request made so far (`D1Store::calls`); the parts share what its limit leaves.
pub fn after(env: &Env, scope: &Scope, saved: Saved, now: i64, used: u32) {
    if rpc::binding(env).is_none() {
        return;
    }
    let (env, scope) = (env.clone(), scope.clone());
    let work = async move {
        if let Err(e) = send_all(&env, &scope, saved, now, used).await {
            console_error!("{} plugin.after_save {saved:?}: {e}", scope.log_prefix());
        }
    };
    PENDING.with(|p| p.borrow_mut().push(Box::pin(work)));
}

async fn send_all(
    env: &Env,
    scope: &Scope,
    saved: Saved,
    now: i64,
    used: u32,
) -> plumblog_model::Result<()> {
    let Some(jobs) = rpc::binding(env) else {
        return Ok(());
    };
    let db = env.d1("DB").map_err(|e| {
        plumblog_model::Error::new(plumblog_model::ErrorCode::Internal, e.to_string())
    })?;
    let store = D1Store::new(db);
    let (parts, _, read) = parts::switched_on(env, &store).await?;
    let kind = match saved {
        Saved::Post { first: true, .. } => EventKind::PostPublished,
        Saved::Post { .. } => EventKind::PostUpdated,
        Saved::Comment { .. } => EventKind::CommentApproved,
    };
    if !parts.iter().any(|p| p.manifest.wants(kind)) {
        return Ok(());
    }
    let info = match rpc::info(&jobs).await {
        Ok(info) => info,
        Err(why) => {
            send::info_failed(&store, scope, why).await;
            return Ok(());
        }
    };
    let installed: BTreeMap<String, String> = info
        .plugins
        .into_iter()
        .filter_map(|p| p.installed.map(|v| (p.name, v)))
        .collect();
    let to = plan::on_save(&parts, &installed, kind);
    if to.is_empty() {
        return Ok(());
    }
    let urls = crate::pages::post_urls(&store).await;
    let Some(site) = send::site(&urls) else {
        return Ok(());
    };
    let body = match saved {
        Saved::Post { id, first } => {
            let Some(post) = store::get_post(&store, &urls, id).await? else {
                // Unpublished again before this ran: nothing a reader can see changed.
                return Ok(());
            };
            if first {
                EventBody::PostPublished { post: post.post }
            } else {
                EventBody::PostUpdated { post: post.post }
            }
        }
        Saved::Comment { id } => {
            match crate::comments::plugin_reads::approved_comment(&store, id).await? {
                Some(comment) => EventBody::CommentApproved { comment },
                None => return Ok(()),
            }
        }
    };
    // Every part at once, each with its own timeout: one slow part never holds up another.
    let all = Array::new();
    // The request's limit (Free: 50) less what it used and the reads above, split between parts.
    let parts_n = u32::try_from(to.len()).unwrap_or(u32::MAX).max(1);
    // `store.calls()` holds the D1 reads; add switched_on's R2 package reads and the `info` call.
    let spent = used + REQUEST_RESERVE + store.calls() + read.saturating_sub(2) + 1;
    let share = crate::webhooks::SUBREQUESTS.saturating_sub(spent) / parts_n;
    for part in to {
        let (env, scope, jobs) = (env.clone(), scope.clone(), jobs.clone());
        let (urls, site, body, part) = (urls.clone(), site.clone(), body.clone(), part.clone());
        all.push(&future_to_promise(async move {
            let store = D1Store::new(env.d1("DB")?);
            let sender = Sender {
                env: &env,
                store: &store,
                scope: &scope,
                jobs,
                urls,
                site,
                left: Cell::new(share),
            };
            sender.one(&part, body, now).await;
            Ok(JsValue::UNDEFINED)
        }));
    }
    if let Err(e) = JsFuture::from(Promise::all(&all)).await {
        console_error!("{} plugin.after_save: {e:?}", scope.log_prefix());
    }
    Ok(())
}
