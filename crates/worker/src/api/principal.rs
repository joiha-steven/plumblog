//! Who is asking. One place turns request credentials into a [`Principal`]; routes only ask
//! it for a user or a permission. An `Authorization` header means an API token and nothing
//! else: the cookie is then ignored entirely (not read, renewed or cleared).

use plumblog_auth::api_token::{self, ApiTokenSecret};
use plumblog_auth::session::{self, SessionToken};
use plumblog_model::{Error, ErrorCode, Permission, Result, TokenScope};
use plumblog_store::{Proof, SessionStore, TokenLookup, TokenStore, User, UserStore};
use plumblog_syslog::{Event, EventKind};
use worker::Request;

use super::Ctx;

pub enum Principal {
    Anonymous {
        /// Hash of a session cookie that was sent but did not resolve (expired, ended,
        /// disabled user), so sign-in can delete the stale row.
        stale_hash: Option<String>,
    },
    Session {
        user: User,
        token_hash: String,
        /// The demo role (`super::demo`): `user` reads as an owner; every write is refused
        /// in the router before a route runs.
        demo: bool,
    },
    /// `Authorization: Bearer plb_...`. Acts with `scope` capped by the user's current role.
    Token {
        user: User,
        token_id: i64,
        name: String,
        scope: TokenScope,
    },
}

impl Principal {
    /// True for the demo role.
    #[must_use]
    pub fn is_demo(&self) -> bool {
        matches!(self, Self::Session { demo: true, .. })
    }

    /// The signed-in user. A media-clean token is refused here, so every route that needs a
    /// caller refuses it unless it asks [`Self::media_clean_user`] instead.
    ///
    /// # Errors
    ///
    /// `Unauthenticated` for anonymous requests, `Forbidden` for a media-clean token.
    pub fn user(&self) -> Result<&User> {
        match self {
            Self::Token {
                scope: TokenScope::MediaClean,
                name,
                ..
            } => Err(Error::new(
                ErrorCode::Forbidden,
                format!(
                    "API token {name:?}: media_clean scope reaches only the media clean routes"
                ),
            )),
            Self::Session { user, .. } | Self::Token { user, .. } => Ok(user),
            Self::Anonymous { .. } => {
                Err(Error::new(ErrorCode::Unauthenticated, "no valid session"))
            }
        }
    }

    /// Whoever is signed in, a media-clean token included: what a write is counted against
    /// and logged as, never an access check.
    pub(crate) fn caller(&self) -> Option<&User> {
        match self {
            Self::Session { user, .. } | Self::Token { user, .. } => Some(user),
            Self::Anonymous { .. } => None,
        }
    }

    /// The caller of a media-clean route ([`plumblog_model::api::MEDIA_CLEAN_ROUTES`]): a
    /// session or token holding `settings.manage`, or a media-clean token of a user who is an
    /// owner right now (a demoted owner's token stops working, as an owner token would).
    ///
    /// # Errors
    ///
    /// `Unauthenticated` for anonymous requests, `Forbidden` otherwise.
    pub fn media_clean_user(&self) -> Result<&User> {
        match self {
            Self::Token {
                user,
                scope: TokenScope::MediaClean,
                name,
                ..
            } => {
                if user.role.can(Permission::ManageSettings) {
                    Ok(user)
                } else {
                    Err(Error::new(
                        ErrorCode::Forbidden,
                        format!("API token {name:?}: media_clean scope of a {:?}", user.role),
                    ))
                }
            }
            _ => self.require(Permission::ManageSettings),
        }
    }

    /// The signed-in user of a browser session. Account and token management (every
    /// `/api/auth/*` route) is session only, so a leaked token cannot mint tokens, change the
    /// password or add a passkey.
    ///
    /// # Errors
    ///
    /// `Unauthenticated` for anonymous requests, `Forbidden` for an API token.
    pub fn session_user(&self) -> Result<&User> {
        match self {
            Self::Session { user, .. } => Ok(user),
            Self::Token { name, .. } => Err(Error::new(
                ErrorCode::Forbidden,
                format!("API token {name:?}: session-only route"),
            )),
            Self::Anonymous { .. } => self.user(),
        }
    }

    /// Any signed-in user, a read-scope token included: for routes that only read.
    ///
    /// # Errors
    ///
    /// `Unauthenticated` for anonymous requests.
    pub fn require_read(&self) -> Result<&User> {
        self.user()
    }

    /// The signed-in user, if their role (or the token's effective scope) holds `permission`.
    ///
    /// # Errors
    ///
    /// `Unauthenticated` for anonymous requests, `Forbidden` when the role or scope lacks it.
    pub fn require(&self, permission: Permission) -> Result<&User> {
        let user = self.user()?;
        match self {
            Self::Token { scope, .. } => {
                plumblog_auth::require_token(*scope, user.role, permission)?;
            }
            _ => plumblog_auth::require(user.role, permission)?,
        }
        Ok(user)
    }

    /// A system log event by this principal, saying how it acted: `via` = `session` or
    /// `token`, and for a token `client` = its name and id (names need not be unique; its own
    /// field, as "token <name>" in one value would be redacted as a secret).
    pub fn event(&self, ctx: &Ctx, kind: EventKind) -> Event {
        let actor = self.caller().map(|u| u.id);
        let e = ctx.event(kind, actor);
        match self {
            Self::Token { name, token_id, .. } => e
                .field("via", "token")
                .field("client", &format!("{name} #{token_id}")),
            Self::Session { .. } => e.field("via", "session"),
            Self::Anonymous { .. } => e,
        }
    }

    /// What this session request writes a new credential with ([`Proof::Session`]).
    ///
    /// # Errors
    ///
    /// As [`Self::session_user`].
    pub fn session_proof(&self) -> Result<Proof> {
        self.session_user()?;
        self.session_hash()
            .map(|h| Proof::Session(h.to_owned()))
            .ok_or_else(|| Error::new(ErrorCode::Unauthenticated, "no valid session"))
    }

    /// Hash of the session this request came with (valid or stale), for rotation.
    #[must_use]
    pub fn session_hash(&self) -> Option<&str> {
        match self {
            Self::Session { token_hash, .. } => Some(token_hash),
            Self::Anonymous { stale_hash } => stale_hash.as_deref(),
            Self::Token { .. } => None,
        }
    }
}

/// True when the request carries an `Authorization` header: it is then an API token request
/// (no `Origin` check, cookie ignored), valid or not.
#[must_use]
pub fn has_authorization(req: &Request) -> bool {
    req.headers().has("authorization").unwrap_or(false)
}

/// Resolves the principal and the `Set-Cookie` the gate wants to send: a renewal when less
/// than half the session lifetime remains, or a clearing cookie for a session that no longer
/// resolves. Never a cookie for a token request.
///
/// # Errors
///
/// `Unauthenticated` for an `Authorization` header that is not a valid, live API token;
/// storage and crypto errors pass through.
pub async fn resolve(ctx: &Ctx, req: &Request) -> Result<(Principal, Option<String>)> {
    resolve_with(ctx, req, true).await
}

/// [`resolve`] without any write and without a cookie: a session near its end is not
/// renewed, a dead one not cleared. For public answers that must cost no D1 write and set
/// no cookie (`/media/...`); the next `/api/` or admin request renews the session.
///
/// # Errors
///
/// As [`resolve`].
pub async fn resolve_read_only(ctx: &Ctx, req: &Request) -> Result<Principal> {
    resolve_with(ctx, req, false).await.map(|(p, _)| p)
}

async fn resolve_with(
    ctx: &Ctx,
    req: &Request,
    renew: bool,
) -> Result<(Principal, Option<String>)> {
    let header = |name: &str| req.headers().get(name).ok().flatten();
    if has_authorization(req) {
        let value = header("authorization").unwrap_or_default();
        return Ok((from_api_token(ctx, &value).await?, None));
    }
    let anonymous = Principal::Anonymous { stale_hash: None };
    let Some(cookies) = header("cookie") else {
        return Ok((anonymous, None));
    };
    if !cookies.contains(session::COOKIE_NAME) {
        return Ok((anonymous, None));
    }
    let Some(token) = session::token_from_cookie_header(&cookies) else {
        // Present but malformed or sent twice: never guess; tell the browser to drop it.
        worker::console_warn!(
            "[{}] session cookie malformed or duplicated",
            ctx.request_id.as_str()
        );
        return Ok((anonymous, Some(session::clear_cookie())));
    };
    from_token(ctx, &token, renew).await
}

/// The token principal for an `Authorization` value: one indexed read for the token and one
/// for the user's current role. No write: tokens record no last use. A hash this isolate saw
/// refused for good in the last [`refused::TTL_MS`] is refused again with no read (#237).
async fn from_api_token(ctx: &Ctx, value: &str) -> Result<Principal> {
    let unauthenticated = |why: &str| Error::new(ErrorCode::Unauthenticated, why.to_owned());
    // Never echo the header: it may be a real token with a typo.
    let secret = ApiTokenSecret::from_authorization(value)
        .ok_or_else(|| unauthenticated("Authorization: not `Bearer plb_<43 base64url>`"))?;
    let hash = api_token::hash_token(&ctx.crypto, &secret).await?;
    if refused::contains(&hash, ctx.now) {
        return Err(unauthenticated(
            "API token unknown, revoked or expired (refused from this isolate's cache, no D1 read)",
        ));
    }
    let lookup = ctx.store.lookup_token(&hash, ctx.now).await?;
    // Only final refusals are remembered: a disabled user can be re-enabled, and no other
    // isolate could be told to forget the hash.
    if lookup.is_final_refusal() {
        refused::insert(&hash, ctx.now);
    }
    let found = match lookup {
        TokenLookup::Valid(t) => t,
        TokenLookup::Unknown => return Err(unauthenticated("API token unknown")),
        TokenLookup::Revoked => return Err(unauthenticated("API token revoked")),
        TokenLookup::Expired => return Err(unauthenticated("API token expired")),
        TokenLookup::UserInactive => return Err(unauthenticated("API token user disabled")),
    };
    let user = match ctx.store.get_user(found.user_id).await {
        Ok(u) => u,
        Err(e) if e.code == ErrorCode::UserNotFound => {
            return Err(unauthenticated("API token user deleted"));
        }
        Err(e) => return Err(e),
    };
    // Disabled between the two reads.
    if user.disabled_at.is_some() {
        return Err(unauthenticated("API token user disabled"));
    }
    // The demo account holds no token: one made while the flag was off must not write on
    // /api/v1 or /mcp, now or after the flag comes back (docs/decisions/2026-12-06-demo-mode.md).
    if super::demo::is_login(&user) {
        return Err(Error::new(
            ErrorCode::DemoReadOnly,
            "demo account: API tokens are refused",
        ));
    }
    Ok(Principal::Token {
        user,
        token_id: found.id,
        name: found.name,
        scope: found.scope,
    })
}

async fn from_token(
    ctx: &Ctx,
    token: &SessionToken,
    renew: bool,
) -> Result<(Principal, Option<String>)> {
    let hash = session::hash_token(&ctx.crypto, token).await?;
    let Some(found) = ctx.store.find_session(&hash, ctx.now).await? else {
        let p = Principal::Anonymous {
            stale_hash: Some(hash),
        };
        return Ok((p, Some(session::clear_cookie())));
    };
    let user = match ctx.store.get_user(found.user_id).await {
        Ok(u) => Some(u),
        // Deleted between the two reads: the session is gone with it.
        Err(e) if e.code == ErrorCode::UserNotFound => None,
        Err(e) => return Err(e),
    };
    let Some(user) = user.filter(|u| u.disabled_at.is_none()) else {
        // find_session already filters disabled users; a second check costs nothing.
        let p = Principal::Anonymous {
            stale_hash: Some(hash),
        };
        return Ok((p, Some(session::clear_cookie())));
    };
    let mut cookie = None;
    if renew && session::needs_renewal(found.created_at, found.expires_at, ctx.now) {
        let expires = session::renewed_expiry(found.created_at, ctx.now);
        match ctx.store.renew_session(&hash, expires, ctx.now).await {
            Ok(true) => cookie = Some(session::set_cookie(token, expires, ctx.now)),
            // Ended between the read and the write (sign-out elsewhere): it stays valid for
            // this request only, as the read said.
            Ok(false) => {}
            // The session is still valid for its remaining time; renewing can wait.
            Err(e) => {
                worker::console_error!("[{}] session renewal failed: {e}", ctx.request_id.as_str());
            }
        }
    }
    let on = super::demo::enabled(&ctx.env);
    // The flag is off: the demo account does not exist, whatever session it holds.
    if !on && super::demo::is_login(&user) {
        return Ok((
            Principal::Anonymous {
                stale_hash: Some(hash),
            },
            Some(session::clear_cookie()),
        ));
    }
    let (user, demo) = super::demo::elevate(on, user);
    Ok((
        Principal::Session {
            user,
            token_hash: hash,
            demo,
        },
        cookie,
    ))
}

/// Hashes of API tokens refused for good (unknown, revoked, expired), per isolate, so a
/// client repeating a bad token costs no D1 read. Only refusals are kept: a valid token is
/// read every time, so a revocation counts from the next request. A Worker isolate runs one
/// thread, so a thread-local is the whole isolate.
mod refused {
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Long enough to absorb a client retrying in a loop; short enough that the one way an
    /// unknown hash can turn valid (an operator restoring the database to a time the token
    /// existed) is honoured within a minute, without a redeploy.
    pub const TTL_MS: i64 = 60_000;
    /// At most this many hashes (64 hex characters each, about 100 KB in all). When full,
    /// expired entries go first, then everything: memory stays bounded, and a flood of
    /// distinct tokens costs only the reads it would cost with no cache.
    pub const MAX: usize = 1024;

    #[derive(Default)]
    pub struct Cache {
        /// Hash -> time (ms) the entry stops counting.
        until: HashMap<String, i64>,
    }

    impl Cache {
        pub fn contains(&mut self, hash: &str, now: i64) -> bool {
            match self.until.get(hash) {
                Some(&until) if now < until => true,
                Some(_) => {
                    self.until.remove(hash);
                    false
                }
                None => false,
            }
        }

        pub fn insert(&mut self, hash: &str, now: i64) {
            if self.until.len() >= MAX && !self.until.contains_key(hash) {
                self.until.retain(|_, until| now < *until);
                if self.until.len() >= MAX {
                    self.until.clear();
                }
            }
            self.until
                .insert(hash.to_owned(), now.saturating_add(TTL_MS));
        }

        #[cfg(test)]
        pub fn len(&self) -> usize {
            self.until.len()
        }
    }

    thread_local! {
        static CACHE: RefCell<Cache> = RefCell::default();
    }

    pub fn contains(hash: &str, now: i64) -> bool {
        CACHE.with_borrow_mut(|c| c.contains(hash, now))
    }

    pub fn insert(hash: &str, now: i64) {
        CACHE.with_borrow_mut(|c| c.insert(hash, now));
    }
}

#[cfg(test)]
mod tests {
    use super::refused::{Cache, MAX, TTL_MS};
    use plumblog_model::{TokenScope, UserId};
    use plumblog_store::{ApiToken, TokenLookup};

    const T0: i64 = 1_000_000;

    /// `MAX` entries, entry `i` counting until `until(i)`.
    fn full(until: impl Fn(usize) -> i64) -> Cache {
        let mut c = Cache::default();
        for i in 0..MAX {
            c.insert(&format!("h{i}"), until(i) - TTL_MS);
        }
        c
    }

    #[test]
    fn a_refusal_counts_for_the_ttl_then_expires() {
        let mut c = Cache::default();
        assert!(!c.contains("h", T0));
        c.insert("h", T0);
        assert!(c.contains("h", T0));
        assert!(c.contains("h", T0 + TTL_MS - 1));
        assert!(!c.contains("h", T0 + TTL_MS));
        // An expired entry is dropped when looked at.
        assert_eq!(c.len(), 0);
    }

    #[test]
    fn never_more_than_max_entries() {
        // Full of live entries: the next one clears them all.
        let mut c = full(|_| T0 + TTL_MS);
        assert_eq!(c.len(), MAX);
        c.insert("new", T0);
        assert_eq!(c.len(), 1);
        assert!(c.contains("new", T0));
        assert!(!c.contains("h0", T0));
        // Full, half expired: only those go.
        let mut c = full(|i| if i % 2 == 0 { T0 } else { T0 + TTL_MS });
        c.insert("new", T0);
        assert_eq!(c.len(), MAX / 2 + 1);
        assert!(c.contains("h1", T0));
        assert!(!c.contains("h0", T0));
        // Refreshing a hash already there evicts nothing.
        let mut c = full(|_| T0 + TTL_MS);
        c.insert("h3", T0);
        assert_eq!(c.len(), MAX);
    }

    #[test]
    fn only_final_refusals_are_cached() {
        let t = |revoked_at, expires_at| {
            Some(ApiToken {
                id: 1,
                user_id: UserId(1),
                name: "t".into(),
                token_hash: "h".into(),
                scope: TokenScope::Writer,
                created_at: 0,
                expires_at,
                revoked_at,
            })
        };
        let cases = [
            (TokenLookup::of(None, false, T0), "Unknown", true),
            (TokenLookup::of(t(Some(1), None), true, T0), "Revoked", true),
            (
                TokenLookup::of(t(None, Some(T0)), true, T0),
                "Expired",
                true,
            ),
            // Revoked or expired wins over a disabled user: final either way.
            (
                TokenLookup::of(t(Some(1), None), false, T0),
                "Revoked",
                true,
            ),
            (
                TokenLookup::of(t(None, Some(1)), false, T0),
                "Expired",
                true,
            ),
            (
                TokenLookup::of(t(None, None), false, T0),
                "UserInactive",
                false,
            ),
            (
                TokenLookup::of(t(None, Some(T0 + 1)), true, T0),
                "Valid",
                false,
            ),
        ];
        for (lookup, kind, cached) in cases {
            assert!(
                format!("{lookup:?}").starts_with(kind),
                "{lookup:?} is not {kind}"
            );
            assert_eq!(lookup.is_final_refusal(), cached, "{lookup:?}");
        }
    }
}
