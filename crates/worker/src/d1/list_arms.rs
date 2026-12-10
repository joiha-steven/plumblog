//! The admin list with no status filter, newest-edited first: one ordered read of
//! `posts_admin (status, updated_at)` per status, merged, instead of a walk of every post of
//! every status sorted at the end (473,049 VM steps at 15k posts, 57,409 at 1.7k; now flat).
//! Each arm keeps the whole filter, so the group rule (a row stands for its group) is the same.

use super::posts::Bind;

/// The statuses a post can have, each one arm.
const STATUSES: [&str; 4] = ["draft", "scheduled", "published", "trashed"];

fn dup(b: &Bind) -> Bind {
    match b {
        Bind::Text(s) => Bind::Text(s.clone()),
        Bind::Int(n) => Bind::Int(*n),
        Bind::Flag(f) => Bind::Flag(*f),
        Bind::Bound(n) => Bind::Bound(*n),
        Bind::Probe(n) => Bind::Probe(*n),
    }
}

/// The tail (after `FROM posts p`) and parameters of the list: the `limit` newest ids of each
/// status that pass `wh` (with its `params`), the `limit` newest of those, then their rows.
pub(super) fn per_status(wh: &[String], params: &[Bind], limit: u32) -> (String, Vec<Bind>) {
    let cond = if wh.is_empty() {
        String::new()
    } else {
        format!(" AND {}", wh.join(" AND "))
    };
    let mut binds = Vec::new();
    let arms: Vec<String> = STATUSES
        .iter()
        .map(|s| {
            binds.extend(params.iter().map(dup));
            binds.push(Bind::Probe(limit));
            format!(
                "SELECT * FROM (SELECT p.id, p.updated_at FROM posts p INDEXED BY posts_admin \
                 WHERE p.status = '{s}'{cond} ORDER BY p.updated_at DESC, p.id DESC LIMIT ?)"
            )
        })
        .collect();
    binds.extend([Bind::Probe(limit), Bind::Probe(limit)]);
    let tail = format!(
        "WHERE p.id IN (SELECT id FROM ({}) ORDER BY updated_at DESC, id DESC LIMIT ?) \
         ORDER BY p.updated_at DESC, p.id DESC LIMIT ?",
        arms.join(" UNION ALL ")
    );
    (tail, binds)
}
