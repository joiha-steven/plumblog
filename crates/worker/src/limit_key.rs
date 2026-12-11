//! The keys of the address-derived limiter rows (docs/ARCHITECTURE.md, Users and auth): an
//! HMAC-SHA-256 under a key that is not in D1, so the rows, a backup of them or a copy of the
//! database name no address even to someone who tries every IPv4 (a plain hash of an address
//! is undone in minutes).
//!
//! The Worker secret `LIMIT_KEY` (64 hex characters, made by `blog setup`) is the master. The
//! key in use is derived from it and the epoch (`LIMIT_KEY_EPOCH_KEY` in settings, 0 when
//! absent), so a rotation is a bumped integer, not a secret the CLI cannot read back: for
//! [`CARRY_MS`] after a bump the previous epoch's key is derived too, and the limiter moves
//! each row it touches from the old key to the new one (`adopt_failures`), so a count in its
//! window survives the rotation and a locked address is not freed by it. A site that has no
//! `LIMIT_KEY` yet (set up before) derives the master from `WEBHOOK_KEY` instead and says so in
//! the log: still a secret outside D1, never a bare hash. A site with neither secret (a Deploy
//! to Cloudflare install) uses a master the Worker made for itself in `generated_keys`
//! (`crate::generated_keys`) until `blog deploy` turns it into the `LIMIT_KEY` secret: in D1,
//! but in a table no route, export or backup reads, so a copy of the limiter rows or a backup
//! still names nobody.

use std::cell::RefCell;
use std::rc::Rc;

use plumblog_auth::base64url;
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{LIMIT_KEY_EPOCH_KEY, SettingsStore};
use plumblog_webhook::WebhookCrypto as _;
use worker::Env;

use crate::d1::D1Store;
use crate::generated_keys;
use crate::webhooks::crypto::WebCrypto;

pub const LIMIT_KEY: &str = "LIMIT_KEY";
const WEBHOOK_KEY: &str = "WEBHOOK_KEY";
/// How long after a rotation the previous key is still read: the longest limiter window
/// (15 minutes) plus a margin for isolates that have not seen the new epoch yet.
pub const CARRY_MS: i64 = 20 * 60 * 1000;
/// How long an isolate trusts the epoch it read.
const EPOCH_TTL_MS: i64 = 30_000;

/// The keys in use for one request.
pub struct LimitKeys {
    pub current: [u8; 32],
    /// The previous epoch's key, within [`CARRY_MS`] of a rotation.
    pub previous: Option<[u8; 32]>,
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let t = text.trim();
    if t.len() != 64 || !t.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in t.as_bytes().chunks(2).enumerate() {
        let d = |c: u8| char::from(c).to_digit(16);
        out[i] = u8::try_from(d(pair[0])? << 4 | d(pair[1])?).ok()?;
    }
    Some(out)
}

fn not_hex() -> Error {
    Error::new(
        ErrorCode::Internal,
        format!("{LIMIT_KEY} is not 64 hex characters"),
    )
}

/// The master key: `LIMIT_KEY`, else the one the Worker made for itself, else one derived from
/// `WEBHOOK_KEY` (logged), else a new one the Worker makes now. A made key beats the derived
/// one, so a `WEBHOOK_KEY` set by hand on a button install keeps the live counts and locks; a
/// `blog setup` site never has the row, so its key is unchanged. A blank secret counts as
/// missing: a key made from nothing would be guessable. There is no unkeyed fallback.
async fn master(env: &Env, store: &D1Store, now: i64, rid: &str) -> Result<[u8; 32]> {
    if let Some(v) = generated_keys::secret(env, LIMIT_KEY) {
        return unhex(&v).ok_or_else(not_hex);
    }
    if let Some(v) = generated_keys::secret(env, WEBHOOK_KEY) {
        if let Some(made) = generated_keys::stored_if_any(store, LIMIT_KEY).await? {
            return unhex(&made).ok_or_else(not_hex);
        }
        worker::console_error!(
            "[{rid}] {LIMIT_KEY} is not set: limiter keys derive from {WEBHOOK_KEY}; run `blog setup`"
        );
        return WebCrypto
            .hmac_sha256(v.trim().as_bytes(), b"plumblog limit key v1")
            .await;
    }
    let made = generated_keys::stored_or_new(store, LIMIT_KEY, now, rid, || {
        let mut b = [0u8; 32];
        WebCrypto.random_bytes(&mut b)?;
        Ok(base64url::hex(&b))
    })
    .await?;
    unhex(&made).ok_or_else(not_hex)
}

async fn epoch_key(master: &[u8; 32], epoch: u64) -> Result<[u8; 32]> {
    let mut label = b"plumblog limit epoch ".to_vec();
    label.extend(epoch.to_be_bytes());
    WebCrypto.hmac_sha256(master, &label).await
}

/// `(epoch, began_at)` from the settings value.
fn parse_epoch(json: Option<&str>) -> (u64, i64) {
    json.and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
        .map_or((0, 0), |v| {
            (
                v["epoch"].as_u64().unwrap_or(0),
                v["at"].as_i64().unwrap_or(0),
            )
        })
}

thread_local! {
    /// The keys of the last request that asked, by request id: one derivation per request.
    static REQUEST: RefCell<Option<(String, Rc<LimitKeys>)>> = const { RefCell::new(None) };
    /// The epoch read last, and when: one settings read per isolate per [`EPOCH_TTL_MS`].
    static EPOCH: RefCell<Option<(i64, u64, i64)>> = const { RefCell::new(None) };
}

/// The keys for this request.
///
/// # Errors
/// A malformed or missing secret, a settings read, or `WebCrypto`.
pub async fn keys(env: &Env, store: &D1Store, now: i64, rid: &str) -> Result<Rc<LimitKeys>> {
    if let Some(k) = REQUEST.with(|r| {
        r.borrow()
            .as_ref()
            .filter(|(id, _)| id == rid)
            .map(|(_, k)| Rc::clone(k))
    }) {
        return Ok(k);
    }
    let cached = EPOCH.with(|e| e.borrow().filter(|(at, _, _)| now - at < EPOCH_TTL_MS));
    let (epoch, began) = if let Some((_, epoch, began)) = cached {
        (epoch, began)
    } else {
        let value = store.get_setting(LIMIT_KEY_EPOCH_KEY).await?;
        let (epoch, began) = parse_epoch(value.as_deref());
        EPOCH.with(|e| *e.borrow_mut() = Some((now, epoch, began)));
        (epoch, began)
    };
    let master = master(env, store, now, rid).await?;
    let current = epoch_key(&master, epoch).await?;
    let previous = if epoch > 0 && now - began < CARRY_MS {
        Some(epoch_key(&master, epoch - 1).await?)
    } else {
        None
    };
    let k = Rc::new(LimitKeys { current, previous });
    REQUEST.with(|r| *r.borrow_mut() = Some((rid.to_owned(), Rc::clone(&k))));
    Ok(k)
}

/// HMAC-SHA-256 of `text` under `key`, as 64 hex characters.
///
/// # Errors
/// `WebCrypto`.
pub async fn mac(key: &[u8; 32], text: &str) -> Result<String> {
    Ok(base64url::hex(
        &WebCrypto.hmac_sha256(key, text.as_bytes()).await?[..],
    ))
}

/// The key of the search limiter: derived from the master with its own label and not rotated
/// with the epoch (it lives in a Cloudflare counter that forgets within a minute, not in D1).
///
/// # Errors
/// A malformed or missing secret, or `WebCrypto`.
pub async fn search_key(env: &Env, now: i64, rid: &str) -> Result<[u8; 32]> {
    let db = env
        .d1("DB")
        .map_err(|e| Error::new(ErrorCode::Internal, format!("D1 binding: {e}")))?;
    let master = master(env, &D1Store::new(db), now, rid).await?;
    WebCrypto
        .hmac_sha256(&master, b"plumblog search limit v1")
        .await
}

/// The key of reply subscriptions' mailed links (`plumblog_mail::token`): derived from the master
/// with its own label and not rotated with the epoch, so a link mailed before a rotation still
/// works for the row's whole life.
///
/// # Errors
/// A malformed or missing secret, or `WebCrypto`.
pub async fn mail_link_key(env: &Env, now: i64, rid: &str) -> Result<[u8; 32]> {
    let db = env
        .d1("DB")
        .map_err(|e| Error::new(ErrorCode::Internal, format!("D1 binding: {e}")))?;
    let master = master(env, &D1Store::new(db), now, rid).await?;
    WebCrypto
        .hmac_sha256(&master, b"plumblog mail link v1")
        .await
}

#[cfg(test)]
mod tests {
    use super::{parse_epoch, unhex};

    #[test]
    fn hex_keys_parse_exactly() {
        assert_eq!(unhex(&"ab".repeat(32)), Some([0xab; 32]));
        assert_eq!(unhex(&format!(" {} \n", "0f".repeat(32))), Some([0x0f; 32]));
        for bad in [
            "",
            "zz",
            &"ab".repeat(31),
            &"ab".repeat(33),
            &"gg".repeat(32),
        ] {
            assert_eq!(unhex(bad), None, "{bad}");
        }
    }

    #[test]
    fn epoch_setting_reads_leniently() {
        assert_eq!(parse_epoch(None), (0, 0));
        assert_eq!(parse_epoch(Some("{\"epoch\":3,\"at\":99}")), (3, 99));
        assert_eq!(parse_epoch(Some("nonsense")), (0, 0));
    }
}
