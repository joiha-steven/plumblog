//! Sign-in records: sessions, passkeys, API tokens and invites. Only hashes of secrets.

use plumblog_model::{Result, Role, TokenScope, UserId};

use crate::NewUser;

/// A row of `sessions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: i64,
    pub token_hash: String,
    pub user_id: UserId,
    pub created_at: i64,
    pub expires_at: i64,
}

/// What the request that creates a credential authenticated with. The write happens only
/// if it still holds for the credential's user at that moment, in the same atomic write: a
/// request that checked its credential before `blog admin reset` (or a password change) and
/// writes after it creates nothing. Otherwise `Unauthenticated`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proof {
    /// The session cookie's hash: that session of the user still exists.
    Session(String),
    /// The password hash that verified: still the user's `password_hash`.
    Password(String),
    /// The passkey (row id) that signed in: still the user's.
    Passkey(i64),
    /// An owner reset code's hash: still stored, bound to the user, unexpired at the
    /// credential's `created_at`.
    ResetCode(String),
    /// No check: seeding test data only, absent from the Worker's build.
    #[cfg(any(test, feature = "contract"))]
    Unchecked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSession {
    pub token_hash: String,
    pub user_id: UserId,
    pub created_at: i64,
    pub expires_at: i64,
    pub proof: Proof,
}

/// A row of `passkeys`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passkey {
    pub id: i64,
    pub user_id: UserId,
    pub credential_id: String,
    pub public_key: String,
    pub sign_count: i64,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPasskey {
    pub user_id: UserId,
    pub credential_id: String,
    pub public_key: String,
    pub sign_count: i64,
    pub name: String,
    pub created_at: i64,
    pub proof: Proof,
}

/// A row of `api_tokens`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiToken {
    pub id: i64,
    pub user_id: UserId,
    pub name: String,
    pub token_hash: String,
    pub scope: TokenScope,
    pub created_at: i64,
    /// `None` = never expires.
    pub expires_at: Option<i64>,
    /// `None` = active.
    pub revoked_at: Option<i64>,
}

/// What [`TokenStore::lookup_token`] found. The refusals are told apart because only some of
/// them are final: a caller may remember those, never the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenLookup {
    Valid(ApiToken),
    /// No row with that hash. Secrets are made server-side, so a hash nobody was given never
    /// becomes a token (short of restoring the database).
    Unknown,
    /// Final: nothing clears `revoked_at`.
    Revoked,
    /// Final: `expires_at` is never moved.
    Expired,
    /// Not revoked or expired, but its user is disabled or gone. Reversible in principle
    /// (re-enabling), so never final.
    UserInactive,
}

impl TokenLookup {
    /// From a row and whether its user is active, at `now`; the one place the order of the
    /// reasons is decided, for every store.
    #[must_use]
    pub fn of(row: Option<ApiToken>, user_active: bool, now: i64) -> Self {
        match row {
            None => Self::Unknown,
            Some(t) if t.revoked_at.is_some() => Self::Revoked,
            Some(t) if t.expires_at.is_some_and(|e| e <= now) => Self::Expired,
            Some(_) if !user_active => Self::UserInactive,
            Some(t) => Self::Valid(t),
        }
    }

    /// A refusal no write in the product can undo.
    #[must_use]
    pub fn is_final_refusal(&self) -> bool {
        matches!(self, Self::Unknown | Self::Revoked | Self::Expired)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewToken {
    pub user_id: UserId,
    pub name: String,
    pub token_hash: String,
    pub scope: TokenScope,
    pub created_at: i64,
    pub expires_at: Option<i64>,
    pub proof: Proof,
}

/// A row of `invites`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    pub id: i64,
    pub code_hash: String,
    pub role: Role,
    pub created_by: UserId,
    pub created_at: i64,
    pub expires_at: i64,
    pub used_at: Option<i64>,
    /// `None` while unused, or once the user who accepted it is deleted.
    pub used_by: Option<UserId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewInvite {
    pub code_hash: String,
    pub role: Role,
    pub created_by: UserId,
    pub created_at: i64,
    pub expires_at: i64,
    /// What the creator's request authenticated with (checked for `created_by`).
    pub proof: Proof,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait SessionStore {
    /// `Unauthenticated` if `session.proof` no longer holds ([`Proof`]); `Conflict` on a
    /// duplicate hash; `InvalidInput` if the user does not exist.
    async fn create_session(&self, session: NewSession) -> Result<i64>;
    /// `None` if absent, expired (`expires_at <= now`) or its user is disabled.
    async fn find_session(&self, token_hash: &str, now: i64) -> Result<Option<Session>>;
    /// Sets `expires_at` of a session that is still valid at `now` (one write, same token).
    /// Returns whether one was renewed: an absent or already expired session is not revived.
    async fn renew_session(&self, token_hash: &str, expires_at: i64, now: i64) -> Result<bool>;
    /// Absent hash is Ok (signing out twice is harmless).
    async fn delete_session(&self, token_hash: &str) -> Result<()>;
    /// Returns how many were deleted.
    async fn delete_user_sessions(&self, user: UserId) -> Result<u64>;
    /// Deletes up to `limit` sessions with `expires_at <= now`, those that expired first;
    /// returns how many. Bounded, so a backlog drains over later runs.
    async fn delete_expired_sessions(&self, now: i64, limit: u32) -> Result<u64>;
    /// Deletes every session of `user` except the one hashed `keep` ("sign out other
    /// sessions"); returns how many.
    async fn delete_other_sessions(&self, user: UserId, keep: &str) -> Result<u64>;
}

#[allow(async_fn_in_trait)]
pub trait PasskeyStore {
    /// `Unauthenticated` if `passkey.proof` no longer holds ([`Proof`]); `Conflict` on a
    /// duplicate credential id; `InvalidInput` if the user does not exist.
    async fn add_passkey(&self, passkey: NewPasskey) -> Result<i64>;
    async fn find_passkey(&self, credential_id: &str) -> Result<Option<Passkey>>;
    /// Ordered by id.
    async fn list_passkeys(&self, user: UserId) -> Result<Vec<Passkey>>;
    /// Returns whether the counter is acceptable: `sign_count` above the stored one, or both
    /// 0 (authenticators without a counter always send 0). If so, records the sign-in:
    /// `sign_count` and `last_used_at = at`. If not, writes nothing (the counter never goes
    /// back); `false` hints at a cloned authenticator and the caller must refuse. `NotFound`.
    async fn touch_passkey(&self, id: i64, sign_count: i64, at: i64) -> Result<bool>;
    /// `NotFound`.
    async fn delete_passkey(&self, id: i64) -> Result<()>;
    /// Deletes passkey `id` of `user`, in one atomic write. `NotFound` if it is not that
    /// user's; `Conflict` if the user has no password and it is their only passkey (removing it
    /// would lock the account out). The check runs inside the write, so two removals racing
    /// for an account's last two passkeys cannot both succeed.
    async fn delete_own_passkey(&self, user: UserId, id: i64) -> Result<()>;
}

#[allow(async_fn_in_trait)]
pub trait TokenStore {
    /// `Unauthenticated` if `token.proof` no longer holds ([`Proof`]); `Conflict` on a
    /// duplicate hash; `InvalidInput` if the user does not exist.
    async fn create_token(&self, token: NewToken) -> Result<i64>;
    /// The token for `token_hash`, or why it does not authenticate, in one indexed read.
    /// Disabling a user also revokes their tokens ([`crate::UserStore::set_disabled`]).
    async fn lookup_token(&self, token_hash: &str, now: i64) -> Result<TokenLookup>;
    /// `None` if absent, revoked, expired (`expires_at <= now`) or its user is disabled.
    async fn find_token(&self, token_hash: &str, now: i64) -> Result<Option<ApiToken>> {
        Ok(match self.lookup_token(token_hash, now).await? {
            TokenLookup::Valid(t) => Some(t),
            _ => None,
        })
    }
    /// All of a user's tokens, revoked and expired included, ordered by id.
    async fn list_tokens(&self, user: UserId) -> Result<Vec<ApiToken>>;
    /// `NotFound`. Revoking twice keeps the first time.
    async fn revoke_token(&self, id: i64, at: i64) -> Result<()>;
}

#[allow(async_fn_in_trait)]
pub trait InviteStore {
    /// `Unauthenticated` if `invite.proof` no longer holds for `created_by` ([`Proof`]);
    /// then `Forbidden` unless the creator is still an active owner (both checked inside the
    /// write, as [`crate::Admin`]; `Proof::Unchecked` skips both); `Conflict` on a duplicate
    /// hash; `InvalidInput` if the creator does not exist.
    async fn create_invite(&self, invite: NewInvite) -> Result<i64>;
    /// Newest first (`created_at` DESC, id DESC), used ones included.
    async fn list_invites(&self) -> Result<Vec<Invite>>;
    /// Unused ones only (`used_at` NULL, expired included), in the same order, at most
    /// `limit`: the filter and bound are in the query, so used invites are never read.
    async fn list_unused_invites(&self, limit: u32) -> Result<Vec<Invite>>;
    /// Deletes an unused invite in one conditional write, `by` checked in it as
    /// [`crate::Admin`]. `NotFound` if absent or used: a used invite is the record of how its
    /// user joined.
    async fn delete_invite(&self, by: &crate::Admin, id: i64, now: i64) -> Result<()>;
    /// One atomic write: the invite must exist, be unused, have `expires_at > now` and a
    /// creator who is still an active owner, else `InviteInvalid`. Creates the user with the invite's role (`user.role` is ignored) and
    /// marks the invite `used_at = now`, `used_by = <new id>`. A login or slug `Conflict`
    /// leaves the invite unused.
    async fn accept_invite(&self, code_hash: &str, user: NewUser, now: i64) -> Result<UserId>;
    /// The role of the usable invite with this hash (the same conditions as [`Self::accept_invite`]),
    /// or `None`. A read before the accept: an invite's role never changes, so it cannot go stale.
    async fn invite_role(&self, code_hash: &str, now: i64) -> Result<Option<plumblog_model::Role>>;
}
