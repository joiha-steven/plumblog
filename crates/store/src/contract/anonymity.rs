//! Anonymity mode (docs/decisions/2026-12-05-anonymity-mode.md): what the store keeps with the
//! switch off, on, and after the sweep.

use plumblog_model::{ErrorCode, Role, TokenScope, UserId};
use plumblog_syslog::EventKind;

use super::kit::{ADMIN, Check, Got, T0, eq, event, fails, new_user, ok, that, version};
use crate::anonymity::{ZONE_SETTING, log_cut_ms};
use crate::{LogQuery, NewInvite, NewPasskey, NewToken, Store, TokenLookup};

const DAY: u64 = 24 * 60 * 60 * 1000;
/// "Now" of the sweep cases: 30 days in, so 7 days back is a real cut.
const NOW: u64 = 30 * DAY;

async fn set<S: Store>(db: &S, on: bool) -> Check {
    let v = if on { "true" } else { "false" };
    ok(
        "put_setting anonymity",
        db.put_setting("anonymity", v, T0).await,
    )
}

async fn owner<S: Store>(db: &S, login: &str) -> Got<UserId> {
    let mut nu = new_user(login);
    nu.role = Role::Owner;
    ok("create_user owner", db.create_user(nu).await)
}

fn passkey(user: UserId, cred: &str) -> NewPasskey {
    NewPasskey {
        user_id: user,
        credential_id: cred.into(),
        public_key: "pk".into(),
        sign_count: 0,
        name: "Alice's phone".into(),
        created_at: T0,
        proof: crate::Proof::Unchecked,
    }
}

fn token(user: UserId, hash: &str) -> NewToken {
    NewToken {
        user_id: user,
        name: "ci".into(),
        token_hash: hash.into(),
        scope: TokenScope::Writer,
        created_at: T0,
        expires_at: None,
        proof: crate::Proof::Unchecked,
    }
}

fn invite(by: UserId, code: &str) -> NewInvite {
    NewInvite {
        code_hash: code.into(),
        role: Role::Writer,
        created_by: by,
        created_at: T0,
        expires_at: T0 + 10_000,
        proof: crate::Proof::Unchecked,
    }
}

async fn kinds<S: Store>(db: &S) -> Got<Vec<EventKind>> {
    let q = LogQuery {
        limit: 100,
        ..LogQuery::default()
    };
    Ok(ok("query_log", db.query_log(q).await)?
        .iter()
        .map(|e| e.event.kind())
        .collect())
}

/// A `plugin.log` keeps its level and code but not the plugin's `detail` while the switch is
/// on, and keeps all of it while off.
pub async fn anonymity_drops_plugin_log_detail<S: Store>(db: &S) -> Check {
    let line = |at| -> Got<_> {
        Ok(event(at, EventKind::PluginLog, None)?
            .field("level", "warn")
            .field("entry", "feed_down")
            .field("detail", "plugin text"))
    };
    ok("append", db.append(line(T0 as u64)?).await)?;
    set(db, true).await?;
    ok("append", db.append(line(T0 as u64 + 1)?).await)?;
    let q = LogQuery {
        limit: 10,
        ..LogQuery::default()
    };
    let rows = ok("query_log", db.query_log(q).await)?;
    let has = |at: u64, k: &str| {
        rows.iter()
            .find(|e| e.event.at_ms() == at)
            .is_some_and(|e| e.event.fields().iter().any(|(f, _)| f == k))
    };
    that("off keeps detail", has(T0 as u64, "detail"))?;
    that("on drops detail", !has(T0 as u64 + 1, "detail"))?;
    that("on keeps the code", has(T0 as u64 + 1, "entry"))
}

/// Off (no row, then `false`): every write keeps what it always kept, and the sweep is a no-op.
pub async fn anonymity_off_keeps_everything<S: Store>(db: &S) -> Check {
    let o = owner(db, "owner").await?;
    for step in ["no row", "false"] {
        if step == "false" {
            set(db, false).await?;
        }
        let cred = format!("c-{step}");
        let k = ok("add_passkey", db.add_passkey(passkey(o, &cred)).await)?;
        ok("touch_passkey", db.touch_passkey(k, 0, T0 + 1).await)?;
        let p = ok("find_passkey", db.find_passkey(&cred).await)?.ok_or("passkey gone")?;
        eq!(
            &format!("{step}: passkey name and time kept"),
            (p.name.as_str(), p.last_used_at),
            ("Alice's phone", Some(T0 + 1))
        )?;
        let t = ok("create_token", db.create_token(token(o, &cred)).await)?;
        ok("revoke_token", db.revoke_token(t, T0 + 2).await)?;
        that(
            &format!("{step}: revoked token kept"),
            ok("list_tokens", db.list_tokens(o).await)?
                .iter()
                .any(|x| x.id == t && x.revoked_at == Some(T0 + 2)),
        )?;
        let id = ok(
            "append sign-in",
            db.append(event(T0 as u64, EventKind::SignIn, Some(o))?)
                .await,
        )?;
        that(&format!("{step}: sign-in stored"), id > 0)?;
    }
    ok("create_invite", db.create_invite(invite(o, "inv")).await)?;
    ok(
        "accept_invite",
        db.accept_invite("inv", new_user("newbie"), T0 + 3).await,
    )?;
    eq!(
        "used invite kept",
        ok("list_invites", db.list_invites().await)?.len(),
        1
    )?;
    ok(
        "put zone",
        db.put_setting(ZONE_SETTING, "\"Asia/Ho_Chi_Minh\"", T0)
            .await,
    )?;
    let v = version(db).await?;
    let swept = ok("anonymity_sweep", db.anonymity_sweep(NOW, 100).await)?;
    eq!("sweep while off deletes no log row", swept.log, 0)?;
    eq!(
        "sweep while off keeps the zone",
        ok("get zone", db.get_setting(ZONE_SETTING).await)?.is_some(),
        true
    )?;
    eq!("sweep while off bumps nothing", version(db).await?, v)?;
    eq!("sign-ins still in the log", kinds(db).await?.len(), 2)
}

/// On: each write stores nothing the mode forbids, whichever path makes it.
pub async fn anonymity_on_stores_nothing_forbidden<S: Store>(db: &S) -> Check {
    let o = owner(db, "owner").await?;
    let second = owner(db, "second").await?;
    set(db, true).await?;

    let k = ok("add_passkey", db.add_passkey(passkey(o, "c1")).await)?;
    let p = ok("find_passkey", db.find_passkey("c1").await)?.ok_or("passkey gone")?;
    eq!("new passkey has no name", p.name.as_str(), "")?;
    eq!(
        "touch accepts the counter",
        ok("touch_passkey", db.touch_passkey(k, 5, T0 + 1).await)?,
        true
    )?;
    let p = ok("find_passkey", db.find_passkey("c1").await)?.ok_or("passkey gone")?;
    eq!(
        "counter kept, no last-used time",
        (p.sign_count, p.last_used_at),
        (5, None)
    )?;

    let t = ok("create_token", db.create_token(token(o, "h1")).await)?;
    ok("revoke_token", db.revoke_token(t, T0 + 2).await)?;
    eq!(
        "revoked token deleted",
        ok("list_tokens", db.list_tokens(o).await)?.len(),
        0
    )?;
    that(
        "a deleted token is refused like an unknown one",
        matches!(
            ok("lookup_token", db.lookup_token("h1", T0 + 3).await)?,
            TokenLookup::Unknown
        ),
    )?;
    // Disabling revokes through another statement: the trigger still deletes.
    ok("create_token", db.create_token(token(second, "h2")).await)?;
    ok(
        "set_disabled",
        db.set_disabled(&ADMIN, second, Some(T0 + 4), T0 + 4).await,
    )?;
    eq!(
        "disabled user's tokens deleted",
        ok("list_tokens", db.list_tokens(second).await)?.len(),
        0
    )?;

    ok("create_invite", db.create_invite(invite(o, "inv")).await)?;
    let joined = ok(
        "accept_invite",
        db.accept_invite("inv", new_user("newbie"), T0 + 5).await,
    )?;
    that(
        "the invite still made its user",
        ok("get_user", db.get_user(joined).await).is_ok(),
    )?;
    eq!(
        "used invite deleted",
        ok("list_invites", db.list_invites().await)?.len(),
        0
    )?;

    fails(
        "no time zone while on",
        db.put_setting(ZONE_SETTING, "\"Asia/Ho_Chi_Minh\"", T0)
            .await,
        ErrorCode::AnonymityOn,
    )?;
    eq!(
        "the refused zone wrote nothing",
        ok("get zone", db.get_setting(ZONE_SETTING).await)?,
        None
    )?;

    for kind in EventKind::SIGN_IN {
        eq!(
            &format!("{} not stored", kind.as_str()),
            ok("append", db.append(event(T0 as u64, kind, Some(o))?).await)?,
            0
        )?;
    }
    let id = ok(
        "append token_created",
        db.append(event(T0 as u64, EventKind::TokenCreated, Some(o))?)
            .await,
    )?;
    that("other kinds still stored", id > 0)?;
    eq!(
        "log holds only the other kind",
        kinds(db).await?,
        vec![EventKind::TokenCreated]
    )
}

/// Rows written while off are cleared by the sweep once the mode is on; nothing comes back
/// when it is turned off again, and the normal rules apply from then on.
pub async fn anonymity_sweep_clears_and_off_keeps_it_cleared<S: Store>(db: &S) -> Check {
    let o = owner(db, "owner").await?;
    let k = ok("add_passkey", db.add_passkey(passkey(o, "c1")).await)?;
    ok("touch_passkey", db.touch_passkey(k, 0, T0 + 1).await)?;
    let live = ok("create_token", db.create_token(token(o, "live")).await)?;
    let dead = ok("create_token", db.create_token(token(o, "dead")).await)?;
    ok("revoke_token", db.revoke_token(dead, T0).await)?;
    ok("create_invite", db.create_invite(invite(o, "used")).await)?;
    ok("create_invite", db.create_invite(invite(o, "open")).await)?;
    ok(
        "accept_invite",
        db.accept_invite("used", new_user("newbie"), T0 + 2).await,
    )?;
    ok(
        "put zone",
        db.put_setting(ZONE_SETTING, "\"Asia/Ho_Chi_Minh\"", T0)
            .await,
    )?;
    let recent = NOW - DAY;
    let old = log_cut_ms(NOW) - 1;
    for (at, kind) in [
        (old, EventKind::Deploy),
        (old, EventKind::Deploy),
        (recent, EventKind::SignIn),
        (recent, EventKind::Deploy),
    ] {
        ok("append", db.append(event(at, kind, Some(o))?).await)?;
    }
    set(db, true).await?;
    // Turning on alone changes no other row: the sweep does.
    eq!(
        "revoked token waits for the sweep",
        ok("list_tokens", db.list_tokens(o).await)?.len(),
        2
    )?;

    let v = version(db).await?;
    // Limit 1: the oldest row first.
    let first = ok("anonymity_sweep", db.anonymity_sweep(NOW, 1).await)?;
    eq!("one row per pass at limit 1", first.log, 1)?;
    eq!(
        "zone deletion bumps the version once",
        version(db).await?,
        v + 1
    )?;
    let rest = ok("anonymity_sweep", db.anonymity_sweep(NOW, 100).await)?;
    eq!("the other old row and the sign-in", rest.log, 2)?;
    eq!(
        "only the recent deploy stays",
        kinds(db).await?,
        vec![EventKind::Deploy]
    )?;
    eq!(
        "zone deleted",
        ok("get zone", db.get_setting(ZONE_SETTING).await)?,
        None
    )?;
    eq!("no second bump", version(db).await?, v + 1)?;
    let tokens: Vec<i64> = ok("list_tokens", db.list_tokens(o).await)?
        .iter()
        .map(|t| t.id)
        .collect();
    eq!("only the live token stays", tokens, vec![live])?;
    let invites: Vec<String> = ok("list_invites", db.list_invites().await)?
        .into_iter()
        .map(|i| i.code_hash)
        .collect();
    eq!(
        "only the open invite stays",
        invites,
        vec!["open".to_owned()]
    )?;
    let p = ok("find_passkey", db.find_passkey("c1").await)?.ok_or("passkey gone")?;
    eq!(
        "passkey cleared",
        (p.name.as_str(), p.last_used_at),
        ("", None)
    )?;
    eq!(
        "a second sweep finds nothing",
        ok("anonymity_sweep", db.anonymity_sweep(NOW, 100).await)?.log,
        0
    )?;

    off_again(db, o, live).await
}

/// Switching off after a sweep: nothing comes back, and the normal rules apply again.
async fn off_again<S: Store>(db: &S, o: UserId, live: i64) -> Check {
    set(db, false).await?;
    ok(
        "off: a zone is taken again",
        db.put_setting(ZONE_SETTING, "\"Asia/Ho_Chi_Minh\"", T0)
            .await,
    )?;
    let p = ok("find_passkey", db.find_passkey("c1").await)?.ok_or("passkey gone")?;
    eq!(
        "off brings no name back",
        (p.name.as_str(), p.last_used_at),
        ("", None)
    )?;
    ok("revoke_token", db.revoke_token(live, T0 + 9).await)?;
    eq!(
        "off: a revoked token is kept again",
        ok("list_tokens", db.list_tokens(o).await)?.len(),
        1
    )?;
    let id = ok(
        "append sign-in",
        db.append(event(NOW, EventKind::SignIn, Some(o))?).await,
    )?;
    that("off: sign-ins are logged again", id > 0)
}
