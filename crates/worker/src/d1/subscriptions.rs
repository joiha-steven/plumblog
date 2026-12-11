//! Readers' reply subscriptions (`comment_subscriptions`, migration 0047): the settings their
//! gate needs, read in one query, and the deletes the owner's switches cause. Not behind a
//! store trait: only the Worker uses it. Addresses never leave these rows except in a mail.

use plumblog_model::Result;
use plumblog_model::plan::Plan;

use super::{D1Store, int, text};
use crate::comments::subscribe::{MAX_PENDING, MAX_PENDING_PER_BROWSER, SUBSCRIBE_SQL, UNSENT_SQL};

/// The off switch's delete; reads only the partial `comment_subscriptions_pending_age` index.
pub(crate) const DROP_PENDING_SQL: &str =
    "DELETE FROM comment_subscriptions WHERE status = 'pending'";

/// How long an unconfirmed row lives (7 days, ms).
pub const PENDING_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// One confirmation per address in this window (24 hours, ms).
pub const PER_ADDRESS_MS: i64 = 24 * 60 * 60 * 1000;

/// The job's one read: the gate's settings, the site's language and title, and whether any
/// unsent or expired pending row exists (each EXISTS reads one partial index, at most one row).
/// `?1` is the expiry cutoff (now minus [`PENDING_TTL_MS`]).
pub(crate) const SUBS_STATE_SQL: &str = "SELECT \
     (SELECT value_json FROM settings WHERE key = 'mail_replies'), \
     (SELECT value_json FROM settings WHERE key = 'anonymity'), \
     (SELECT value_json FROM settings WHERE key = 'cloudflare_plan'), \
     (SELECT value_json FROM settings WHERE key = 'mail_from'), \
     (SELECT value_json FROM settings WHERE key = 'site_lang'), \
     (SELECT value_json FROM settings WHERE key = 'site_title'), \
     EXISTS (SELECT 1 FROM comment_subscriptions INDEXED BY comment_subscriptions_unsent \
       WHERE status = 'pending' AND confirm_sent_at IS NULL), \
     EXISTS (SELECT 1 FROM comment_subscriptions WHERE status = 'pending' AND created_at < ?1)";

/// Unconfirmed rows past their 7 days (`?1` the cutoff).
pub(crate) const PURGE_SQL: &str =
    "DELETE FROM comment_subscriptions WHERE status = 'pending' AND created_at < ?1";

/// Takes the right to send row `?1`'s confirmation at `?2`: only while unsent, and only if no
/// confirmation went to the same address in the last 24 hours (`?3` = `?2` minus [`PER_ADDRESS_MS`]).
/// Of two overlapping runs one changes the row.
pub(crate) const CLAIM_SQL: &str = "UPDATE comment_subscriptions SET confirm_sent_at = ?2 \
     WHERE id = ?1 AND status = 'pending' AND confirm_sent_at IS NULL \
     AND NOT EXISTS (SELECT 1 FROM comment_subscriptions o \
       WHERE o.email = comment_subscriptions.email \
       AND o.confirm_sent_at IS NOT NULL AND o.confirm_sent_at > ?3)";

/// A claim refused by the 24-hour rule: the row is covered by the confirmation its address
/// already got. It takes that mail's time (so it leaves the unsent index and the 24-hour window
/// does not move), stays pending for that mail's one confirm link to confirm, and becomes
/// active at once if the address has confirmed meanwhile. The `IS NULL` keeps a row another run
/// has just claimed (and mailed).
pub(crate) const COVER_SQL: &str = "UPDATE comment_subscriptions \
     SET confirm_sent_at = (SELECT max(o.confirm_sent_at) FROM comment_subscriptions o \
       WHERE o.email = comment_subscriptions.email AND o.confirm_sent_at IS NOT NULL), \
     covered = 1, status = CASE WHEN EXISTS (SELECT 1 FROM comment_subscriptions o \
       WHERE o.email = comment_subscriptions.email AND o.status = 'active') \
       THEN 'active' ELSE 'pending' END \
     WHERE id = ?1 AND status = 'pending' AND confirm_sent_at IS NULL";

/// A confirm link: every row of its address (`?1`) that is still pending and inside its 7 days
/// (`?2` the cutoff) becomes active, so a second comment's choice is never dropped.
pub(crate) const CONFIRM_ALL_SQL: &str = "UPDATE comment_subscriptions SET status = 'active' \
     WHERE email = ?1 AND status = 'pending' AND created_at >= ?2";

/// An unsubscribe link: every row of its address (`?1`). The reader asked to stop the mail.
pub(crate) const UNSUBSCRIBE_ALL_SQL: &str = "DELETE FROM comment_subscriptions WHERE email = ?1";

/// The links' read: the site's language and row `?1` (NULLs when there is no such row).
pub(crate) const LINK_ROW_SQL: &str = "SELECT \
     (SELECT value_json FROM settings WHERE key = 'site_lang'), \
     s.email, s.status, s.created_at \
     FROM site LEFT JOIN comment_subscriptions s ON s.id = ?1 WHERE site.id = 1";

/// What the job reads first, in one query ([`SUBS_STATE_SQL`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobState {
    pub gate: RepliesGate,
    pub site_lang: Option<String>,
    pub site_title: Option<String>,
    /// A pending row waits for its confirmation.
    pub unsent: bool,
    /// A pending row is past its 7 days.
    pub expired: bool,
}

/// One confirmation to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsent {
    pub id: i64,
    pub email: String,
    pub created_at: i64,
    pub post_title: String,
    pub post_lang: String,
    pub post_slug: String,
}

/// A row as the links see it; `None` fields when the row does not exist.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkRow {
    pub site_lang: Option<String>,
    /// `(email, active, created_at)`.
    pub row: Option<(String, bool, i64)>,
}

fn json_str(v: Option<String>) -> Option<String> {
    v.and_then(|j| serde_json::from_str::<String>(&j).ok())
}

/// The settings that decide whether readers may subscribe, in one read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepliesGate {
    /// `mail_replies` is `true`.
    pub enabled: bool,
    /// `anonymity` is `true`: no reader address may be kept then.
    pub anonymity: bool,
    /// `cloudflare_plan` is `paid` (missing or anything else reads as free).
    pub paid: bool,
    /// `mail_from`, when it is a JSON string.
    pub from: Option<String>,
}

/// The settings [`RepliesGate::from_values`] reads, in its order.
pub const GATE_KEYS: [&str; 4] = ["mail_replies", "anonymity", "cloudflare_plan", "mail_from"];

impl RepliesGate {
    /// From the stored `value_json` of [`GATE_KEYS`], in that order.
    #[must_use]
    pub fn from_values(v: &[Option<String>]) -> Self {
        let at = |i: usize| v.get(i).cloned().flatten();
        Self {
            enabled: at(0).as_deref() == Some("true"),
            anonymity: at(1).as_deref() == Some("true"),
            paid: Plan::from_value_json(at(2).as_deref()) == Plan::Paid,
            from: at(3).and_then(|j| serde_json::from_str::<String>(&j).ok()),
        }
    }
}

impl D1Store {
    /// 1 query.
    pub(crate) async fn replies_gate(&self) -> Result<RepliesGate> {
        Ok(RepliesGate::from_values(
            &plumblog_store::SettingsStore::get_settings(self, &GATE_KEYS).await?,
        ))
    }

    /// 1 query: [`SUBSCRIBE_SQL`], one statement, so turning anonymity on (which then deletes
    /// every row) can never leave an address behind. `false`: nothing written.
    pub(crate) async fn subscribe(&self, comment: i64, email: &str, now: i64) -> Result<bool> {
        let args = [
            int(comment)?,
            text(email),
            int(now)?,
            int(MAX_PENDING)?,
            int(MAX_PENDING_PER_BROWSER)?,
        ];
        let s = self.stmt("subscribe", SUBSCRIBE_SQL, &args)?;
        let r = self.exec(s).await?;
        Ok(Self::changes("subscribe", &r)? == 1)
    }

    /// 1 query. The switch went off: unconfirmed rows go at once, so no confirmation is sent
    /// later; confirmed ones stay (nothing is mailed to them while the switch is off).
    pub(crate) async fn subs_drop_pending(&self) -> Result<()> {
        let s = self.stmt("subs_drop_pending", DROP_PENDING_SQL, &[])?;
        self.exec(s).await?;
        Ok(())
    }

    /// 1 query. Anonymity mode went on: no reader address may stay on the site.
    pub(crate) async fn subs_drop_all(&self) -> Result<()> {
        let s = self.stmt("subs_drop_all", "DELETE FROM comment_subscriptions", &[])?;
        self.exec(s).await?;
        Ok(())
    }

    /// 1 query: [`SUBS_STATE_SQL`].
    pub(crate) async fn subs_job_state(&self, now: i64) -> Result<JobState> {
        let s = self.stmt(
            "subs_job_state",
            SUBS_STATE_SQL,
            &[int(now - PENDING_TTL_MS)?],
        )?;
        let Some(mut r) = self.row(s).await? else {
            return Ok(JobState::default());
        };
        let mut v = Vec::with_capacity(GATE_KEYS.len());
        for _ in GATE_KEYS {
            v.push(r.opt_text()?);
        }
        Ok(JobState {
            gate: RepliesGate::from_values(&v),
            site_lang: json_str(r.opt_text()?),
            site_title: json_str(r.opt_text()?),
            unsent: r.flag()?,
            expired: r.flag()?,
        })
    }

    /// 1 query. Deletes the unconfirmed rows past their 7 days.
    pub(crate) async fn subs_purge(&self, now: i64) -> Result<()> {
        let s = self.stmt("subs_purge", PURGE_SQL, &[int(now - PENDING_TTL_MS)?])?;
        self.exec(s).await?;
        Ok(())
    }

    /// 1 query. Up to `limit` unsent pending rows, oldest first.
    pub(crate) async fn subs_unsent(&self, limit: i64) -> Result<Vec<Unsent>> {
        let s = self.stmt("subs_unsent", UNSENT_SQL, &[int(limit)?])?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            out.push(Unsent {
                id: r.int()?,
                email: r.text()?,
                created_at: r.int()?,
                post_title: r.text()?,
                post_lang: r.text()?,
                post_slug: r.text()?,
            });
        }
        Ok(out)
    }

    /// 1 query: [`CLAIM_SQL`]. `true`: this run sends the confirmation.
    pub(crate) async fn subs_claim(&self, id: i64, now: i64) -> Result<bool> {
        let args = [int(id)?, int(now)?, int(now - PER_ADDRESS_MS)?];
        let r = self
            .exec(self.stmt("subs_claim", CLAIM_SQL, &args)?)
            .await?;
        Ok(Self::changes("subs_claim", &r)? == 1)
    }

    /// 1 query: [`COVER_SQL`].
    pub(crate) async fn subs_cover(&self, id: i64) -> Result<()> {
        let s = self.stmt("subs_cover", COVER_SQL, &[int(id)?])?;
        self.exec(s).await?;
        Ok(())
    }

    /// 1 query: [`LINK_ROW_SQL`].
    pub(crate) async fn subs_link_row(&self, id: i64) -> Result<LinkRow> {
        let s = self.stmt("subs_link_row", LINK_ROW_SQL, &[int(id)?])?;
        let Some(mut r) = self.row(s).await? else {
            return Ok(LinkRow::default());
        };
        let site_lang = json_str(r.opt_text()?);
        let email = r.opt_text()?;
        let status = r.opt_text()?;
        let created = r.opt_int()?;
        let row = match (email, created) {
            (Some(e), Some(c)) => Some((e, status.as_deref() == Some("active"), c)),
            _ => None,
        };
        Ok(LinkRow { site_lang, row })
    }

    /// 1 query: [`CONFIRM_ALL_SQL`]. Again is harmless.
    pub(crate) async fn subs_activate(&self, email: &str, now: i64) -> Result<()> {
        let s = self.stmt(
            "subs_activate",
            CONFIRM_ALL_SQL,
            &[text(email), int(now - PENDING_TTL_MS)?],
        )?;
        self.exec(s).await?;
        Ok(())
    }

    /// 1 query: [`UNSUBSCRIBE_ALL_SQL`].
    pub(crate) async fn subs_delete(&self, email: &str) -> Result<()> {
        let s = self.stmt("subs_delete", UNSUBSCRIBE_ALL_SQL, &[text(email)])?;
        self.exec(s).await?;
        Ok(())
    }
}
