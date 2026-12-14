//! Two-step sign-in over D1 (migration 0053). Every multi-row write is one batch; the
//! single-use writes (a step, a code, a challenge) are each one conditional statement, so of
//! two concurrent uses only one sees a change.

use plumblog_model::{Error, ErrorCode, Result, UserId};
use plumblog_store::{NewSession, TwoStep, TwoStepChallenge, TwoStepStore};

use super::{
    D1Store, Failure, Stmt, bound, guard, int, invalid, proof_gone, proof_guard, storage, text,
};

/// Two parameters per code: with D1's 100-parameter cap, 40 codes per INSERT.
const CODES_PER_INSERT: usize = 40;

/// The row is on (`enabled_at` set), as a condition over one user id parameter.
const ON: &str = "EXISTS (SELECT 1 FROM two_step WHERE user_id = ? AND enabled_at IS NOT NULL)";

fn count_u32(name: &'static str, n: i64) -> Result<u32> {
    u32::try_from(n).map_err(|_| storage(name, &format!("count {n} out of range")))
}

fn not_pending() -> Error {
    Error::new(
        ErrorCode::Conflict,
        "two-step setup is gone, already on, or holds another secret",
    )
}

impl D1Store {
    /// The user's recovery codes become exactly `code_hashes` (delete, then inserts); a
    /// repeated hash fails the batch on the PRIMARY KEY (`Conflict`).
    fn recovery_stmts(&self, user: UserId, code_hashes: &[String]) -> Result<Vec<Stmt>> {
        let mut stmts = vec![self.stmt(
            "two_step_codes_clear",
            "DELETE FROM two_step_recovery WHERE user_id = ?",
            &[bound(user.0)],
        )?];
        for chunk in code_hashes.chunks(CODES_PER_INSERT) {
            let values = vec!["(?, ?)"; chunk.len()].join(", ");
            let mut params = Vec::with_capacity(chunk.len() * 2);
            for h in chunk {
                params.push(int(user.0)?);
                params.push(text(h));
            }
            stmts.push(self.stmt(
                "two_step_codes_insert",
                &format!("INSERT INTO two_step_recovery (user_id, code_hash) VALUES {values}"),
                &params,
            )?);
        }
        Ok(stmts)
    }

    /// The batch of `enable_two_step` without its codes (the caller appends them); the count
    /// of other sessions is at index 3.
    fn enable_stmts(
        &self,
        user: UserId,
        secret_sealed: &str,
        step: i64,
        keep: &str,
        session: &NewSession,
        now: i64,
    ) -> Result<Vec<Stmt>> {
        let mut stmts = vec![
            proof_guard(self, user, &session.proof, session.created_at)?,
            guard(
                self,
                "two_step_pending_guard",
                "EXISTS (SELECT 1 FROM two_step WHERE user_id = ? AND enabled_at IS NULL \
                 AND secret_sealed = ?)",
                &[bound(user.0), text(secret_sealed)],
            )?,
            self.stmt(
                "two_step_enable",
                "UPDATE two_step SET enabled_at = ?, last_step = ? WHERE user_id = ?",
                &[int(now)?, int(step)?, bound(user.0)],
            )?,
            // Split so its change count is the "other sessions" the caller reports.
            self.stmt(
                "two_step_enable_others",
                "DELETE FROM sessions WHERE user_id = ? AND token_hash <> ?",
                &[bound(user.0), text(keep)],
            )?,
            self.stmt(
                "two_step_enable_kept",
                "DELETE FROM sessions WHERE user_id = ?",
                &[bound(user.0)],
            )?,
        ];
        stmts.push(self.stmt(
            "two_step_enable_session",
            "INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (?, ?, ?, ?)",
            &[
                text(&session.token_hash),
                int(user.0)?,
                int(session.created_at)?,
                int(session.expires_at)?,
            ],
        )?);
        Ok(stmts)
    }
}

impl TwoStepStore for D1Store {
    // 1 query.
    async fn two_step(&self, user: UserId) -> Result<Option<TwoStep>> {
        let s = self.stmt(
            "two_step",
            "SELECT secret_sealed, enabled_at, last_step, \
             (SELECT COUNT(*) FROM two_step_recovery r WHERE r.user_id = t.user_id) \
             FROM two_step t WHERE user_id = ?",
            &[bound(user.0)],
        )?;
        let Some(mut r) = self.row(s).await? else {
            return Ok(None);
        };
        Ok(Some(TwoStep {
            secret_sealed: r.text()?,
            enabled_at: r.opt_int()?,
            last_step: r.int()?,
            recovery_left: count_u32("two_step", r.int()?)?,
        }))
    }

    async fn start_two_step(&self, user: UserId, secret_sealed: &str, now: i64) -> Result<()> {
        // One upsert: a pending row is replaced, an on one is left alone (0 changes), and a
        // missing user is the foreign key's InvalidInput.
        let s = self.stmt(
            "start_two_step",
            "INSERT INTO two_step (user_id, secret_sealed, enabled_at, last_step, created_at) \
             VALUES (?, ?, NULL, 0, ?) \
             ON CONFLICT (user_id) DO UPDATE SET secret_sealed = excluded.secret_sealed, \
             last_step = 0, created_at = excluded.created_at \
             WHERE two_step.enabled_at IS NULL",
            &[int(user.0)?, text(secret_sealed), int(now)?],
        )?;
        let r = self.exec(s).await?;
        if Self::changes("start_two_step", &r)? == 0 {
            return Err(Error::new(ErrorCode::Conflict, "two-step is already on"));
        }
        Ok(())
    }

    async fn enable_two_step(
        &self,
        user: UserId,
        secret_sealed: &str,
        step: i64,
        code_hashes: &[String],
        keep: &str,
        session: NewSession,
        now: i64,
    ) -> Result<u64> {
        if session.user_id != user {
            return Err(invalid(format!(
                "session for user {} given for user {}",
                session.user_id.0, user.0
            )));
        }
        let mut stmts = self.enable_stmts(user, secret_sealed, step, keep, &session, now)?;
        stmts.extend(self.recovery_stmts(user, code_hashes)?);
        match self.batch_guarded("enable_two_step", stmts).await {
            Ok(results) => Self::changes("two_step_enable_others", &results[3]),
            Err(Failure::Guard)
                if !self
                    .proof_holds(user, &session.proof, session.created_at)
                    .await? =>
            {
                Err(proof_gone())
            }
            Err(Failure::Guard) => Err(not_pending()),
            Err(Failure::Error(e)) => Err(e),
        }
    }

    async fn use_two_step_step(&self, user: UserId, step: i64) -> Result<bool> {
        // One conditional write: of two requests with the same code only one changes the row.
        let s = self.stmt(
            "use_two_step_step",
            "UPDATE two_step SET last_step = ? \
             WHERE user_id = ? AND enabled_at IS NOT NULL AND last_step < ?",
            &[int(step)?, bound(user.0), bound(step)],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("use_two_step_step", &r)? > 0)
    }

    async fn use_recovery_code(&self, user: UserId, code_hash: &str) -> Result<bool> {
        let s = self.stmt(
            "use_recovery_code",
            &format!("DELETE FROM two_step_recovery WHERE user_id = ? AND code_hash = ? AND {ON}"),
            &[bound(user.0), text(code_hash), bound(user.0)],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("use_recovery_code", &r)? > 0)
    }

    async fn replace_recovery_codes(&self, user: UserId, code_hashes: &[String]) -> Result<bool> {
        // The guard re-checks "on" inside the batch, so a concurrent turn-off leaves no codes.
        let mut stmts = vec![guard(self, "two_step_on_guard", ON, &[bound(user.0)])?];
        stmts.extend(self.recovery_stmts(user, code_hashes)?);
        match self.batch_guarded("replace_recovery_codes", stmts).await {
            Ok(_) => Ok(true),
            Err(Failure::Guard) => Ok(false),
            Err(Failure::Error(e)) => Err(e),
        }
    }

    async fn disable_two_step(&self, user: UserId) -> Result<bool> {
        let stmts = vec![
            self.stmt(
                "disable_two_step",
                "DELETE FROM two_step WHERE user_id = ? RETURNING enabled_at IS NOT NULL AS was_on",
                &[bound(user.0)],
            )?,
            self.stmt(
                "disable_two_step_codes",
                "DELETE FROM two_step_recovery WHERE user_id = ?",
                &[bound(user.0)],
            )?,
            self.stmt(
                "disable_two_step_challenges",
                "DELETE FROM two_step_challenges WHERE user_id = ?",
                &[bound(user.0)],
            )?,
        ];
        let results = self.batch("disable_two_step", stmts).await?;
        let rows = Self::batch_ints("disable_two_step", &results[0])?;
        Ok(rows
            .first()
            .and_then(|r| r.get("was_on"))
            .is_some_and(|&v| v == 1))
    }

    async fn put_two_step_challenge(&self, hash: &str, challenge: TwoStepChallenge) -> Result<()> {
        // A duplicate hash is a PRIMARY KEY error (Conflict); a missing user an FK error.
        let s = self.stmt(
            "put_two_step_challenge",
            "INSERT INTO two_step_challenges (challenge_hash, user_id, proof, tries, expires_at) \
             VALUES (?, ?, ?, ?, ?)",
            &[
                text(hash),
                int(challenge.user_id.0)?,
                text(&challenge.proof),
                int(i64::from(challenge.tries))?,
                int(challenge.expires_at)?,
            ],
        )?;
        self.exec(s).await.map(drop)
    }

    async fn take_two_step_challenge(
        &self,
        hash: &str,
        now: i64,
    ) -> Result<Option<TwoStepChallenge>> {
        // DELETE ... RETURNING is one atomic statement: of two concurrent takes only one gets
        // the row. Expiry is checked on what came back, so an expired one is deleted too.
        let s = self.stmt(
            "take_two_step_challenge",
            "DELETE FROM two_step_challenges WHERE challenge_hash = ? \
             RETURNING user_id, proof, tries, expires_at",
            &[text(hash)],
        )?;
        let Some(mut r) = self.row(s).await? else {
            return Ok(None);
        };
        let c = TwoStepChallenge {
            user_id: UserId(r.int()?),
            proof: r.text()?,
            tries: count_u32("take_two_step_challenge", r.int()?)?,
            expires_at: r.int()?,
        };
        Ok((c.expires_at > now).then_some(c))
    }

    async fn delete_expired_two_step_challenges(&self, now: i64) -> Result<u64> {
        let s = self.stmt(
            "delete_expired_two_step_challenges",
            "DELETE FROM two_step_challenges WHERE expires_at <= ?",
            &[bound(now)],
        )?;
        let r = self.exec(s).await?;
        Self::changes("delete_expired_two_step_challenges", &r)
    }
}
