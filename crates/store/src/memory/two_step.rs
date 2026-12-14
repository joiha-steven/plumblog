use plumblog_model::{Result, UserId};

use super::{MemoryStore, State, conflict, count, invalid, next_rowid};
use crate::{NewSession, Session, TwoStep, TwoStepChallenge, TwoStepStore};

/// A `two_step` row.
#[derive(Clone, Debug)]
pub(super) struct Row {
    secret_sealed: String,
    enabled_at: Option<i64>,
    last_step: i64,
}

impl State {
    /// As D1's ON DELETE CASCADE from `users`, and `disable_two_step`.
    pub(super) fn drop_two_step(&mut self, user: UserId) -> Option<Row> {
        self.two_step_recovery.retain(|(u, _)| *u != user);
        self.two_step_challenges.retain(|_, c| c.user_id != user);
        self.two_step.remove(&user)
    }

    fn two_step_on(&self, user: UserId) -> bool {
        self.two_step
            .get(&user)
            .is_some_and(|r| r.enabled_at.is_some())
    }

    /// The user's codes become exactly `code_hashes`; a repeated hash is the PRIMARY KEY's
    /// `Conflict`, as in D1.
    fn set_recovery_codes(&mut self, user: UserId, code_hashes: &[String]) -> Result<()> {
        self.two_step_recovery.retain(|(u, _)| *u != user);
        for h in code_hashes {
            if !self.two_step_recovery.insert((user, h.clone())) {
                return Err(conflict("recovery code hash repeated"));
            }
        }
        Ok(())
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl TwoStepStore for MemoryStore {
    async fn two_step(&self, user: UserId) -> Result<Option<TwoStep>> {
        Ok(self.read(|s| {
            s.two_step.get(&user).map(|r| TwoStep {
                secret_sealed: r.secret_sealed.clone(),
                enabled_at: r.enabled_at,
                last_step: r.last_step,
                recovery_left: u32::try_from(
                    s.two_step_recovery
                        .iter()
                        .filter(|(u, _)| *u == user)
                        .count(),
                )
                .unwrap_or(u32::MAX),
            })
        }))
    }

    async fn start_two_step(&self, user: UserId, secret_sealed: &str, _now: i64) -> Result<()> {
        self.write(|s| {
            if !s.user_exists(user) {
                return Err(invalid(format!("user {} does not exist", user.0)));
            }
            if s.two_step_on(user) {
                return Err(conflict("two-step is already on"));
            }
            s.two_step.insert(
                user,
                Row {
                    secret_sealed: secret_sealed.to_owned(),
                    enabled_at: None,
                    last_step: 0,
                },
            );
            Ok(())
        })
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
        self.write(|s| {
            s.require_proof(user, &session.proof, session.created_at)?;
            let pending = s
                .two_step
                .get(&user)
                .is_some_and(|r| r.enabled_at.is_none() && r.secret_sealed == secret_sealed);
            if !pending {
                return Err(conflict(
                    "two-step setup is gone, already on, or holds another secret",
                ));
            }
            let others = s
                .sessions
                .values()
                .filter(|x| x.user_id == user && x.token_hash != keep)
                .count();
            s.sessions.retain(|_, x| x.user_id != user);
            if s.sessions
                .values()
                .any(|x| x.token_hash == session.token_hash)
            {
                return Err(conflict("session token hash already exists"));
            }
            s.set_recovery_codes(user, code_hashes)?;
            if let Some(r) = s.two_step.get_mut(&user) {
                r.enabled_at = Some(now);
                r.last_step = step;
            }
            let id = next_rowid(&s.sessions);
            s.sessions.insert(
                id,
                Session {
                    id,
                    token_hash: session.token_hash,
                    user_id: user,
                    created_at: session.created_at,
                    expires_at: session.expires_at,
                },
            );
            Ok(count(others))
        })
    }

    async fn use_two_step_step(&self, user: UserId, step: i64) -> Result<bool> {
        self.write(|s| {
            let Some(r) = s.two_step.get_mut(&user) else {
                return Ok(false);
            };
            if r.enabled_at.is_none() || step <= r.last_step {
                return Ok(false);
            }
            r.last_step = step;
            Ok(true)
        })
    }

    async fn use_recovery_code(&self, user: UserId, code_hash: &str) -> Result<bool> {
        self.write(|s| {
            Ok(s.two_step_on(user) && s.two_step_recovery.remove(&(user, code_hash.to_owned())))
        })
    }

    async fn replace_recovery_codes(&self, user: UserId, code_hashes: &[String]) -> Result<bool> {
        self.write(|s| {
            if !s.two_step_on(user) {
                return Ok(false);
            }
            s.set_recovery_codes(user, code_hashes)?;
            Ok(true)
        })
    }

    async fn disable_two_step(&self, user: UserId) -> Result<bool> {
        self.write(|s| {
            Ok(s.drop_two_step(user)
                .is_some_and(|r| r.enabled_at.is_some()))
        })
    }

    async fn put_two_step_challenge(&self, hash: &str, challenge: TwoStepChallenge) -> Result<()> {
        self.write(|s| {
            if s.two_step_challenges.contains_key(hash) {
                return Err(conflict("challenge hash already exists"));
            }
            if !s.user_exists(challenge.user_id) {
                return Err(invalid(format!(
                    "user {} does not exist",
                    challenge.user_id.0
                )));
            }
            s.two_step_challenges.insert(hash.to_owned(), challenge);
            Ok(())
        })
    }

    async fn take_two_step_challenge(
        &self,
        hash: &str,
        now: i64,
    ) -> Result<Option<TwoStepChallenge>> {
        self.write(|s| {
            Ok(s.two_step_challenges
                .remove(hash)
                .filter(|c| c.expires_at > now))
        })
    }

    async fn delete_expired_two_step_challenges(&self, now: i64) -> Result<u64> {
        self.write(|s| {
            let before = s.two_step_challenges.len();
            s.two_step_challenges.retain(|_, c| c.expires_at > now);
            Ok(count(before - s.two_step_challenges.len()))
        })
    }
}
