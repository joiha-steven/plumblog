//! Two-step sign-in (TOTP, docs/architecture/auth.md): the sealed secret, the last time
//! step used, hashed recovery codes and the pending code step of a sign-in.
//!
//! The store never sees a secret or a code in the clear: the secret arrives sealed, recovery
//! codes and challenges as hashes.

use plumblog_model::{Result, UserId};

use crate::NewSession;

/// Recovery codes made at a time (turning on, or "new recovery codes").
pub const RECOVERY_CODES: usize = 10;
/// Wrong codes one sign-in challenge takes before it is gone (the password is asked again).
pub const CHALLENGE_TRIES: u32 = 5;

/// A user's two-step row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TwoStep {
    /// The secret, sealed by the Worker (never shown again after setup).
    pub secret_sealed: String,
    /// `None` while setup waits for its first code; set once it is on.
    pub enabled_at: Option<i64>,
    /// The last TOTP time step a code was accepted for: a code of this step or an earlier
    /// one is refused (no replay).
    pub last_step: i64,
    /// Recovery codes not used yet.
    pub recovery_left: u32,
}

/// The code step of a sign-in whose password was right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TwoStepChallenge {
    pub user_id: UserId,
    /// The password hash that verified: the session is created with
    /// `Proof::Password(proof)`, so a password change or reset meanwhile voids it.
    pub proof: String,
    /// Wrong codes so far.
    pub tries: u32,
    pub expires_at: i64,
}

#[allow(async_fn_in_trait)]
pub trait TwoStepStore {
    /// `None` if the user never started setup (or it was turned off).
    async fn two_step(&self, user: UserId) -> Result<Option<TwoStep>>;
    /// Stores a pending secret (not on yet), replacing a pending one. `Conflict` if two-step
    /// is already on; `InvalidInput` if the user does not exist.
    async fn start_two_step(&self, user: UserId, secret_sealed: &str, now: i64) -> Result<()>;
    /// Turns two-step on, in one atomic write, only while the row is still pending with
    /// exactly `secret_sealed`: sets `enabled_at = now` and `last_step = step`, replaces the
    /// recovery codes with `code_hashes`, deletes every session of the user and creates
    /// `session` (the caller's rotated one; its `proof` must still hold, else
    /// `Unauthenticated`). Returns how many sessions were deleted other than the one hashed
    /// `keep`. `Conflict` if the row is gone, on, or holds another secret; `InvalidInput` if
    /// `session.user_id` is not `user`. On error nothing changed.
    #[expect(clippy::too_many_arguments, reason = "the parts of one atomic turn-on")]
    async fn enable_two_step(
        &self,
        user: UserId,
        secret_sealed: &str,
        step: i64,
        code_hashes: &[String],
        keep: &str,
        session: NewSession,
        now: i64,
    ) -> Result<u64>;
    /// Records that a code of `step` was used: one conditional write, true only if two-step
    /// is on and `step > last_step`. False means the step was used already (or it is off).
    async fn use_two_step_step(&self, user: UserId, step: i64) -> Result<bool>;
    /// Deletes this recovery code of a user whose two-step is on; true if it existed.
    async fn use_recovery_code(&self, user: UserId, code_hash: &str) -> Result<bool>;
    /// Replaces every recovery code while two-step is on; false (nothing written) if off.
    async fn replace_recovery_codes(&self, user: UserId, code_hashes: &[String]) -> Result<bool>;
    /// Deletes the row, the recovery codes and the user's sign-in challenges; true if two-step
    /// was on (a pending row is deleted too, but gives false).
    async fn disable_two_step(&self, user: UserId) -> Result<bool>;
    /// `Conflict` if the hash exists; `InvalidInput` if the user does not exist. A user's
    /// challenges go when the user is deleted or two-step is turned off.
    async fn put_two_step_challenge(&self, hash: &str, challenge: TwoStepChallenge) -> Result<()>;
    /// Single use: atomically deletes the challenge and returns it if still valid
    /// (`expires_at > now`); an expired one is deleted too and gives `None`; a second take
    /// gives `None`.
    async fn take_two_step_challenge(
        &self,
        hash: &str,
        now: i64,
    ) -> Result<Option<TwoStepChallenge>>;
    /// Deletes challenges with `expires_at <= now`; returns how many.
    async fn delete_expired_two_step_challenges(&self, now: i64) -> Result<u64>;
}
