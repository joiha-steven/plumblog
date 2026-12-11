//! The outbox of reply notices (migration 0048): the statements of the cron job that mails a
//! subscriber when their comment is answered (`mail::reply`). Comment SQL stays in this module
//! (scripts/check-comments-boundary).

use plumblog_model::Result;

use crate::d1::subscriptions::{GATE_KEYS, RepliesGate};
use crate::d1::{D1Store, int, limit};

/// Claims a notice gets: the first send and two retries, one per cron run.
pub(crate) const MAX_ATTEMPTS: i64 = 3;
/// Notices one site mails in 24 hours. Cloudflare Email Service includes 3,000 sends a month on
/// the Workers Paid plan (about 100 a day) and starts an account on a lower daily limit that
/// grows with its sending history, so the cap keeps one busy thread from using the month's
/// quota (and the owner's own mail) in a day. The gate (`entry.mjs`, `due`) repeats it.
pub(crate) const DAILY_CAP: i64 = 100;
/// A subscription gets one notice an hour; replies in between are skipped (the first mail
/// already points at the thread).
pub(crate) const THROTTLE_MS: i64 = 3_600_000;
pub(crate) const DAY_MS: i64 = 86_400_000;

/// The job's one read: the gate's settings, the site's language and title, whether a row waits,
/// and how many notices went out since `?1` (a day ago). Both counts read a partial index.
pub(crate) const STATE_SQL: &str = "SELECT \
     (SELECT value_json FROM settings WHERE key = 'mail_replies'), \
     (SELECT value_json FROM settings WHERE key = 'anonymity'), \
     (SELECT value_json FROM settings WHERE key = 'cloudflare_plan'), \
     (SELECT value_json FROM settings WHERE key = 'mail_from'), \
     (SELECT value_json FROM settings WHERE key = 'site_lang'), \
     (SELECT value_json FROM settings WHERE key = 'site_title'), \
     EXISTS (SELECT 1 FROM comment_reply_mail INDEXED BY comment_reply_mail_queued WHERE state = 'queued'), \
     (SELECT count(*) FROM comment_reply_mail INDEXED BY comment_reply_mail_sent \
       WHERE state = 'sent' AND done_at > ?1)";

/// The oldest queued rows (`?1` how many), each with who is to be mailed, in one query. The
/// recipient columns are NULL (the row is only closed) when the reply is no longer approved on a
/// published post, the comment it answers is gone or hidden, its subscription is no longer
/// active, the reply came from the same browser as the answered comment, or the reply's own
/// subscription is for the same address: nobody is mailed about their own words. `recent`: that
/// subscription got a notice since `?2`; `expired`: the row was queued before `?3`
/// (a day: a notice that late is no use, so a burst past the daily cap does not mail days late).
pub(crate) const ROWS_SQL: &str = "SELECT o.id, o.attempts, o.created_at < ?3, \
     EXISTS (SELECT 1 FROM comment_reply_mail t INDEXED BY comment_reply_mail_sub \
       WHERE t.sub_id = s.id AND t.state = 'sent' AND t.done_at > ?2), \
     r.id, r.author_name, r.body, p.title, p.lang, p.slug, s.id, s.email, s.created_at \
     FROM comment_reply_mail o INDEXED BY comment_reply_mail_queued \
     LEFT JOIN comments r ON r.id = o.comment_id AND r.status = 'approved' \
     LEFT JOIN posts p ON p.id = r.post_id AND p.status = 'published' \
     LEFT JOIN comments a ON a.id = COALESCE(r.reply_to_id, r.parent_id) AND a.status = 'approved' \
       AND p.id IS NOT NULL \
     LEFT JOIN comment_subscriptions s ON s.comment_id = a.id AND s.status = 'active' \
       AND (a.commenter_id IS NULL OR r.commenter_id IS NULL OR a.commenter_id <> r.commenter_id) \
       AND NOT EXISTS (SELECT 1 FROM comment_subscriptions own \
         WHERE own.comment_id = r.id AND own.email = s.email) \
     WHERE o.state = 'queued' ORDER BY o.id LIMIT ?1";

/// Takes the right to mail row `?1` (`?2` now, `?3` the subscription), only while that
/// subscription got no notice since `?4` and fewer than `?6` went out since `?5`: the hour and the
/// day's cap are checked by the statement itself, so two overlapping runs cannot both pass them.
/// Of two runs one changes a row, so a notice is not mailed twice at once. It counts as sent (cap,
/// throttle) from here; a refused send gives the row back with [`RETRY_SQL`]. No change: another
/// run has it, or the hour or the cap says wait; the row stays queued and the next run decides.
pub(crate) const CLAIM_SQL: &str = "UPDATE comment_reply_mail \
     SET state = 'sent', attempts = attempts + 1, done_at = ?2, sub_id = ?3 \
     WHERE id = ?1 AND state = 'queued' \
     AND NOT EXISTS (SELECT 1 FROM comment_reply_mail t INDEXED BY comment_reply_mail_sub \
       WHERE t.sub_id = ?3 AND t.state = 'sent' AND t.done_at > ?4) \
     AND (SELECT count(*) FROM comment_reply_mail c INDEXED BY comment_reply_mail_sent \
       WHERE c.state = 'sent' AND c.done_at > ?5) < ?6";

/// Closes row `?1` without a mail (`?2` now): nobody to tell, or throttled.
pub(crate) const SKIP_SQL: &str = "UPDATE comment_reply_mail SET state = 'skipped', done_at = ?2 \
     WHERE id = ?1 AND state = 'queued'";

/// A refused send: the row waits for the next run, or is `failed` once it has used `?2` claims.
pub(crate) const RETRY_SQL: &str = "UPDATE comment_reply_mail \
     SET state = CASE WHEN attempts >= ?2 THEN 'failed' ELSE 'queued' END, \
     done_at = NULL, sub_id = NULL WHERE id = ?1 AND state = 'sent'";

/// The gate is shut (switch off, anonymity, no plan or sender): nothing will be mailed, so the
/// queued rows are closed (`?1` now) and kept: a reply approved later is not announced for a
/// mail that was never sent.
pub(crate) const DROP_SQL: &str = "UPDATE comment_reply_mail SET state = 'skipped', done_at = ?1 \
     WHERE state = 'queued'";

/// What the job reads first ([`STATE_SQL`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplyState {
    pub gate: RepliesGate,
    pub site_lang: Option<String>,
    pub site_title: Option<String>,
    /// The outbox holds a queued row.
    pub waiting: bool,
    /// Notices mailed in the last 24 hours.
    pub sent_today: i64,
}

/// One outbox row and its recipient, when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyRow {
    pub id: i64,
    /// Queued over a day ago: closed unsent.
    pub expired: bool,
    /// Claims so far (a refused send is tried again, up to [`MAX_ATTEMPTS`]).
    pub attempts: i64,
    /// The subscription got a notice within [`THROTTLE_MS`].
    pub recent: bool,
    pub notice: Option<Notice>,
}

/// A notice to mail: the reply (public, approved) and the subscription it goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub reply_id: i64,
    pub name: String,
    pub body: String,
    pub post_title: String,
    pub post_lang: String,
    pub post_slug: String,
    pub sub_id: i64,
    pub email: String,
    pub sub_created_at: i64,
}

fn json_str(v: Option<String>) -> Option<String> {
    v.and_then(|j| serde_json::from_str::<String>(&j).ok())
}

impl D1Store {
    /// 1 query: [`STATE_SQL`].
    pub(crate) async fn reply_state(&self, now: i64) -> Result<ReplyState> {
        let s = self.stmt("reply_state", STATE_SQL, &[int(now - DAY_MS)?])?;
        let Some(mut r) = self.row(s).await? else {
            return Ok(ReplyState::default());
        };
        let mut v = Vec::with_capacity(GATE_KEYS.len());
        for _ in GATE_KEYS {
            v.push(r.opt_text()?);
        }
        Ok(ReplyState {
            gate: RepliesGate::from_values(&v),
            site_lang: json_str(r.opt_text()?),
            site_title: json_str(r.opt_text()?),
            waiting: r.flag()?,
            sent_today: r.int()?,
        })
    }

    /// 1 query: [`ROWS_SQL`].
    pub(crate) async fn reply_rows(&self, n: u32, now: i64) -> Result<Vec<ReplyRow>> {
        let s = self.stmt(
            "reply_rows",
            ROWS_SQL,
            &[limit(n), int(now - THROTTLE_MS)?, int(now - DAY_MS)?],
        )?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            let id = r.int()?;
            let attempts = r.int()?;
            let expired = r.flag()?;
            let recent = r.flag()?;
            let reply_id = r.opt_int()?;
            let name = r.opt_text()?;
            let body = r.opt_text()?;
            let post_title = r.opt_text()?;
            let post_lang = r.opt_text()?;
            let post_slug = r.opt_text()?;
            let sub_id = r.opt_int()?;
            let email = r.opt_text()?;
            let sub_created_at = r.opt_int()?;
            let notice = match (
                reply_id,
                name,
                body,
                post_title,
                post_lang,
                post_slug,
                sub_id,
                email,
                sub_created_at,
            ) {
                (
                    Some(reply_id),
                    Some(name),
                    Some(body),
                    Some(post_title),
                    Some(post_lang),
                    Some(post_slug),
                    Some(sub_id),
                    Some(email),
                    Some(sub_created_at),
                ) => Some(Notice {
                    reply_id,
                    name,
                    body,
                    post_title,
                    post_lang,
                    post_slug,
                    sub_id,
                    email,
                    sub_created_at,
                }),
                _ => None,
            };
            out.push(ReplyRow {
                id,
                expired,
                attempts,
                recent,
                notice,
            });
        }
        Ok(out)
    }

    /// 1 query: [`CLAIM_SQL`]. `true`: this run has the row.
    pub(crate) async fn reply_claim(&self, id: i64, now: i64, sub: i64) -> Result<bool> {
        let args = [
            int(id)?,
            int(now)?,
            int(sub)?,
            int(now - THROTTLE_MS)?,
            int(now - DAY_MS)?,
            int(DAILY_CAP)?,
        ];
        let s = self.stmt("reply_claim", CLAIM_SQL, &args)?;
        let r = self.exec(s).await?;
        Ok(Self::changes("reply_claim", &r)? == 1)
    }

    /// 1 query: [`SKIP_SQL`].
    pub(crate) async fn reply_skip(&self, id: i64, now: i64) -> Result<()> {
        let s = self.stmt("reply_skip", SKIP_SQL, &[int(id)?, int(now)?])?;
        self.exec(s).await?;
        Ok(())
    }

    /// 1 query: [`RETRY_SQL`].
    pub(crate) async fn reply_retry(&self, id: i64) -> Result<()> {
        let s = self.stmt("reply_retry", RETRY_SQL, &[int(id)?, int(MAX_ATTEMPTS)?])?;
        self.exec(s).await?;
        Ok(())
    }

    /// 1 query: [`DROP_SQL`].
    pub(crate) async fn reply_drop_all(&self, now: i64) -> Result<()> {
        let s = self.stmt("reply_drop_all", DROP_SQL, &[int(now)?])?;
        self.exec(s).await?;
        Ok(())
    }
}
