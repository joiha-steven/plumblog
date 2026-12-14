//! `/api/auth/*`: setup, owner reset, password sign-in, sign-out, invites, own password and profile.
//! Request bodies carry the browser-stretched password (`web/admin/src/auth/stretch.ts`), never the
//! password itself.

use plumblog_auth::password::{
    self, STRETCH_ITERATIONS, STRETCHED_LEN, dummy_verify, hash_password, verify_password,
};
use plumblog_auth::{Crypto, base64url, constant_time_eq, session};
use plumblog_model::{Error, ErrorCode, Result, Role, UserId};
use plumblog_store::{
    InviteStore, NewSession, NewUser, OWNER_RESET_EXPIRES_KEY, OWNER_RESET_HASH_KEY,
    OWNER_RESET_USER_KEY, ProfileUpdate, Proof, SETUP_CODE_HASH_KEY, SITE_ID_KEY, SessionStore,
    SettingsStore, SetupStore, User, UserStore, setup_hash_json,
};
use plumblog_syslog::EventKind;

use super::body::{Fields, Out, json_string, object, quote};
use super::limit::{self, Keys};
use super::{Ctx, Principal, Reply, demo, fields, passkey};

mod first_run;
pub mod two_step;
mod two_step_codes;
mod two_step_lock;
mod two_step_login;
mod two_step_qr;

/// Random bytes in a new site id (base64url, 22 characters).
const SITE_ID_BYTES: usize = 16;

fn user_json(u: &User) -> String {
    object(&[
        ("id", Out::Int(u.id.0)),
        ("login", Out::Str(u.login.clone())),
        ("slug", Out::Str(u.slug.clone())),
        ("display_name", Out::Str(u.display_name.clone())),
        ("bio", Out::Str(u.bio.clone())),
        ("role", Out::Str(u.role.as_str().to_owned())),
    ])
}

fn user_reply(status: u16, u: &User) -> Reply {
    Reply::json(status, object(&[("user", Out::Raw(user_json(u)))]))
}

fn wrong_credentials(detail: &str) -> Error {
    Error::new(ErrorCode::InvalidCredentials, detail)
}

/// SHA-256 hex of a one-time code (setup, invite): only hashes are stored.
async fn code_hash(ctx: &Ctx, code: &str) -> Result<String> {
    if code.is_empty() {
        return Err(Error::new(ErrorCode::InvalidInput, "code is required"));
    }
    Ok(base64url::hex(&ctx.crypto.sha256(code.as_bytes()).await?))
}

/// The site id, created on first use. Public: the browser needs it to stretch a password
/// before anyone is signed in.
async fn site_id(ctx: &Ctx) -> Result<String> {
    let stored = if let Some(v) = ctx.store.get_setting(SITE_ID_KEY).await? {
        v
    } else {
        let mut b = [0u8; SITE_ID_BYTES];
        ctx.crypto.random_bytes(&mut b)?;
        let fresh = quote(&base64url::encode(&b));
        ctx.store.ensure_site_id(&fresh, ctx.now).await?
    };
    json_string(&stored).ok_or_else(|| {
        Error::new(
            ErrorCode::Internal,
            format!("setting {SITE_ID_KEY} is not a JSON string"),
        )
    })
}

/// `GET /api/auth/params`: what the sign-in page needs before anyone is signed in.
pub async fn params(ctx: &Ctx) -> Result<Reply> {
    let site_id = site_id(ctx).await?;
    let turnstile = limit::turnstile_site_key(ctx)
        .await?
        .map_or(Out::Null, Out::Str);
    // True exactly while setup could create the first owner (no user row), so the sign-in
    // page can point a new owner at /admin/setup. Says nothing else about the accounts.
    let setup_required = ctx.store.setup_open().await?;
    let mut fields = vec![
        ("site_id", Out::Str(site_id)),
        (
            "stretch_iterations",
            Out::Int(i64::from(STRETCH_ITERATIONS)),
        ),
        ("turnstile_site_key", turnstile),
        ("setup_required", Out::Bool(setup_required)),
    ];
    // A demo site publishes its sign-in (docs/decisions/2026-12-06-demo-mode.md): only while
    // `DEMO_MODE` is on and `DEMO_PASSWORD` is set, so the sign-in page can say so.
    if let Some(password) = demo::published_password(&ctx.env) {
        fields.push(("demo_login", Out::Str(demo::LOGIN.to_owned())));
        fields.push(("demo_password", Out::Str(password)));
    }
    Ok(Reply::json(200, object(&fields)))
}

/// `GET /api/auth/me`: the signed-in user, their passkeys (when added and last used) and
/// whether two-step sign-in is on.
pub async fn me(ctx: &Ctx, p: &Principal) -> Result<Reply> {
    let user = p.user()?;
    Ok(Reply::json(
        200,
        object(&[
            ("user", Out::Raw(user_json(user))),
            (
                "passkeys",
                Out::Raw(passkey::list_json(ctx, user.id).await?),
            ),
            (
                "two_step",
                Out::Raw(two_step::status_json(ctx, user).await?),
            ),
        ]),
    ))
}

/// A new session for `user`, written only while `proof` holds (see [`Proof`]).
async fn new_session(ctx: &Ctx, user: UserId, proof: Proof) -> Result<(NewSession, String)> {
    let (token, hash) = session::new_token(&ctx.crypto).await?;
    let expires = session::expires_at(ctx.now);
    Ok((
        NewSession {
            token_hash: hash,
            user_id: user,
            created_at: ctx.now,
            expires_at: expires,
            proof,
        },
        session::set_cookie(&token, expires, ctx.now),
    ))
}

/// Starts a session for `user` and ends the one this request came with (rotation on
/// sign-in), then answers with the user.
pub(super) async fn sign_in(
    ctx: &Ctx,
    p: &Principal,
    user: &User,
    proof: Proof,
    status: u16,
    how: &str,
) -> Result<Reply> {
    let (new, cookie) = new_session(ctx, user.id, proof).await?;
    ctx.store.create_session(new).await.map_err(|e| {
        // The password or passkey changed (an owner reset) while this sign-in ran.
        if e.code == ErrorCode::Unauthenticated {
            wrong_credentials(&format!(
                "credential gone before the session was written: {e}"
            ))
        } else {
            e
        }
    })?;
    if let Some(old) = p.session_hash()
        && let Err(e) = ctx.store.delete_session(old).await
    {
        // The new session works; the old one ends at its expiry. Worth a log, not a failure.
        worker::console_error!(
            "[{}] rotation: deleting the previous session failed: {e}",
            ctx.request_id.as_str()
        );
    }
    ctx.syslog(ctx.event(EventKind::SignIn, Some(user.id)).subject(how))
        .await;
    let reply = user_reply(status, user).with_cookie(cookie);
    Ok(match limit::device_cookie(ctx, user.id).await {
        Some(device) => reply.with_device_cookie(device),
        None => reply,
    })
}

/// The password hash that just verified (or was just set), as the proof of a new session.
fn password_proof(user: &User) -> Result<Proof> {
    user.password_hash
        .clone()
        .map(Proof::Password)
        .ok_or_else(|| wrong_credentials("account has no password"))
}

/// Same work whether or not the account exists or has a password, so neither the answer nor
/// its timing tells them apart.
async fn password_matches(
    ctx: &Ctx,
    user: Option<&User>,
    stretched: &[u8; STRETCHED_LEN],
) -> Result<bool> {
    match user.and_then(|u| u.password_hash.as_deref()) {
        // An unreadable stored hash is an error (500, logged), never a silent mismatch.
        Some(stored) => verify_password(&ctx.crypto, stored, stretched).await,
        None => dummy_verify(&ctx.crypto, stretched).await,
    }
}

/// The login `demo` belongs to the demo site (`demo::LOGIN`): nobody may take it or rename to it
/// (a demo-named writer reads as an owner while `DEMO_MODE` is on). The one way in is an invite
/// accepted while the flag is on, issued by an owner who means it (`allow_demo_account`).
fn reserved_login(ctx: &Ctx, login: &str, allow_demo_account: bool) -> Result<()> {
    if login.eq_ignore_ascii_case(demo::LOGIN) && !(allow_demo_account && demo::enabled(&ctx.env)) {
        return Err(
            Error::new(ErrorCode::InvalidInput, "login: reserved for the demo site").at("login"),
        );
    }
    Ok(())
}

fn new_user(ctx: &Ctx, f: &Fields, now: i64, hash: String, allow_demo: bool) -> Result<NewUser> {
    let login = f.req("login")?;
    let slug = f.req("slug")?;
    let display_name = f.req("display_name")?;
    fields::login(login)?;
    reserved_login(ctx, login, allow_demo)?;
    fields::slug(slug)?;
    fields::display_name(display_name)?;
    Ok(NewUser {
        login: login.to_owned(),
        slug: slug.to_owned(),
        display_name: display_name.to_owned(),
        bio: String::new(),
        // Ignored by both stores (setup: owner; invite: the invite's role).
        role: Role::Writer,
        password_hash: Some(hash),
        created_at: now,
    })
}

const NEW_ACCOUNT_FIELDS: &[&str] = &[
    "code",
    "login",
    "slug",
    "display_name",
    "password",
    "turnstile_token",
];

/// One-time codes are guessable only by trying: wrong codes count per address like failed
/// sign-ins (same thresholds, Turnstile, lock), and are logged.
async fn code_failed(ctx: &Ctx, attempt: &limit::Attempt, how: &str) -> Result<()> {
    limit::failed(ctx, attempt, None, how).await;
    ctx.syslog(ctx.event(EventKind::SignInFailed, None).subject(how))
        .await;
    Ok(())
}

/// `POST /api/auth/setup`: the first owner, with the one-time code `blog setup` printed, or on
/// a site installed with the Deploy button, the `SETUP_SECRET` (`first_run`).
pub async fn setup(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let f = Fields::parse(body, NEW_ACCOUNT_FIELDS)?;
    let stretched = password::parse_stretched(f.req("password")?)?;
    let hash = code_hash(ctx, f.req("code")?).await?;
    let user = new_user(ctx, &f, ctx.now, String::new(), false)?;
    let keys = Keys::address(ctx).await?;
    let attempt = limit::check(ctx, &keys, f.opt("turnstile_token")?).await?;
    // The store compares with SQL `=`; compare in constant time here first, as its docs ask.
    let stored = ctx.store.get_setting(SETUP_CODE_HASH_KEY).await?;
    let matches =
        stored.is_some_and(|s| constant_time_eq(s.as_bytes(), setup_hash_json(&hash).as_bytes()));
    if !matches {
        // A Deploy-button site has no code: its owner sends the SETUP_SECRET instead.
        let c = first_run::Claim {
            code_hash: &hash,
            user,
            stretched: &stretched,
            attempt: &attempt,
            keys: &keys,
        };
        if let Some(reply) = first_run::claim(ctx, p, c).await? {
            return Ok(reply);
        }
        code_failed(ctx, &attempt, "setup code").await?;
        return Err(Error::new(
            ErrorCode::SetupInvalid,
            "setup code does not match, or none is pending",
        ));
    }
    let user = NewUser {
        password_hash: Some(hash_password(&ctx.crypto, &stretched).await?),
        ..user
    };
    // Expired, or another setup won the race: the store refuses with SetupInvalid too.
    let id = match ctx.store.create_first_owner(&hash, user, ctx.now).await {
        Err(e) if e.code == ErrorCode::SetupInvalid => {
            code_failed(ctx, &attempt, "setup code").await?;
            return Err(e);
        }
        other => other?,
    };
    // The code was right: this attempt was not a guess.
    limit::succeeded(ctx, &keys).await?;
    // The page normally created the id already (params); make sure it exists.
    site_id(ctx).await?;
    ctx.syslog(
        ctx.event(EventKind::UserCreated, Some(id))
            .subject("setup: first owner"),
    )
    .await;
    let user = ctx.store.get_user(id).await?;
    let proof = password_proof(&user)?;
    sign_in(ctx, p, &user, proof, 201, "setup").await
}

/// `POST /api/auth/reset`: an owner's new password (and maybe login), with the one-time code
/// `blog admin reset` printed. Limited like setup codes. One store write checks the code,
/// spends it and replaces every credential of the owner; a login another user holds refuses
/// the whole write, so the code still works.
pub async fn redeem_reset(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let f = Fields::parse(body, &["code", "login", "password", "turnstile_token"])?;
    let stretched = password::parse_stretched(f.req("password")?)?;
    let hash = code_hash(ctx, f.req("code")?).await?;
    let login = f.req("login")?;
    fields::login(login)?;
    reserved_login(ctx, login, false)?;
    let keys = Keys::address(ctx).await?;
    let attempt = limit::check(ctx, &keys, f.opt("turnstile_token")?).await?;
    let stored = ctx.store.get_setting(OWNER_RESET_HASH_KEY).await?;
    let matches =
        stored.is_some_and(|s| constant_time_eq(s.as_bytes(), setup_hash_json(&hash).as_bytes()));
    // The right code, late: told apart so it is not counted as a guess.
    let expired = matches
        && ctx
            .store
            .get_setting(OWNER_RESET_EXPIRES_KEY)
            .await?
            .and_then(|v| v.parse::<i64>().ok())
            .is_some_and(|at| at <= ctx.now);
    // The owner the code names, read to build the write; the write checks it again.
    let bound = if matches {
        match ctx
            .store
            .get_setting(OWNER_RESET_USER_KEY)
            .await?
            .and_then(|v| v.parse::<i64>().ok())
        {
            Some(id) => match ctx.store.get_user(UserId(id)).await {
                Ok(u) => Some(u),
                Err(e) if e.code == ErrorCode::UserNotFound => None,
                Err(e) => return Err(e),
            },
            None => None,
        }
    } else {
        None
    };
    let redeemed = match bound {
        Some(user) => {
            let profile = (login != user.login).then(|| ProfileUpdate {
                login: login.to_owned(),
                slug: user.slug.clone(),
                display_name: user.display_name.clone(),
                bio: user.bio.clone(),
            });
            let new_hash = hash_password(&ctx.crypto, &stretched).await?;
            let (session, cookie) =
                new_session(ctx, user.id, Proof::ResetCode(hash.clone())).await?;
            match ctx
                .store
                .redeem_owner_reset(user.id, new_hash, profile, session, ctx.now)
                .await
            {
                Ok(_) => Some((user, cookie)),
                Err(e) if e.code == ErrorCode::SetupInvalid => None,
                // The slug is unchanged: the login is the one another user holds.
                Err(e) if e.code == ErrorCode::Conflict => return Err(e.at("login")),
                Err(e) => return Err(e),
            }
        }
        None => None,
    };
    let Some((user, cookie)) = redeemed else {
        // Wrong, expired or raced, or its owner is gone, demoted or disabled: spend it (an
        // expired code is deleted too) and say which in the log. Only a wrong or raced code
        // counts as a guess.
        let Some(id) = ctx.store.take_owner_reset(&hash, ctx.now).await? else {
            if expired {
                limit::succeeded(ctx, &keys).await?;
                return Err(Error::new(
                    ErrorCode::ResetExpired,
                    "reset code was right but expired; it is deleted",
                ));
            }
            code_failed(ctx, &attempt, "reset code").await?;
            return Err(Error::new(
                ErrorCode::SetupInvalid,
                "reset code does not match, expired or was used",
            ));
        };
        // The code was right: this attempt was not a guess.
        limit::succeeded(ctx, &keys).await?;
        return Err(Error::new(
            ErrorCode::SetupInvalid,
            format!(
                "reset code for user {} who is no longer an active owner",
                id.0
            ),
        ));
    };
    limit::succeeded(ctx, &keys).await?;
    if let Some(old) = p.session_hash()
        && let Err(e) = ctx.store.delete_session(old).await
    {
        worker::console_error!(
            "[{}] reset: deleting the request's previous session failed: {e}",
            ctx.request_id.as_str()
        );
    }
    ctx.syslog(
        ctx.event(EventKind::OwnerResetRedeemed, Some(user.id))
            .subject("owner reset redeemed"),
    )
    .await;
    Ok(user_reply(200, &ctx.store.get_user(user.id).await?).with_cookie(cookie))
}

/// `POST /api/auth/invite/accept`: a new account with the invite's role.
pub async fn accept_invite(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let f = Fields::parse(body, NEW_ACCOUNT_FIELDS)?;
    let stretched = password::parse_stretched(f.req("password")?)?;
    let hash = code_hash(ctx, f.req("code")?).await?;
    // `demo` is takeable only on a writer invite (an owner invite would make a real owner of that
    // name, whose login the sign-in page then prints next to the published password).
    let allow_demo = f.req("login")?.eq_ignore_ascii_case(demo::LOGIN)
        && ctx.store.invite_role(&hash, ctx.now).await? == Some(Role::Writer);
    new_user(ctx, &f, ctx.now, String::new(), allow_demo)?;
    let keys = Keys::address(ctx).await?;
    let attempt = limit::check(ctx, &keys, f.opt("turnstile_token")?).await?;
    let user = new_user(
        ctx,
        &f,
        ctx.now,
        hash_password(&ctx.crypto, &stretched).await?,
        allow_demo,
    )?;
    let id = match ctx.store.accept_invite(&hash, user, ctx.now).await {
        // Also an invite whose creator was since demoted or disabled: counted like a wrong
        // code on purpose, so the answer never tells a guesser which codes once existed.
        Err(e) if e.code == ErrorCode::InviteInvalid => {
            code_failed(ctx, &attempt, "invite code").await?;
            return Err(e);
        }
        other => other?,
    };
    // The code was right: this attempt was not a guess.
    limit::succeeded(ctx, &keys).await?;
    ctx.syslog(
        ctx.event(EventKind::UserCreated, Some(id))
            .subject("invite accepted"),
    )
    .await;
    let user = ctx.store.get_user(id).await?;
    let proof = password_proof(&user)?;
    sign_in(ctx, p, &user, proof, 201, "invite").await
}

/// `POST /api/auth/login`.
pub async fn login(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let f = Fields::parse(body, &["login", "password", "turnstile_token"])?;
    let login = f.req("login")?;
    let stretched = password::parse_stretched(f.req("password")?)?;
    // The demo login's password is published, so a login-keyed lock would let one visitor
    // lock the shared account for everyone: it is counted per address only (a success gives
    // its attempt back, so visitors behind one address still sign in).
    let demo_on = demo::enabled(&ctx.env);
    let keys = if demo_on && login.eq_ignore_ascii_case(demo::LOGIN) {
        Keys::address(ctx).await?
    } else {
        Keys::new(ctx, login).await?
    };
    let attempt = limit::check(ctx, &keys, f.opt("turnstile_token")?).await?;
    // The flag is off: the demo account does not exist, so its published password signs in nothing.
    let user = ctx
        .store
        .find_user_by_login(login)
        .await?
        .filter(|u| demo_on || !demo::is_login(u));
    let matched = password_matches(ctx, user.as_ref(), &stretched).await?;
    let user = match user {
        Some(u) if matched && u.disabled_at.is_none() => u,
        other => {
            let actor = other.as_ref().map(|u| u.id);
            limit::failed(ctx, &attempt, actor, "password").await;
            ctx.syslog(
                ctx.event(EventKind::SignInFailed, actor)
                    .subject("password"),
            )
            .await;
            // One answer for unknown login, wrong password and disabled account.
            return Err(wrong_credentials(match other {
                None => "unknown login",
                Some(u) if u.disabled_at.is_some() => "account disabled",
                Some(_) => "wrong password",
            }));
        }
    };
    limit::succeeded(ctx, &keys).await?;
    let (proof, rehash_error) =
        password_sign_in_proof(&ctx.store, &ctx.crypto, &user, &stretched, ctx.now).await?;
    if let Some(e) = rehash_error {
        worker::console_error!(
            "[{}] password rehash for user {} failed, signed in on the old hash: {e}",
            ctx.request_id.as_str(),
            user.id.0
        );
    }
    if let Some(ask) = two_step_login::challenge(ctx, &user, &proof).await? {
        return Ok(ask);
    }
    // The answer shows the role this account acts with, as `/api/auth/me` will.
    let (shown, _) = demo::elevate(demo_on, user.clone());
    sign_in(ctx, p, &shown, proof, 200, "password").await
}

/// The proof for the session of a password sign-in whose `stretched` value just verified
/// against `user` (as read before the check). A hash written with fewer than
/// `SERVER_ITERATIONS` (older versions) is replaced by a new one first, so old accounts reach
/// the current strength without a reset.
///
/// Two sign-ins of the same old account may race: both verify the old hash, one upgrade
/// lands and the other's (conditional on the old hash) does not. The loser then signs in on
/// what is stored now, if the same password verifies against it; otherwise the password
/// really changed meanwhile and it is a wrong password. A failed upgrade never fails the
/// sign-in: its error comes back with the proof, for the log.
async fn password_sign_in_proof(
    store: &impl UserStore,
    crypto: &impl Crypto,
    user: &User,
    stretched: &[u8; STRETCHED_LEN],
    now: i64,
) -> Result<(Proof, Option<Error>)> {
    let old = password_proof(user)?;
    let Proof::Password(old_hash) = &old else {
        return Ok((old, None));
    };
    if !password::needs_rehash(old_hash) {
        return Ok((old, None));
    }
    let new = match hash_password(crypto, stretched).await {
        Ok(h) => h,
        Err(e) => return Ok((old, Some(e))),
    };
    let error = match store
        .upgrade_password_hash(user.id, old_hash, new.clone(), now)
        .await
    {
        Ok(true) => return Ok((Proof::Password(new), None)),
        Ok(false) => None,
        Err(e) => Some(e),
    };
    // Lost the race (or the write's outcome is unknown): sign in on the stored hash.
    let current = store.get_user(user.id).await?;
    match current.password_hash.as_deref() {
        Some(h) if h == old_hash => Ok((old, error)),
        Some(h) if verify_password(crypto, h, stretched).await? => {
            Ok((Proof::Password(h.to_owned()), error))
        }
        _ => Err(wrong_credentials("password changed during sign-in")),
    }
}

/// `POST /api/auth/logout`: ends this session. Harmless without one.
pub async fn logout(ctx: &Ctx, p: &Principal) -> Result<Reply> {
    if let Some(hash) = p.session_hash() {
        ctx.store.delete_session(hash).await?;
    }
    // Only a live session is a sign-out; a stale cookie is just cleared.
    if let Ok(user) = p.user() {
        ctx.syslog(
            ctx.event(EventKind::SignOut, Some(user.id))
                .subject("sign-out"),
        )
        .await;
    }
    Ok(Reply::empty().with_cookie(session::clear_cookie()))
}

/// `POST /api/auth/logout/others`.
pub const LOGOUT_OTHERS: &str = "/api/auth/logout/others";

/// `POST /api/auth/logout/others`: ends every session of the signed-in user but this one, and
/// answers how many ended. No re-auth: it only takes access away, and must work at once for a
/// user who fears a stolen cookie (a thief can sign the owner out, but signing in again and
/// changing the password ends the thief's session and tokens).
pub async fn logout_others(ctx: &Ctx, p: &Principal) -> Result<Reply> {
    let user = p.session_user()?;
    let keep = p
        .session_hash()
        .ok_or_else(|| Error::new(ErrorCode::Unauthenticated, "no session"))?;
    let ended = ctx.store.delete_other_sessions(user.id, keep).await?;
    // The owner also revokes every known-device cookie (a lost laptop must stop skipping the
    // site-wide cap); this browser gets a new one. The key is site-wide, so a writer's
    // sign-out leaves it alone.
    let owner = user.role == Role::Owner;
    if owner {
        ctx.store.forget_device_key().await?;
    }
    let mut event = ctx
        .event(EventKind::SignOut, Some(user.id))
        .subject("other sessions")
        .field("ended", &ended.to_string());
    if owner {
        event = event.field("known devices", "forgotten");
    }
    ctx.syslog(event).await;
    let reply = Reply::json(
        200,
        object(&[("ended", Out::Int(i64::try_from(ended).unwrap_or(i64::MAX)))]),
    );
    if owner && let Some(c) = limit::device_cookie(ctx, user.id).await {
        return Ok(reply.with_device_cookie(c));
    }
    Ok(reply)
}

/// Checks the signed-in user's current password, rate limited like sign-in (a stolen session
/// must not become a password oracle), but outside the site-wide cap and on its own key
/// ([`Keys::reauth`]).
pub(super) async fn check_current(ctx: &Ctx, user: &User, f: &Fields) -> Result<()> {
    let current = password::parse_stretched(f.req("current_password")?)?;
    let keys = Keys::reauth(ctx, user.id).await?;
    let attempt = limit::check_signed_in(ctx, &keys, f.opt("turnstile_token")?).await?;
    if password_matches(ctx, Some(user), &current).await? {
        limit::succeeded(ctx, &keys).await
    } else {
        limit::failed(ctx, &attempt, Some(user.id), "current password").await;
        ctx.syslog(
            ctx.event(EventKind::SignInFailed, Some(user.id))
                .subject("current password"),
        )
        .await;
        Err(wrong_credentials("current password does not match"))
    }
}

/// Writes the new password (and profile, for a login change), ends every other session of
/// the user and rotates this one, in one store write.
async fn write_password(
    ctx: &Ctx,
    p: &Principal,
    user: &User,
    f: &Fields,
    profile: Option<ProfileUpdate>,
    detail: &str,
) -> Result<String> {
    let new = password::parse_stretched(f.req("new_password")?)?;
    let hash = Some(hash_password(&ctx.crypto, &new).await?);
    let (session, cookie) = new_session(ctx, user.id, p.session_proof()?).await?;
    ctx.store
        .change_password(user.id, hash, profile, session, ctx.now)
        .await?;
    ctx.syslog(
        ctx.event(EventKind::PasswordChanged, Some(user.id))
            .subject(detail),
    )
    .await;
    Ok(cookie)
}

/// `POST /api/auth/password`: change own password.
pub async fn change_password(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let user = p.user()?;
    let f = Fields::parse(
        body,
        &["current_password", "new_password", "turnstile_token"],
    )?;
    // Shape errors before the (rate-limited) password check.
    password::parse_stretched(f.req("new_password")?)?;
    check_current(ctx, user, &f).await?;
    let cookie = write_password(ctx, p, user, &f, None, "password").await?;
    Ok(Reply::empty().with_cookie(cookie))
}

/// `PATCH /api/auth/me`: own profile. A login change also needs `current_password` and
/// `new_password`, both stretched by the browser: the stretch salt holds the login, so the
/// password must be re-stretched with the new one. An account without a password (passkey
/// only) re-authenticates with a passkey assertion instead (a challenge from
/// `/api/auth/passkey/login/options`); the write is the same atomic one, sessions rotate.
pub async fn update_me(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let user = p.user()?;
    let mut allowed = vec![
        "login",
        "slug",
        "display_name",
        "bio",
        "current_password",
        "new_password",
        "turnstile_token",
    ];
    allowed.extend_from_slice(passkey::ASSERTION_FIELDS);
    let f = Fields::parse(body, &allowed)?;
    let pick =
        |key: &str, now: &str| -> Result<String> { Ok(f.opt(key)?.unwrap_or(now).to_owned()) };
    let profile = ProfileUpdate {
        login: pick("login", &user.login)?,
        slug: pick("slug", &user.slug)?,
        // Trimmed: a byline with edge spaces looks broken, and the admin trims too.
        display_name: pick("display_name", &user.display_name)?.trim().to_owned(),
        bio: pick("bio", &user.bio)?,
    };
    fields::login(&profile.login)?;
    if profile.login != user.login {
        reserved_login(ctx, &profile.login, false)?;
    }
    // An unchanged slug is not re-checked: one stored under the old rule (`a--b`) must not
    // block a name or password change.
    if profile.slug != user.slug {
        fields::slug(&profile.slug)?;
    }
    fields::display_name(&profile.display_name)?;
    fields::bio(&profile.bio)?;
    let has_passwords = f.opt("current_password")?.is_some() || f.opt("new_password")?.is_some();
    let has_assertion = f.opt("credential_id")?.is_some();
    if profile.login == user.login {
        if has_passwords || has_assertion {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "password and passkey fields belong to a login change; use /api/auth/password",
            ));
        }
        let renamed = profile.display_name != user.display_name;
        ctx.store.update_profile(user.id, profile, ctx.now).await?;
        if renamed {
            // The names are public (bylines); the log keeps who and when, not the text.
            ctx.syslog(
                p.event(ctx, EventKind::UserChanged)
                    .subject(&format!("user {}", user.id.0))
                    .field("action", "display_name"),
            )
            .await;
        }
        return Ok(user_reply(200, &ctx.store.get_user(user.id).await?));
    }
    if user.password_hash.is_none() {
        if has_passwords {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "passkey-only account: re-authenticate with a passkey, not a password",
            ));
        }
        passkey::verify(ctx, &f, "", Some(user.id), "passkey re-auth").await?;
        let (session, cookie) = new_session(ctx, user.id, p.session_proof()?).await?;
        // Conflict if a password was set meanwhile (its stretch salt holds the old login).
        ctx.store
            .change_password(user.id, None, Some(profile), session, ctx.now)
            .await?;
        ctx.syslog(
            ctx.event(EventKind::PasswordChanged, Some(user.id))
                .subject("login (passkey)"),
        )
        .await;
        return Ok(user_reply(200, &ctx.store.get_user(user.id).await?).with_cookie(cookie));
    }
    if has_assertion {
        return Err(Error::new(
            ErrorCode::InvalidInput,
            "an account with a password changes its login with current_password",
        ));
    }
    password::parse_stretched(f.req("new_password")?)?;
    check_current(ctx, user, &f).await?;
    let cookie = write_password(ctx, p, user, &f, Some(profile), "login").await?;
    Ok(user_reply(200, &ctx.store.get_user(user.id).await?).with_cookie(cookie))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use plumblog_auth::password::{SERVER_ITERATIONS, STRETCHED_LEN};
    use plumblog_auth::webauthn::{Es256Key, PublicKey, Rs256Key};
    use plumblog_auth::{Crypto, base64url, sha256::sha256};
    use plumblog_model::{Error, ErrorCode, Result, Role, UserId};
    use plumblog_store::memory::MemoryStore;
    use plumblog_store::{NewSession, NewUser, Proof, SessionStore, UserStore};

    use super::password_sign_in_proof;

    /// The memory store and this crypto never await, so one poll finishes.
    fn run<F: Future>(f: F) -> F::Output {
        match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("future was pending"),
        }
    }

    /// PBKDF2 stand-in (a digest of every input) and a counter RNG: enough for hash formats.
    #[derive(Default)]
    struct TestCrypto {
        next: Cell<u8>,
    }

    fn unused() -> Error {
        Error::new(ErrorCode::Internal, "not used by these tests")
    }

    #[expect(
        clippy::unused_async_trait_impl,
        reason = "stand-in for async WebCrypto"
    )]
    impl Crypto for TestCrypto {
        async fn pbkdf2_sha256(&self, pw: &[u8], salt: &[u8], iters: u32) -> Result<[u8; 32]> {
            Ok(sha256(&[&iters.to_be_bytes(), salt, pw].concat()))
        }
        fn random_bytes(&self, buf: &mut [u8]) -> Result<()> {
            for b in buf {
                *b = self.next.get();
                self.next.set(self.next.get().wrapping_add(1));
            }
            Ok(())
        }
        async fn sha256(&self, data: &[u8]) -> Result<[u8; 32]> {
            Ok(sha256(data))
        }
        async fn verify_es256(&self, _: &Es256Key, _: &[u8], _: &[u8; 64]) -> Result<bool> {
            Err(unused())
        }
        async fn verify_rs256(&self, _: &Rs256Key, _: &[u8], _: &[u8]) -> Result<bool> {
            Err(unused())
        }
        async fn verify_ed25519(&self, _: &[u8; 32], _: &[u8], _: &[u8; 64]) -> Result<bool> {
            Err(unused())
        }
        async fn validate_public_key(&self, _: &PublicKey) -> Result<()> {
            Err(unused())
        }
    }

    const PW: [u8; STRETCHED_LEN] = [5; STRETCHED_LEN];

    /// A store with one owner whose hash is what versions before 20 000 iterations wrote.
    fn legacy(c: &TestCrypto) -> (MemoryStore, UserId) {
        let salt = [2u8; 16];
        let h = run(c.pbkdf2_sha256(&PW, &salt, 1_000)).unwrap();
        let stored = format!(
            "p1$1000${}${}",
            base64url::encode(&salt),
            base64url::encode(&h)
        );
        let db = MemoryStore::default();
        let id = run(db.create_user(NewUser {
            login: "olga".into(),
            slug: "olga".into(),
            display_name: "Olga".into(),
            bio: String::new(),
            role: Role::Owner,
            password_hash: Some(stored),
            created_at: 1,
        }))
        .unwrap();
        (db, id)
    }

    fn session(db: &MemoryStore, id: UserId, token: &str, proof: Proof) -> Result<i64> {
        run(db.create_session(NewSession {
            token_hash: token.into(),
            user_id: id,
            created_at: 2,
            expires_at: 1_000_000,
            proof,
        }))
    }

    fn proof(db: &MemoryStore, c: &TestCrypto, user: &plumblog_store::User) -> Result<Proof> {
        run(password_sign_in_proof(db, c, user, &PW, 2)).map(|(p, e)| {
            assert!(e.is_none(), "{e:?}");
            p
        })
    }

    fn stored(db: &MemoryStore, id: UserId) -> String {
        run(db.get_user(id)).unwrap().password_hash.unwrap()
    }

    #[test]
    fn two_sign_ins_racing_on_an_old_hash_both_get_a_session() {
        let c = TestCrypto::default();
        // A signs in fully, then B, who verified the old hash before A's upgrade.
        let (db, id) = legacy(&c);
        let (a, b) = (run(db.get_user(id)).unwrap(), run(db.get_user(id)).unwrap());
        let pa = proof(&db, &c, &a).unwrap();
        session(&db, id, "a", pa).unwrap();
        let upgraded = stored(&db, id);
        assert!(upgraded.starts_with(&format!("p1${SERVER_ITERATIONS}$")));
        let pb = proof(&db, &c, &b).unwrap();
        assert_eq!(pb, Proof::Password(upgraded.clone()));
        session(&db, id, "b", pb).unwrap();
        assert_eq!(stored(&db, id), upgraded, "the loser does not rewrite it");

        // B's upgrade lands between A's check and A's session write: A was first to upgrade
        // here, B finds the stored hash already new, and both sessions are written after.
        let (db, id) = legacy(&c);
        let (a, b) = (run(db.get_user(id)).unwrap(), run(db.get_user(id)).unwrap());
        let pb = proof(&db, &c, &b).unwrap();
        let pa = proof(&db, &c, &a).unwrap();
        assert_eq!(pa, pb);
        session(&db, id, "a", pa).unwrap();
        session(&db, id, "b", pb).unwrap();
    }

    #[test]
    fn a_password_changed_during_the_sign_in_is_a_wrong_password() {
        let c = TestCrypto::default();
        let (db, id) = legacy(&c);
        let stale = run(db.get_user(id)).unwrap();
        run(db.set_password(
            id,
            Some(
                "p1$20000$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                    .into(),
            ),
            3,
        ))
        .unwrap();
        let e = proof(&db, &c, &stale).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidCredentials);
    }

    #[test]
    fn a_current_hash_is_kept_as_it_is() {
        let c = TestCrypto::default();
        let (db, id) = legacy(&c);
        let first = proof(&db, &c, &run(db.get_user(id)).unwrap()).unwrap();
        let again = proof(&db, &c, &run(db.get_user(id)).unwrap()).unwrap();
        assert_eq!(first, again);
    }

    /// `blog setup` writes the key through the store crate's constant; the reader reads its own.
    #[test]
    fn setup_and_the_reader_name_the_same_language_key() {
        assert_eq!(
            plumblog_store::SITE_LANG_KEY,
            crate::pages::reader_db::SITE_LANG_KEY
        );
    }
}
