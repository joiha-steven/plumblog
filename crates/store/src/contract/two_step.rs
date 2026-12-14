//! Two-step sign-in: setup, turning on, single-use steps and codes, sign-in challenges.

use plumblog_model::{ErrorCode, UserId};

use super::kit::{ADMIN, Check, Got, T0, eq, fails, new_user, ok, that, user, version, version_is};
use crate::{NewSession, Proof, RECOVERY_CODES, Store, TwoStep, TwoStepChallenge};

const SEALED: &str = "v1:nonce:secret";
const FAR: i64 = T0 + 1_000_000;

fn session(user: UserId, hash: &str, proof: Proof) -> NewSession {
    NewSession {
        token_hash: hash.into(),
        user_id: user,
        created_at: T0,
        expires_at: FAR,
        proof,
    }
}

/// [`RECOVERY_CODES`] as the count `two_step` reports.
fn full() -> u32 {
    u32::try_from(RECOVERY_CODES).unwrap_or(0)
}

fn codes(tag: &str) -> Vec<String> {
    (0..RECOVERY_CODES).map(|i| format!("{tag}-{i}")).collect()
}

fn challenge(user: UserId, expires_at: i64) -> TwoStepChallenge {
    TwoStepChallenge {
        user_id: user,
        proof: "pw".into(),
        tries: 2,
        expires_at,
    }
}

async fn row<S: Store>(db: &S, u: UserId) -> Got<Option<TwoStep>> {
    ok("two_step", db.two_step(u).await)
}

async fn signed_in<S: Store>(db: &S, hash: &str) -> Got<bool> {
    Ok(ok("find_session", db.find_session(hash, T0).await)?.is_some())
}

/// A user with a password and sessions `<login>-1` and `<login>-2`.
async fn with_sessions<S: Store>(db: &S, login: &str) -> Got<UserId> {
    let mut nu = new_user(login);
    nu.password_hash = Some(format!("pw-{login}"));
    let u = ok("create_user", db.create_user(nu).await)?;
    for n in 1..=2 {
        let h = format!("{login}-{n}");
        ok(
            "create_session",
            db.create_session(session(u, &h, Proof::Unchecked)).await,
        )?;
    }
    Ok(u)
}

/// Turns two-step on for `u` keeping `<login>-1`, with codes tagged `tag`; the new session
/// is `<login>-new`.
async fn turn_on<S: Store>(db: &S, u: UserId, login: &str, tag: &str) -> Got<u64> {
    ok("start_two_step", db.start_two_step(u, SEALED, T0).await)?;
    let keep = format!("{login}-1");
    let new = format!("{login}-new");
    let s = session(u, &new, Proof::Session(keep.clone()));
    ok(
        "enable_two_step",
        db.enable_two_step(u, SEALED, 7, &codes(tag), &keep, s, T0 + 5)
            .await,
    )
}

/// Setup waits for its first code; a second start replaces the pending secret.
pub async fn two_step_start_is_pending<S: Store>(db: &S) -> Check {
    let a = user(db, "alice").await?;
    let missing = UserId(a.0 + 1000);
    let v = version(db).await?;
    eq!("before setup", row(db, a).await?, None)?;
    ok("start_two_step", db.start_two_step(a, "old", T0).await)?;
    ok("start again", db.start_two_step(a, SEALED, T0 + 1).await)?;
    let want = TwoStep {
        secret_sealed: SEALED.into(),
        enabled_at: None,
        last_step: 0,
        recovery_left: 0,
    };
    eq!("pending row", row(db, a).await?, Some(want))?;
    fails(
        "start_two_step unknown user",
        db.start_two_step(missing, SEALED, T0).await,
        ErrorCode::InvalidInput,
    )?;
    version_is(db, "two-step setup is sign-in data", v).await
}

/// Turning on ends every other session, keeps only the new one and makes fresh codes.
pub async fn two_step_enable_rotates_sessions<S: Store>(db: &S) -> Check {
    let a = with_sessions(db, "a").await?;
    let b = with_sessions(db, "b").await?;
    let v = version(db).await?;
    eq!("others ended", turn_on(db, a, "a", "x").await?, 1)?;
    let on = row(db, a).await?.ok_or("two_step after enable: None")?;
    eq!("enabled_at", on.enabled_at, Some(T0 + 5))?;
    eq!("last_step", on.last_step, 7)?;
    eq!("recovery_left", on.recovery_left, full())?;
    that("kept session ended too", !signed_in(db, "a-1").await?)?;
    that("other session ended", !signed_in(db, "a-2").await?)?;
    that("new session", signed_in(db, "a-new").await?)?;
    that("another user's session stays", signed_in(db, "b-1").await?)?;
    eq!("b untouched", row(db, b).await?, None)?;
    version_is(db, "two-step is sign-in data", v).await
}

/// Once on: a new setup and a second enable are refused, and change nothing.
pub async fn two_step_on_refuses_setup<S: Store>(db: &S) -> Check {
    let a = with_sessions(db, "a").await?;
    turn_on(db, a, "a", "x").await?;
    let before = row(db, a).await?;
    fails(
        "start while on",
        db.start_two_step(a, "other", T0).await,
        ErrorCode::Conflict,
    )?;
    let s = session(a, "a-again", Proof::Session("a-new".into()));
    fails(
        "enable while on",
        db.enable_two_step(a, SEALED, 9, &codes("y"), "a-new", s, T0 + 9)
            .await,
        ErrorCode::Conflict,
    )?;
    eq!("row unchanged", row(db, a).await?, before)?;
    that("session kept", signed_in(db, "a-new").await?)?;
    that("no new session", !signed_in(db, "a-again").await?)?;
    that(
        "old codes kept",
        ok("use", db.use_recovery_code(a, "x-0").await)?,
    )
}

/// Enable with another secret, a stale proof or another user's session changes nothing.
pub async fn two_step_enable_refusals_change_nothing<S: Store>(db: &S) -> Check {
    let a = with_sessions(db, "a").await?;
    let b = with_sessions(db, "b").await?;
    ok("start_two_step", db.start_two_step(a, SEALED, T0).await)?;
    let pending = row(db, a).await?;
    let s = session(a, "n1", Proof::Session("a-1".into()));
    fails(
        "enable with another secret",
        db.enable_two_step(a, "other", 7, &codes("x"), "a-1", s, T0)
            .await,
        ErrorCode::Conflict,
    )?;
    let stale = session(a, "n2", Proof::Password("pw-old".into()));
    fails(
        "enable with a stale proof",
        db.enable_two_step(a, SEALED, 7, &codes("x"), "a-1", stale, T0)
            .await,
        ErrorCode::Unauthenticated,
    )?;
    let theirs = session(b, "n3", Proof::Session("b-1".into()));
    fails(
        "enable with another user's session",
        db.enable_two_step(a, SEALED, 7, &codes("x"), "a-1", theirs, T0)
            .await,
        ErrorCode::InvalidInput,
    )?;
    let none = session(b, "n4", Proof::Session("b-1".into()));
    fails(
        "enable without setup",
        db.enable_two_step(b, SEALED, 7, &codes("x"), "b-1", none, T0)
            .await,
        ErrorCode::Conflict,
    )?;
    eq!("still pending", row(db, a).await?, pending)?;
    eq!("b still off", row(db, b).await?, None)?;
    for h in ["a-1", "a-2", "b-1", "b-2"] {
        that(&format!("session {h} kept"), signed_in(db, h).await?)?;
    }
    for h in ["n1", "n2", "n3", "n4"] {
        that(&format!("no session {h}"), !signed_in(db, h).await?)?;
    }
    Ok(())
}

/// A time step is accepted once, and only above the last one, only while on.
pub async fn two_step_steps_are_single_use<S: Store>(db: &S) -> Check {
    let a = with_sessions(db, "a").await?;
    let use_step = async |step: i64| ok("use_two_step_step", db.use_two_step_step(a, step).await);
    eq!("off: no row", use_step(8).await?, false)?;
    ok("start_two_step", db.start_two_step(a, SEALED, T0).await)?;
    eq!("off: pending", use_step(8).await?, false)?;
    turn_on(db, a, "a", "x").await?;
    eq!("the enabling step again", use_step(7).await?, false)?;
    eq!("older step", use_step(6).await?, false)?;
    eq!("newer step", use_step(8).await?, true)?;
    eq!("same step twice", use_step(8).await?, false)?;
    eq!("much newer", use_step(20).await?, true)?;
    eq!(
        "last_step",
        row(db, a).await?.map(|r| r.last_step),
        Some(20)
    )?;
    ok("disable", db.disable_two_step(a).await)?;
    eq!("off again", use_step(30).await?, false)
}

/// Recovery codes: single use, only while on; replacing them needs it on too.
pub async fn two_step_recovery_codes<S: Store>(db: &S) -> Check {
    let a = with_sessions(db, "a").await?;
    let left = async || Got::Ok(row(db, a).await?.map(|r| r.recovery_left));
    fails_false(
        db.replace_recovery_codes(a, &codes("z")).await,
        "replace while off",
    )?;
    eq!("nothing written while off", row(db, a).await?, None)?;
    turn_on(db, a, "a", "x").await?;
    eq!(
        "use x-3",
        ok("use", db.use_recovery_code(a, "x-3").await)?,
        true
    )?;
    eq!(
        "x-3 again",
        ok("use", db.use_recovery_code(a, "x-3").await)?,
        false
    )?;
    eq!(
        "unknown",
        ok("use", db.use_recovery_code(a, "nope").await)?,
        false
    )?;
    eq!("one gone", left().await?, Some(full() - 1))?;
    let fresh = codes("y");
    eq!(
        "replace while on",
        ok("replace", db.replace_recovery_codes(a, &fresh).await)?,
        true
    )?;
    eq!("all new", left().await?, Some(full()))?;
    eq!(
        "old code",
        ok("use", db.use_recovery_code(a, "x-0").await)?,
        false
    )?;
    eq!(
        "new code",
        ok("use", db.use_recovery_code(a, "y-0").await)?,
        true
    )?;
    let twice = vec!["d".to_owned(), "d".to_owned()];
    fails(
        "replace with a repeated hash",
        db.replace_recovery_codes(a, &twice).await,
        ErrorCode::Conflict,
    )?;
    eq!(
        "refused replace kept codes",
        left().await?,
        Some(full() - 1)
    )?;
    ok("disable", db.disable_two_step(a).await)?;
    eq!(
        "off: no code works",
        ok("use", db.use_recovery_code(a, "y-1").await)?,
        false
    )
}

fn fails_false(r: plumblog_model::Result<bool>, what: &str) -> Check {
    eq!(what, ok(what, r)?, false)
}

/// Turning off removes the row, its codes and the user's challenges; true only if it was on.
pub async fn two_step_disable_removes_everything<S: Store>(db: &S) -> Check {
    let a = with_sessions(db, "a").await?;
    let b = with_sessions(db, "b").await?;
    eq!(
        "off already",
        ok("disable", db.disable_two_step(a).await)?,
        false
    )?;
    ok("start_two_step", db.start_two_step(a, SEALED, T0).await)?;
    eq!(
        "pending gives false",
        ok("disable", db.disable_two_step(a).await)?,
        false
    )?;
    eq!("pending row gone", row(db, a).await?, None)?;
    turn_on(db, a, "a", "x").await?;
    turn_on(db, b, "b", "x").await?;
    for (h, u) in [("ca", a), ("cb", b)] {
        ok("put", db.put_two_step_challenge(h, challenge(u, FAR)).await)?;
    }
    eq!(
        "on gives true",
        ok("disable", db.disable_two_step(a).await)?,
        true
    )?;
    eq!("row gone", row(db, a).await?, None)?;
    eq!(
        "challenge gone",
        ok("take", db.take_two_step_challenge("ca", T0).await)?,
        None
    )?;
    ok("start again", db.start_two_step(a, SEALED, T0).await)?;
    let s = session(a, "a-2nd", Proof::Session("a-new".into()));
    ok(
        "enable with no codes",
        db.enable_two_step(a, SEALED, 9, &[], "a-new", s, T0).await,
    )?;
    eq!(
        "old codes did not come back",
        row(db, a).await?.map(|r| r.recovery_left),
        Some(0)
    )?;
    eq!(
        "b's row kept",
        row(db, b).await?.map(|r| r.recovery_left),
        Some(full())
    )?;
    that(
        "b's challenge kept",
        ok("take", db.take_two_step_challenge("cb", T0).await)?.is_some(),
    )
}

/// A sign-in challenge is taken once; an expired one is gone and gives nothing.
pub async fn two_step_challenges_are_single_use<S: Store>(db: &S) -> Check {
    let a = user(db, "alice").await?;
    let missing = UserId(a.0 + 1000);
    let take = async |h: &str, now: i64| ok("take", db.take_two_step_challenge(h, now).await);
    ok(
        "put",
        db.put_two_step_challenge("c1", challenge(a, T0 + 10)).await,
    )?;
    fails(
        "duplicate hash",
        db.put_two_step_challenge("c1", challenge(a, FAR)).await,
        ErrorCode::Conflict,
    )?;
    fails(
        "unknown user",
        db.put_two_step_challenge("c2", challenge(missing, FAR))
            .await,
        ErrorCode::InvalidInput,
    )?;
    eq!(
        "take",
        take("c1", T0 + 9).await?,
        Some(challenge(a, T0 + 10))
    )?;
    eq!("second take", take("c1", T0 + 9).await?, None)?;
    ok(
        "put",
        db.put_two_step_challenge("c3", challenge(a, T0 + 10)).await,
    )?;
    eq!("at expiry", take("c3", T0 + 10).await?, None)?;
    ok(
        "put again after expiry",
        db.put_two_step_challenge("c3", challenge(a, FAR)).await,
    )?;
    eq!("unknown hash", take("nope", T0).await?, None)?;
    for (h, at) in [("e1", T0), ("e2", T0 + 1), ("e3", T0 + 2)] {
        ok("put", db.put_two_step_challenge(h, challenge(a, at)).await)?;
    }
    eq!(
        "delete_expired (expires_at <= now)",
        ok(
            "delete_expired",
            db.delete_expired_two_step_challenges(T0 + 1).await
        )?,
        2
    )?;
    that("unexpired kept", take("e3", T0).await?.is_some())?;
    that("far one kept", take("c3", T0).await?.is_some())
}

/// Deleting the user deletes their two-step row, codes and challenges.
pub async fn two_step_goes_with_its_user<S: Store>(db: &S) -> Check {
    let a = with_sessions(db, "a").await?;
    let b = with_sessions(db, "b").await?;
    turn_on(db, a, "a", "x").await?;
    turn_on(db, b, "b", "x").await?;
    for (h, u) in [("ca", a), ("cb", b)] {
        ok("put", db.put_two_step_challenge(h, challenge(u, FAR)).await)?;
    }
    ok("delete_user", db.delete_user(&ADMIN, a, T0).await)?;
    eq!("row gone", row(db, a).await?, None)?;
    eq!(
        "challenge gone",
        ok("take", db.take_two_step_challenge("ca", T0).await)?,
        None
    )?;
    eq!(
        "b kept",
        row(db, b).await?.map(|r| r.recovery_left),
        Some(full())
    )?;
    that(
        "b's code works",
        ok("use", db.use_recovery_code(b, "x-0").await)?,
    )?;
    that(
        "b's challenge kept",
        ok("take", db.take_two_step_challenge("cb", T0).await)?.is_some(),
    )
}
