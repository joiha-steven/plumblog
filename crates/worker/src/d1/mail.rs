//! The state of the owner's comment digest (`mail_state`, migration 0045) and the settings the
//! job needs, read in one query. Not behind a store trait: only the Worker's mail job uses it.

use plumblog_model::Result;

use super::{D1Store, int, text};

/// What the mail job reads, in one query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MailRow {
    /// `mail_comments` is `true`.
    pub enabled: bool,
    /// `anonymity` is `true`: no mail then (the address and names would leave the site).
    pub anonymity: bool,
    pub to: Option<String>,
    pub from: Option<String>,
    pub site_lang: Option<String>,
    pub site_title: Option<String>,
    pub cursor: i64,
    pub next_at_ms: i64,
    pub failures: i64,
    pub last_error: Option<String>,
    pub last_sent_ms: i64,
}

/// A stored setting is JSON; only a JSON string is an address or a language.
fn json_str(v: Option<String>) -> Option<String> {
    v.and_then(|j| serde_json::from_str::<String>(&j).ok())
}

impl D1Store {
    /// 1 query. `None` only when migration 0045 has not run (the job then does nothing).
    pub(crate) async fn mail_row(&self) -> Result<Option<MailRow>> {
        let s = self.stmt(
            "mail_row",
            "SELECT m.comment_cursor, m.next_at_ms, m.failures, m.last_error, m.last_sent_ms, \
             (SELECT value_json FROM settings WHERE key = 'mail_comments'), \
             (SELECT value_json FROM settings WHERE key = 'anonymity'), \
             (SELECT value_json FROM settings WHERE key = 'mail_to'), \
             (SELECT value_json FROM settings WHERE key = 'mail_from'), \
             (SELECT value_json FROM settings WHERE key = 'site_lang'), \
             (SELECT value_json FROM settings WHERE key = 'site_title') \
             FROM mail_state m WHERE m.id = 1",
            &[],
        )?;
        let Some(mut r) = self.row(s).await? else {
            return Ok(None);
        };
        let cursor = r.int()?;
        let next_at_ms = r.int()?;
        let failures = r.int()?;
        let last_error = r.opt_text()?;
        let last_sent_ms = r.int()?;
        let enabled = r.opt_text()?.as_deref() == Some("true");
        let anonymity = r.opt_text()?.as_deref() == Some("true");
        Ok(Some(MailRow {
            enabled,
            anonymity,
            to: json_str(r.opt_text()?),
            from: json_str(r.opt_text()?),
            site_lang: json_str(r.opt_text()?),
            site_title: json_str(r.opt_text()?),
            cursor,
            next_at_ms,
            failures,
            last_error,
            last_sent_ms,
        }))
    }

    /// 1 query. Takes the turn before a send: pushes `next_at_ms` out to `lease_until` only while
    /// it still holds the value this run read, so of two overlapping runs one gets `true` and
    /// sends, the other gets `false` and does nothing. A crash mid-send frees the turn when the lease ends.
    pub(crate) async fn mail_claim(&self, seen_next_at: i64, lease_until: i64) -> Result<bool> {
        let s = self.stmt(
            "mail_claim",
            "UPDATE mail_state SET next_at_ms = ?1 WHERE id = 1 AND next_at_ms = ?2",
            &[int(lease_until)?, int(seen_next_at)?],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("mail_claim", &r)? == 1)
    }

    /// 1 query. After a send: the cursor moves to `to` only while it still holds `from` (a second
    /// write for the same comments changes nothing; the claim above is what stops a double send).
    pub(crate) async fn mail_sent(
        &self,
        from: i64,
        to: i64,
        now: i64,
        next_at: i64,
    ) -> Result<bool> {
        let s = self.stmt(
            "mail_sent",
            "UPDATE mail_state SET comment_cursor = ?1, last_sent_ms = ?2, next_at_ms = ?3, \
             failures = 0, last_error = NULL WHERE id = 1 AND comment_cursor = ?4",
            &[int(to)?, int(now)?, int(next_at)?, int(from)?],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("mail_sent", &r)? == 1)
    }

    /// 1 query. After a failed send: the cursor stays, the next try waits until `next_at`.
    pub(crate) async fn mail_failed(&self, next_at: i64, failures: i64, code: &str) -> Result<()> {
        let s = self.stmt(
            "mail_failed",
            "UPDATE mail_state SET next_at_ms = ?1, failures = ?2, last_error = ?3 WHERE id = 1",
            &[int(next_at)?, int(failures)?, text(code)],
        )?;
        self.exec(s).await?;
        Ok(())
    }

    /// 1 query. Switching the digest on starts from `newest_pending`, the newest comment waiting now, so a backlog
    /// is never mailed (the owner sees it in the admin); a clean slate for the backoff too. Creates
    /// the row the first time (migration 0045 leaves the table empty).
    pub(crate) async fn mail_start(&self, newest_pending: i64) -> Result<()> {
        let s = self.stmt(
            "mail_start",
            "INSERT INTO mail_state (id, comment_cursor) \
             VALUES (1, ?1) \
             ON CONFLICT (id) DO UPDATE SET comment_cursor = excluded.comment_cursor, \
             next_at_ms = 0, failures = 0, last_error = NULL",
            &[int(newest_pending)?],
        )?;
        self.exec(s).await?;
        Ok(())
    }
}
