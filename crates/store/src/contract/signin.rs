//! Sign-in rate limits, passkey challenges and first-owner setup.

use plumblog_model::{ErrorCode, Role};

use super::kit::{ADMIN, Check, T0, eq, fails, new_user, ok, user, version_is};
use crate::{
    ChallengePurpose, MAX_FAILURE_KEYS, OWNER_RESET_EXPIRES_KEY, OWNER_RESET_HASH_KEY,
    OWNER_RESET_USER_KEY, Recorded, SETUP_CODE_EXPIRES_KEY, SETUP_CODE_HASH_KEY, Store,
};

const WINDOW: i64 = 900_000;
/// A cap no test reaches, for cases about counting alone.
const NO_CAP: i64 = i64::MAX;

fn pair(r: Recorded) -> (i64, i64) {
    (r.count, r.window_start)
}

/// `adopt_failures`: a limiter key re-made under a new secret keeps its live count.
async fn adopt_carries_a_live_count<S: Store>(db: &S) -> Result<(), String> {
    // A key re-made under a new secret keeps its live count.
    for _ in 0..3 {
        ok(
            "record_failure",
            db.record_failure("old", T0 + 100, WINDOW, NO_CAP).await,
        )?;
    }
    ok(
        "record_failure",
        db.record_failure("new", T0 + 200, WINDOW, NO_CAP).await,
    )?;
    ok(
        "adopt_failures",
        db.adopt_failures("old", "new", T0 + 300, WINDOW).await,
    )?;
    eq!(
        "adopted: the larger count, the earlier window, the old key gone",
        ok(
            "failures",
            db.failures(&["old", "new"], T0 + 300, WINDOW).await
        )?,
        vec![(0, 0), (3, T0 + 100)],
    )?;
    ok(
        "adopt_failures absent",
        db.adopt_failures("old", "new", T0 + 300, WINDOW).await,
    )?;
    ok(
        "adopt_failures same",
        db.adopt_failures("new", "new", T0 + 300, WINDOW).await,
    )?;
    eq!(
        "absent or same changes nothing",
        ok("failures", db.failures(&["new"], T0 + 300, WINDOW).await)?,
        vec![(3, T0 + 100)],
    )?;
    ok(
        "record_failure",
        db.record_failure("ended", T0, WINDOW, NO_CAP).await,
    )?;
    ok(
        "adopt_failures ended",
        db.adopt_failures("ended", "fresh", T0 + WINDOW + 1, WINDOW)
            .await,
    )?;
    eq!(
        "an ended window is dropped, not carried",
        ok(
            "failures",
            db.failures(&["ended", "fresh"], T0 + WINDOW + 1, WINDOW)
                .await
        )?,
        vec![(0, 0), (0, 0)],
    )?;
    Ok(())
}

pub async fn login_failures_count_and_restart<S: Store>(db: &S) -> Check {
    eq!(
        "first failure",
        ok(
            "record_failure",
            db.record_failure("k", T0, WINDOW, NO_CAP).await.map(pair)
        )?,
        (1, T0),
    )?;
    eq!(
        "second failure",
        ok(
            "record_failure",
            db.record_failure("k", T0 + 10, WINDOW, NO_CAP)
                .await
                .map(pair)
        )?,
        (2, T0),
    )?;
    eq!(
        "failure 1 ms before the window ends counts in it",
        ok(
            "record_failure",
            db.record_failure("k", T0 + WINDOW - 1, WINDOW, NO_CAP)
                .await
                .map(pair)
        )?,
        (3, T0),
    )?;
    eq!(
        "failure at exactly the window end restarts it",
        ok(
            "record_failure",
            db.record_failure("k", T0 + WINDOW, WINDOW, NO_CAP)
                .await
                .map(pair)
        )?,
        (1, T0 + WINDOW),
    )?;
    eq!(
        "restarted window counts on",
        ok(
            "record_failure",
            db.record_failure("k", T0 + WINDOW + 1, WINDOW, NO_CAP)
                .await
                .map(pair)
        )?,
        (2, T0 + WINDOW),
    )?;
    ok("forgive_failure", db.forgive_failure("k").await)?;
    eq!(
        "forgiven: one less, same window",
        ok(
            "failures",
            db.failures(&["k"], T0 + WINDOW + 1, WINDOW).await
        )?,
        vec![(1, T0 + WINDOW)],
    )?;
    ok("forgive_failure", db.forgive_failure("k").await)?;
    ok("forgive_failure when gone", db.forgive_failure("k").await)?;
    eq!(
        "forgiving the last one removes the row",
        ok(
            "failures",
            db.failures(&["k"], T0 + WINDOW + 1, WINDOW).await
        )?,
        vec![(0, 0)],
    )?;
    ok("forgive_failure absent", db.forgive_failure("zz").await)?;
    ok("clear_failures", db.clear_failures("k").await)?;
    ok("clear_failures absent", db.clear_failures("k").await)?;
    eq!(
        "after clearing a failure starts at 1",
        ok(
            "record_failure",
            db.record_failure("k", T0 + WINDOW + 2, WINDOW, NO_CAP)
                .await
                .map(pair)
        )?,
        (1, T0 + WINDOW + 2),
    )?;
    adopt_carries_a_live_count(db).await?;
    version_is(db, "failures", 1).await
}

pub async fn login_failures_multi_key_read<S: Store>(db: &S) -> Check {
    for _ in 0..3 {
        ok(
            "record_failure a",
            db.record_failure("a", T0, WINDOW, NO_CAP).await.map(pair),
        )?;
    }
    ok(
        "record_failure b",
        db.record_failure("b", T0 + 5, WINDOW, NO_CAP)
            .await
            .map(pair),
    )?;
    eq!(
        "in the order given; missing reads as 0",
        ok(
            "failures",
            db.failures(&["b", "missing", "a", "b"], T0 + 5, WINDOW)
                .await
        )?,
        vec![(1, T0 + 5), (0, 0), (3, T0), (1, T0 + 5)],
    )?;
    eq!(
        "a window that ended reads as 0, even at exactly its end",
        ok(
            "failures",
            db.failures(&["a", "b"], T0 + WINDOW, WINDOW).await
        )?,
        vec![(0, 0), (1, T0 + 5)],
    )?;
    eq!(
        "no keys",
        ok("failures none", db.failures(&[], T0, WINDOW).await)?,
        Vec::<(i64, i64)>::new(),
    )?;
    let many = vec!["k"; MAX_FAILURE_KEYS + 1];
    fails(
        "failures over the key cap",
        db.failures(&many, T0, WINDOW).await,
        ErrorCode::InvalidInput,
    )?;
    let full = vec!["a"; MAX_FAILURE_KEYS];
    eq!(
        "failures at the key cap",
        ok("failures cap", db.failures(&full, T0, WINDOW).await)?.len(),
        MAX_FAILURE_KEYS,
    )?;
    eq!(
        "reading never resets an ended window",
        ok(
            "record_failure a",
            db.record_failure("a", T0 + 1, WINDOW, NO_CAP)
                .await
                .map(pair)
        )?,
        (4, T0),
    )
}

pub async fn login_failures_stop_at_the_cap<S: Store>(db: &S) -> Check {
    let rec = |now: i64| db.record_failure("k", now, WINDOW, 3);
    for (count, now) in [(1, T0), (2, T0 + 1), (3, T0 + 2)] {
        eq!(
            "counted below the cap",
            ok("record_failure", rec(now).await)?,
            Recorded {
                count,
                window_start: T0,
                counted: true,
            },
        )?;
    }
    let locked = Recorded {
        count: 3,
        window_start: T0,
        counted: false,
    };
    eq!(
        "at the cap: not counted, row as it is",
        ok("record_failure", rec(T0 + 3).await)?,
        locked,
    )?;
    eq!("before() reads the stored count", locked.before(), 3)?;
    eq!(
        "still not counted 1 ms before the window ends",
        ok("record_failure", rec(T0 + WINDOW - 1).await)?,
        locked,
    )?;
    eq!(
        "unchanged",
        ok("failures", db.failures(&["k"], T0 + 4, WINDOW).await)?,
        vec![(3, T0)],
    )?;
    eq!(
        "a lower cap leaves a fuller row alone too",
        ok(
            "record_failure",
            db.record_failure("k", T0 + 5, WINDOW, 2).await
        )?,
        locked,
    )?;
    eq!(
        "the window's end restarts it, counted",
        ok("record_failure", rec(T0 + WINDOW).await)?,
        Recorded {
            count: 1,
            window_start: T0 + WINDOW,
            counted: true,
        },
    )?;
    eq!(
        "a new key under cap 1 is counted once",
        ok(
            "record_failure",
            db.record_failure("one", T0, WINDOW, 1).await
        )?
        .counted,
        true,
    )?;
    eq!(
        "then not",
        ok(
            "record_failure",
            db.record_failure("one", T0, WINDOW, 1).await
        )?
        .counted,
        false,
    )?;
    version_is(db, "capped failures", 1).await
}

pub async fn login_failures_count_capped<S: Store>(db: &S) -> Check {
    let count = |now: i64| db.count_capped("g", now, WINDOW, 2);
    eq!(
        "first counts 1",
        ok("count_capped", count(T0).await)?,
        Some(1)
    )?;
    eq!("then 2", ok("count_capped", count(T0 + 1).await)?, Some(2))?;
    eq!(
        "at the cap: not counted",
        ok("count_capped", count(T0 + 2).await)?,
        None
    )?;
    eq!(
        "still not, 1 ms before the window ends",
        ok("count_capped", count(T0 + WINDOW - 1).await)?,
        None,
    )?;
    eq!(
        "the row is left as it is",
        ok("failures", db.failures(&["g"], T0 + 3, WINDOW).await)?,
        vec![(2, T0)],
    )?;
    eq!(
        "the window's end restarts it",
        ok("count_capped", count(T0 + WINDOW).await)?,
        Some(1),
    )?;
    eq!(
        "restarted at now",
        ok("failures", db.failures(&["g"], T0 + WINDOW, WINDOW).await)?,
        vec![(1, T0 + WINDOW)],
    )?;
    eq!(
        "shares rows with record_failure",
        ok(
            "record_failure",
            db.record_failure("g", T0 + WINDOW, WINDOW, 2).await
        )?,
        Recorded {
            count: 2,
            window_start: T0 + WINDOW,
            counted: true,
        },
    )?;
    eq!(
        "so a capped row stops it too",
        ok("count_capped", count(T0 + WINDOW + 1).await)?,
        None,
    )?;
    version_is(db, "count_capped", 1).await
}

pub async fn login_failures_sweep_is_bounded<S: Store>(db: &S) -> Check {
    for k in ["e1", "e2", "e3"] {
        ok(
            "record ended",
            db.record_failure(k, T0, WINDOW, NO_CAP).await,
        )?;
    }
    ok(
        "record open",
        db.record_failure("open", T0 + WINDOW, WINDOW, NO_CAP).await,
    )?;
    let now = T0 + WINDOW;
    eq!(
        "at most the limit",
        ok("sweep", db.delete_ended_failures(now, WINDOW, 2).await)?,
        2,
    )?;
    eq!(
        "the rest next time",
        ok("sweep", db.delete_ended_failures(now, WINDOW, 2).await)?,
        1,
    )?;
    eq!(
        "nothing left to sweep",
        ok("sweep", db.delete_ended_failures(now, WINDOW, 2).await)?,
        0,
    )?;
    eq!(
        "open window kept",
        ok(
            "failures",
            db.failures(&["open", "e1", "e2", "e3"], now, WINDOW).await
        )?,
        vec![(1, T0 + WINDOW), (0, 0), (0, 0), (0, 0)],
    )?;
    eq!(
        "limit 0 deletes nothing",
        ok(
            "sweep",
            db.delete_ended_failures(T0 + 3 * WINDOW, WINDOW, 0).await
        )?,
        0,
    )?;
    version_is(db, "sweep", 1).await
}

pub async fn challenges_are_single_use<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    ok(
        "put register",
        db.put_challenge("r", ChallengePurpose::Register, Some(u), T0 + 100)
            .await,
    )?;
    ok(
        "put login",
        db.put_challenge("l", ChallengePurpose::Login, None, T0 + 100)
            .await,
    )?;
    fails(
        "put duplicate hash",
        db.put_challenge("r", ChallengePurpose::Login, None, T0 + 100)
            .await,
        ErrorCode::Conflict,
    )?;
    let ghost = user(db, "ghost").await?;
    ok("delete_user ghost", db.delete_user(&ADMIN, ghost, T0).await)?;
    fails(
        "put for a missing user",
        db.put_challenge("x", ChallengePurpose::Register, Some(ghost), T0 + 100)
            .await,
        ErrorCode::InvalidInput,
    )?;

    eq!(
        "take with the wrong purpose",
        ok(
            "take",
            db.take_challenge("r", ChallengePurpose::Login, T0).await
        )?,
        None,
    )?;
    eq!(
        "take register (wrong purpose left it alone)",
        ok(
            "take",
            db.take_challenge("r", ChallengePurpose::Register, T0).await
        )?,
        Some(Some(u)),
    )?;
    eq!(
        "second take",
        ok(
            "take",
            db.take_challenge("r", ChallengePurpose::Register, T0).await
        )?,
        None,
    )?;
    eq!(
        "take login challenge 1 ms before expiry",
        ok(
            "take",
            db.take_challenge("l", ChallengePurpose::Login, T0 + 99)
                .await
        )?,
        Some(None),
    )?;
    eq!(
        "take unknown",
        ok(
            "take",
            db.take_challenge("nope", ChallengePurpose::Login, T0).await
        )?,
        None,
    )?;
    version_is(db, "challenges", 1).await
}

pub async fn challenges_expire<S: Store>(db: &S) -> Check {
    for (hash, at) in [("e1", T0), ("e2", T0 + 1), ("e3", T0 + 2)] {
        ok(
            "put",
            db.put_challenge(hash, ChallengePurpose::Login, None, at)
                .await,
        )?;
    }
    eq!(
        "take at exactly expires_at",
        ok(
            "take",
            db.take_challenge("e1", ChallengePurpose::Login, T0).await
        )?,
        None,
    )?;
    eq!(
        "the expired take deleted it",
        ok(
            "take",
            db.take_challenge("e1", ChallengePurpose::Login, T0 - 1)
                .await
        )?,
        None,
    )?;
    eq!(
        "delete_expired removes expires_at <= now",
        ok(
            "delete_expired_challenges",
            db.delete_expired_challenges(T0 + 1).await
        )?,
        1,
    )?;
    eq!(
        "an unexpired one is kept",
        ok(
            "take",
            db.take_challenge("e3", ChallengePurpose::Login, T0 + 1)
                .await
        )?,
        Some(None),
    )?;
    eq!(
        "nothing left to delete",
        ok(
            "delete_expired_challenges",
            db.delete_expired_challenges(T0 + 100).await
        )?,
        0,
    )
}

pub async fn challenges_cascade_on_user_delete<S: Store>(db: &S) -> Check {
    let mut o = new_user("owner");
    o.role = Role::Owner;
    ok("create_user owner", db.create_user(o).await)?;
    let w = user(db, "writer").await?;
    ok(
        "put",
        db.put_challenge("w", ChallengePurpose::Register, Some(w), T0 + 100)
            .await,
    )?;
    ok(
        "put",
        db.put_challenge("l", ChallengePurpose::Login, None, T0 + 100)
            .await,
    )?;
    ok("delete_user", db.delete_user(&ADMIN, w, T0).await)?;
    eq!(
        "the deleted user's challenge is gone",
        ok(
            "take",
            db.take_challenge("w", ChallengePurpose::Register, T0).await
        )?,
        None,
    )?;
    eq!(
        "other challenges stay",
        ok(
            "take",
            db.take_challenge("l", ChallengePurpose::Login, T0).await
        )?,
        Some(None),
    )
}

async fn setup_keys<S: Store>(db: &S) -> super::kit::Got<(Option<String>, Option<String>)> {
    Ok((
        ok("get hash", db.get_setting(SETUP_CODE_HASH_KEY).await)?,
        ok("get expiry", db.get_setting(SETUP_CODE_EXPIRES_KEY).await)?,
    ))
}

pub async fn setup_refuses_bad_codes<S: Store>(db: &S) -> Check {
    fails(
        "setup without a code",
        db.create_first_owner("c", new_user("a"), T0).await,
        ErrorCode::SetupInvalid,
    )?;
    ok("put_setup_code", db.put_setup_code("c", T0 + 100, T0).await)?;
    eq!(
        "setup keys as JSON",
        setup_keys(db).await?,
        (Some("\"c\"".to_owned()), Some((T0 + 100).to_string())),
    )?;
    fails(
        "wrong code",
        db.create_first_owner("d", new_user("a"), T0).await,
        ErrorCode::SetupInvalid,
    )?;
    fails(
        "code at exactly its expiry",
        db.create_first_owner("c", new_user("a"), T0 + 100).await,
        ErrorCode::SetupInvalid,
    )?;
    ok(
        "garble the expiry",
        db.put_setting(SETUP_CODE_EXPIRES_KEY, "\"9999999999999\"", T0)
            .await,
    )?;
    fails(
        "expiry that is not a JSON integer",
        db.create_first_owner("c", new_user("a"), T0).await,
        ErrorCode::SetupInvalid,
    )?;
    eq!(
        "refused setups create no user",
        ok("list_users", db.list_users().await)?.len(),
        0,
    )?;
    eq!(
        "refused setups keep the code",
        setup_keys(db).await?.0,
        Some("\"c\"".to_owned()),
    )
}

pub async fn setup_creates_first_owner_once<S: Store>(db: &S) -> Check {
    ok(
        "put_setup_code",
        db.put_setup_code("old", T0 + 50, T0).await,
    )?;
    ok(
        "put_setup_code replaces",
        db.put_setup_code("c", T0 + 100, T0).await,
    )?;
    fails(
        "replaced code",
        db.create_first_owner("old", new_user("a"), T0).await,
        ErrorCode::SetupInvalid,
    )?;
    eq!(
        "open on a fresh site",
        ok("setup_open", db.setup_open().await)?,
        true
    )?;
    let mut nu = new_user("first");
    nu.role = Role::Writer;
    let id = ok(
        "create_first_owner",
        db.create_first_owner("c", nu, T0 + 99).await,
    )?;
    let u = ok("get_user", db.get_user(id).await)?;
    eq!(
        "first user is an owner whatever role was asked",
        (u.login.as_str(), u.role),
        ("first", Role::Owner),
    )?;
    eq!(
        "closed once a user exists",
        ok("setup_open", db.setup_open().await)?,
        false
    )?;
    eq!(
        "success consumes the code",
        setup_keys(db).await?,
        (None, None),
    )?;
    fails(
        "same code again",
        db.create_first_owner("c", new_user("b"), T0 + 99).await,
        ErrorCode::SetupInvalid,
    )?;
    ok(
        "put_setup_code again",
        db.put_setup_code("n", T0 + 500, T0).await,
    )?;
    fails(
        "valid code once a user exists",
        db.create_first_owner("n", new_user("b"), T0 + 99).await,
        ErrorCode::SetupInvalid,
    )?;
    eq!(
        "still one user",
        ok("list_users", db.list_users().await)?.len(),
        1,
    )?;
    // Readers never see the setup keys or need the first user's pages yet.
    version_is(db, "setup", 1).await
}

async fn reset_keys<S: Store>(db: &S) -> super::kit::Got<[Option<String>; 3]> {
    Ok([
        ok("get hash", db.get_setting(OWNER_RESET_HASH_KEY).await)?,
        ok("get user", db.get_setting(OWNER_RESET_USER_KEY).await)?,
        ok("get expiry", db.get_setting(OWNER_RESET_EXPIRES_KEY).await)?,
    ])
}

/// The owner reset code: single use, bound to its user, refused once expired, replaced by a
/// newer one, and a wrong code changes nothing.
pub async fn owner_reset_is_single_use<S: Store>(db: &S) -> Check {
    let a = user(db, "a").await?;
    let b = user(db, "b").await?;
    eq!(
        "no code",
        ok("take", db.take_owner_reset("c", T0).await)?,
        None,
    )?;
    ok(
        "put old",
        db.put_owner_reset("old", b, T0 + 50, false, T0).await,
    )?;
    ok(
        "put replaces",
        db.put_owner_reset("c", a, T0 + 100, false, T0).await,
    )?;
    eq!(
        "reset keys as JSON",
        reset_keys(db).await?,
        [
            Some("\"c\"".to_owned()),
            Some(a.0.to_string()),
            Some((T0 + 100).to_string()),
        ],
    )?;
    eq!(
        "replaced code",
        ok("take old", db.take_owner_reset("old", T0).await)?,
        None,
    )?;
    eq!(
        "wrong code",
        ok("take wrong", db.take_owner_reset("d", T0).await)?,
        None,
    )?;
    eq!(
        "a wrong code keeps the right one",
        reset_keys(db).await?[0].clone(),
        Some("\"c\"".to_owned()),
    )?;
    eq!(
        "right code gives its own user",
        ok("take", db.take_owner_reset("c", T0 + 99).await)?,
        Some(a),
    )?;
    eq!(
        "taking consumes it",
        reset_keys(db).await?,
        [None, None, None]
    )?;
    eq!(
        "same code again",
        ok("take again", db.take_owner_reset("c", T0 + 99).await)?,
        None,
    )?;
    ok(
        "put expiring",
        db.put_owner_reset("e", b, T0 + 100, false, T0).await,
    )?;
    eq!(
        "code at exactly its expiry",
        ok("take expired", db.take_owner_reset("e", T0 + 100).await)?,
        None,
    )?;
    eq!(
        "an expired code is deleted too",
        reset_keys(db).await?,
        [None, None, None],
    )?;
    // Readers never see the reset keys.
    version_is(db, "owner reset", 1).await?;
    ok(
        "put garbled",
        db.put_owner_reset("g", b, T0 + 100, false, T0).await,
    )?;
    ok(
        "garble the expiry",
        db.put_setting(OWNER_RESET_EXPIRES_KEY, "\"9999999999999\"", T0)
            .await,
    )?;
    eq!(
        "expiry that is not a JSON integer",
        ok("take garbled", db.take_owner_reset("g", T0).await)?,
        None,
    )
}

/// The first stored site id wins; later calls get it back and write nothing visible.
pub async fn site_id_is_set_once<S: Store>(db: &S) -> Check {
    let first = ok("ensure_site_id", db.ensure_site_id("\"one\"", T0).await)?;
    eq!("first call stores its value", first.as_str(), "\"one\"")?;
    let again = ok("ensure_site_id", db.ensure_site_id("\"two\"", T0 + 1).await)?;
    eq!("second call keeps the first", again.as_str(), "\"one\"")?;
    let stored = ok("get_setting", db.get_setting(crate::SITE_ID_KEY).await)?;
    eq!("stored value", stored.as_deref(), Some("\"one\""))?;
    version_is(db, "ensure_site_id", 1).await?;
    // The known-device key works the same way, under its own key, and is internal.
    let key = ok(
        "ensure_device_key",
        db.ensure_device_key("\"k1\"", T0).await,
    )?;
    eq!("first device key stored", key.as_str(), "\"k1\"")?;
    let again = ok(
        "ensure_device_key",
        db.ensure_device_key("\"k2\"", T0).await,
    )?;
    eq!("device key kept", again.as_str(), "\"k1\"")?;
    eq!(
        "site id untouched",
        ok("get_setting", db.get_setting(crate::SITE_ID_KEY).await)?.as_deref(),
        Some("\"one\""),
    )?;
    eq!(
        "device key is internal",
        crate::is_internal_setting(crate::DEVICE_KEY_KEY),
        true,
    )?;
    // Forgetting it lets the next sign-in store a new one; nothing else changes.
    eq!(
        "forget_device_key",
        ok("forget_device_key", db.forget_device_key().await)?,
        true,
    )?;
    eq!(
        "forget_device_key again",
        ok("forget_device_key", db.forget_device_key().await)?,
        false,
    )?;
    let fresh = ok(
        "ensure_device_key",
        db.ensure_device_key("\"k3\"", T0 + 2).await,
    )?;
    eq!("a new key after forgetting", fresh.as_str(), "\"k3\"")?;
    eq!(
        "site id still untouched",
        ok("get_setting", db.get_setting(crate::SITE_ID_KEY).await)?.as_deref(),
        Some("\"one\""),
    )?;
    version_is(db, "ensure_device_key", 1).await
}

/// Renewal moves the expiry of a live session only; it never revives an expired one.
pub async fn session_renewal<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let new = |hash: &str, expires_at: i64| crate::NewSession {
        token_hash: hash.into(),
        user_id: u,
        created_at: T0,
        expires_at,
        proof: crate::Proof::Unchecked,
    };
    ok("live", db.create_session(new("live", T0 + 100)).await)?;
    ok("dead", db.create_session(new("dead", T0 + 10)).await)?;
    let renewed = ok(
        "renew live",
        db.renew_session("live", T0 + 500, T0 + 50).await,
    )?;
    eq!("live session renewed", renewed, true)?;
    let s = ok("find live", db.find_session("live", T0 + 400).await)?;
    eq!("new expiry holds", s.map(|s| s.expires_at), Some(T0 + 500))?;
    let revived = ok(
        "renew dead",
        db.renew_session("dead", T0 + 500, T0 + 50).await,
    )?;
    eq!("expired session not revived", revived, false)?;
    let absent = ok("renew absent", db.renew_session("nope", T0 + 500, T0).await)?;
    eq!("absent session", absent, false)?;
    let s = ok("find dead", db.find_session("dead", T0).await)?;
    eq!(
        "expired session keeps its expiry",
        s.map(|s| s.expires_at),
        Some(T0 + 10)
    )
}
