use super::{
    Database, Failure, LIMIT_KEY_CARRY_MS, LIMIT_KEY_EPOCH_KEY, ORIGIN_KEY, Run, SETUP_CODE_TTL_MS,
    SITE_ID_KEY, SITE_LANG_KEY, TURNSTILE_SITE_KEY, Value, code_hash, d1, json, json_string, key,
    new_setup_code, new_site_id_json, printable,
};

pub(super) fn write_settings(run: &mut Run, db: &Database, origin: &str) -> Result<(), Failure> {
    let now = run.cx.now_ms;
    let current = d1::settings(
        db,
        &[ORIGIN_KEY, TURNSTILE_SITE_KEY, SITE_ID_KEY, SITE_LANG_KEY],
    )
    .map_err(|e| run.api(&e))?;
    let get = |k: &str| {
        current
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
    };
    let mut written = Vec::new();
    let want_origin = json_string(origin);
    let old_origin = get(ORIGIN_KEY);
    if old_origin.as_deref() != Some(&want_origin) {
        d1::put_setting(db, ORIGIN_KEY, &want_origin, now).map_err(|e| run.api(&e))?;
        written.push(ORIGIN_KEY);
        if let Some(old) = old_origin {
            let old: String = serde_json::from_str(&old).unwrap_or(old);
            run.line(
                key!("cli.setup.origin_changed"),
                &[("old", printable(&old)), ("new", origin.to_string())],
            );
        }
    }
    if let Some(sitekey) = run.state.turnstile_site_key.clone() {
        let want = json_string(&sitekey);
        if get(TURNSTILE_SITE_KEY).as_deref() != Some(&want) {
            d1::put_setting(db, TURNSTILE_SITE_KEY, &want, now).map_err(|e| run.api(&e))?;
            written.push(TURNSTILE_SITE_KEY);
        }
    }
    // A first setup (no user yet) starts the site in the owner's language (flag, env, OS locale,
    // else English). Never on a site with users or over a stored value: `site_lang` decides post
    // URLs, so setting it later would move every `/<slug>` and break old links.
    if get(SITE_LANG_KEY).is_none() && !d1::has_users(db).map_err(|e| run.api(&e))? {
        let lang = json_string(run.cx.text.lang());
        d1::put_setting(db, SITE_LANG_KEY, &lang, now).map_err(|e| run.api(&e))?;
        written.push(SITE_LANG_KEY);
    }
    let site_id = if let Some(v) = get(SITE_ID_KEY) {
        v
    } else {
        let id = run.random(new_site_id_json())?;
        d1::ensure_site_id(db, &id, now).map_err(|e| run.api(&e))?;
        written.push(SITE_ID_KEY);
        // Read back: the Worker may have created one first, and that one wins.
        d1::settings(db, &[SITE_ID_KEY])
            .map_err(|e| run.api(&e))?
            .into_iter()
            .next()
            .map_or(id, |(_, v)| v)
    };
    let site_id = serde_json::from_str::<String>(&site_id).ok();
    if site_id.is_some() && run.state.site_id != site_id {
        run.update(|s| s.site_id = site_id)?;
    }
    let s = if written.is_empty() {
        run.t(key!("cli.setup.status_unchanged"), &[])
    } else {
        run.t(
            key!("cli.setup.status_written"),
            &[("keys", written.join(", "))],
        )
    };
    run.line(key!("cli.setup.settings"), &[("status", s)]);
    Ok(())
}

/// `--rotate-limit-key`: the limiter keys move to the next epoch (the `limit_key_epoch` setting
/// goes up by one). The Worker derives each epoch's key from `LIMIT_KEY`, and for 20 minutes
/// after the bump it also reads the previous one and moves every limiter row it touches to the
/// new key, so live counts survive and a locked address is not freed. A second rotation inside
/// those 20 minutes drops the counts of the epoch before last: it is said, not refused.
pub(super) fn rotate_limit_key(run: &mut Run, db: &Database) -> Result<(), Failure> {
    let now = run.cx.now_ms;
    let stored = d1::settings(db, &[LIMIT_KEY_EPOCH_KEY]).map_err(|e| run.api(&e))?;
    let (epoch, at) = stored
        .first()
        .and_then(|(_, v)| serde_json::from_str::<Value>(v).ok())
        .map_or((0, 0), |v| {
            (
                v["epoch"].as_u64().unwrap_or(0),
                v["at"].as_i64().unwrap_or(0),
            )
        });
    if epoch > 0 && now - at < LIMIT_KEY_CARRY_MS {
        run.line(key!("cli.setup.limit_key_rotated_soon"), &[]);
    }
    let next = epoch + 1;
    let value = json!({"epoch": next, "at": now}).to_string();
    d1::put_setting(db, LIMIT_KEY_EPOCH_KEY, &value, now).map_err(|e| run.api(&e))?;
    run.line(
        key!("cli.setup.limit_key_rotated"),
        &[("epoch", next.to_string())],
    );
    Ok(())
}

pub(super) fn setup_code(run: &mut Run, db: &Database, origin: &str) -> Result<(), Failure> {
    if d1::has_users(db).map_err(|e| run.api(&e))? {
        run.line(key!("cli.setup.owner_exists"), &[]);
        return Ok(());
    }
    let code = run.random(new_setup_code())?;
    let now = run.cx.now_ms;
    let written = d1::put_setup_code(db, &code_hash(&code), now + SETUP_CODE_TTL_MS, now)
        .map_err(|e| run.api(&e))?;
    if written {
        run.line(key!("cli.setup.code"), &[("code", code)]);
        run.line(
            key!("cli.setup.code_next"),
            &[("origin", origin.to_string())],
        );
    } else {
        // An owner was created between the check and the write.
        run.line(key!("cli.setup.owner_exists"), &[]);
    }
    Ok(())
}
