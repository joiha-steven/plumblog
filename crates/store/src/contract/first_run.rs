//! First-run setup of a site installed without `blog` (the Deploy to Cloudflare button): the
//! keys the Worker makes for itself and the first owner from `SETUP_SECRET`.

use plumblog_model::{ErrorCode, Role};

use super::kit::{Check, T0, eq, fails, new_user, ok, version_is};
use crate::{GENERATED_KEY_NAMES, ORIGIN_KEY, SETUP_CODE_EXPIRES_KEY, SETUP_CODE_HASH_KEY, Store};

/// Insert-if-absent then read: the first value stays, a second writer gets it back, the
/// names are fixed, nothing lands in settings and readers see no version change.
pub async fn generated_keys_round_trip<S: Store>(db: &S) -> Check {
    for &name in GENERATED_KEY_NAMES {
        eq!(
            "none on a fresh site",
            ok("generated_key", db.generated_key(name).await)?,
            None,
        )?;
        let first = ok(
            "ensure first",
            db.ensure_generated_key(name, "first", T0).await,
        )?;
        eq!("the first writer's value", first.as_str(), "first")?;
        let second = ok(
            "ensure second",
            db.ensure_generated_key(name, "second", T0 + 1).await,
        )?;
        eq!(
            "a racing second writer gets the first value",
            second.as_str(),
            "first",
        )?;
        eq!(
            "read back",
            ok("generated_key", db.generated_key(name).await)?,
            Some("first".to_owned()),
        )?;
        eq!(
            "never a setting",
            ok("get_setting", db.get_setting(name).await)?,
            None,
        )?;
    }
    fails(
        "an unknown name",
        db.ensure_generated_key("TURNSTILE_SECRET", "x", T0).await,
        ErrorCode::InvalidInput,
    )?;
    fails(
        "an unknown name, read",
        db.generated_key("SETUP_SECRET").await,
        ErrorCode::InvalidInput,
    )?;
    fails(
        "an empty value",
        db.ensure_generated_key("LIMIT_KEY", "", T0).await,
        ErrorCode::InvalidInput,
    )?;
    eq!(
        "settings stay empty",
        ok("all_settings", db.all_settings().await)?.len(),
        0,
    )?;
    version_is(db, "generated keys", 1).await
}

/// The secret path: owner whatever role was asked, origin written when absent, any pending
/// setup code spent, and closed for good once a user exists.
pub async fn setup_by_secret_creates_first_owner_once<S: Store>(db: &S) -> Check {
    ok("put_setup_code", db.put_setup_code("c", T0 + 100, T0).await)?;
    let mut nu = new_user("first");
    nu.role = Role::Writer;
    let id = ok(
        "create_first_owner_by_secret",
        db.create_first_owner_by_secret(nu, "\"https://a.example\"", T0)
            .await,
    )?;
    let u = ok("get_user", db.get_user(id).await)?;
    eq!(
        "an owner whatever role was asked",
        (u.login.as_str(), u.role),
        ("first", Role::Owner),
    )?;
    eq!(
        "origin from the claim",
        ok("get origin", db.get_setting(ORIGIN_KEY).await)?,
        Some("\"https://a.example\"".to_owned()),
    )?;
    eq!(
        "a pending setup code is spent",
        (
            ok("hash", db.get_setting(SETUP_CODE_HASH_KEY).await)?,
            ok("expiry", db.get_setting(SETUP_CODE_EXPIRES_KEY).await)?,
        ),
        (None, None),
    )?;
    // Pages build their links on the origin it wrote (D1: the settings trigger, 0039).
    version_is(db, "setup by secret (origin written)", 2).await?;
    fails(
        "a second claim",
        db.create_first_owner_by_secret(new_user("second"), "\"https://b.example\"", T0 + 1)
            .await,
        ErrorCode::SetupInvalid,
    )?;
    eq!(
        "the second claim changed no origin",
        ok("get origin", db.get_setting(ORIGIN_KEY).await)?,
        Some("\"https://a.example\"".to_owned()),
    )?;
    eq!(
        "still one user",
        ok("list_users", db.list_users().await)?.len(),
        1,
    )?;
    version_is(db, "a refused second claim", 2).await
}

/// An origin already stored (a `blog setup` install) is never overwritten by the claim.
pub async fn setup_by_secret_keeps_a_stored_origin<S: Store>(db: &S) -> Check {
    ok(
        "put origin",
        db.put_setting(ORIGIN_KEY, "\"https://cli.example\"", T0)
            .await,
    )?;
    ok(
        "create_first_owner_by_secret",
        db.create_first_owner_by_secret(new_user("first"), "\"https://other.example\"", T0)
            .await,
    )?;
    eq!(
        "the stored origin stays",
        ok("get origin", db.get_setting(ORIGIN_KEY).await)?,
        Some("\"https://cli.example\"".to_owned()),
    )
}
