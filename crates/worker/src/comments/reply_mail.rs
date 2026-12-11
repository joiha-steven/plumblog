//! The outbox of reply notices (migration 0048): the statements of the cron job that mails a
//! subscriber when their comment is answered (`mail::reply`). Comment SQL stays in this module
//! (scripts/check-comments-boundary).

use plumblog_model::Result;

use crate::d1::subscriptions::{GATE_KEYS, RepliesGate};
use crate::d1::{D1Store, int, limit};

/// The job's one read: the gate's settings, the site's language and title, and whether the
/// outbox holds a row (one row of its primary key, at most).
pub(crate) const STATE_SQL: &str = "SELECT \
     (SELECT value_json FROM settings WHERE key = 'mail_replies'), \
     (SELECT value_json FROM settings WHERE key = 'anonymity'), \
     (SELECT value_json FROM settings WHERE key = 'cloudflare_plan'), \
     (SELECT value_json FROM settings WHERE key = 'mail_from'), \
     (SELECT value_json FROM settings WHERE key = 'site_lang'), \
     (SELECT value_json FROM settings WHERE key = 'site_title'), \
     EXISTS (SELECT 1 FROM comment_reply_mail)";

/// The oldest outbox rows (`?1` how many), each with who is to be mailed, in one query. The
/// recipient columns are NULL (the row is only dropped) when the reply is no longer approved on a
/// published post, the comment it answers is gone or hidden, its subscription is no longer
/// active, the reply came from the same browser as the answered comment, or the reply's own
/// subscription is for the same address: nobody is mailed about their own words.
pub(crate) const ROWS_SQL: &str = "SELECT o.id, r.id, r.author_name, r.body, p.title, p.lang, p.slug, \
     s.id, s.email, s.created_at \
     FROM comment_reply_mail o \
     LEFT JOIN comments r ON r.id = o.comment_id AND r.status = 'approved' \
     LEFT JOIN posts p ON p.id = r.post_id AND p.status = 'published' \
     LEFT JOIN comments a ON a.id = COALESCE(r.reply_to_id, r.parent_id) AND a.status = 'approved' \
       AND p.id IS NOT NULL \
     LEFT JOIN comment_subscriptions s ON s.comment_id = a.id AND s.status = 'active' \
       AND (a.commenter_id IS NULL OR r.commenter_id IS NULL OR a.commenter_id <> r.commenter_id) \
       AND NOT EXISTS (SELECT 1 FROM comment_subscriptions own \
         WHERE own.comment_id = r.id AND own.email = s.email) \
     ORDER BY o.id LIMIT ?1";

/// Takes the right to handle row `?1`: of two overlapping runs one changes a row, so a notice
/// is mailed once, and never twice after a failed send (one try, like the confirmations).
pub(crate) const CLAIM_SQL: &str = "DELETE FROM comment_reply_mail WHERE id = ?1";

/// The gate is shut (switch off, anonymity, no plan or sender): nothing will be mailed, so the
/// rows go. A reply approved later is not announced for a mail that was never sent.
pub(crate) const DROP_SQL: &str = "DELETE FROM comment_reply_mail";

/// What the job reads first ([`STATE_SQL`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplyState {
    pub gate: RepliesGate,
    pub site_lang: Option<String>,
    pub site_title: Option<String>,
    /// The outbox holds a row.
    pub waiting: bool,
}

/// One outbox row and its recipient, when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyRow {
    pub id: i64,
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
    pub(crate) async fn reply_state(&self) -> Result<ReplyState> {
        let s = self.stmt("reply_state", STATE_SQL, &[])?;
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
        })
    }

    /// 1 query: [`ROWS_SQL`].
    pub(crate) async fn reply_rows(&self, n: u32) -> Result<Vec<ReplyRow>> {
        let s = self.stmt("reply_rows", ROWS_SQL, &[limit(n)])?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            let id = r.int()?;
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
            out.push(ReplyRow { id, notice });
        }
        Ok(out)
    }

    /// 1 query: [`CLAIM_SQL`]. `true`: this run has the row.
    pub(crate) async fn reply_claim(&self, id: i64) -> Result<bool> {
        let s = self.stmt("reply_claim", CLAIM_SQL, &[int(id)?])?;
        let r = self.exec(s).await?;
        Ok(Self::changes("reply_claim", &r)? == 1)
    }

    /// 1 query: [`DROP_SQL`].
    pub(crate) async fn reply_drop_all(&self) -> Result<()> {
        let s = self.stmt("reply_drop_all", DROP_SQL, &[])?;
        self.exec(s).await?;
        Ok(())
    }
}
