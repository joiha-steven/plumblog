//! Whether the stored `this_year` may still drop years (docs/decisions/2026-12-09-date-style.md):
//! part of every page's identity, so a page that hid a year is never served once that year is
//! stale, whether or not the write that clears it succeeded. Its twin is `yearTag` in
//! `crates/worker/js/entry.mjs`; the two must agree, or the JS cache path and wasm would use
//! different keys.

/// Appended to the theme tag in the page key, the stored copy's key and the `ETag` while a year
/// is live; empty otherwise (no year stored, or a stale one).
pub const LIVE: &str = "-y";

/// [`LIVE`] when `this_year` is stored and `now_ms` is before its end
/// (`plumblog_model::zone::settled_until`), else empty.
#[must_use]
pub fn tag_at(this_year: Option<i32>, now_ms: i64) -> &'static str {
    if plumblog_model::zone::live_year(this_year, now_ms.div_euclid(1000)).is_some() {
        LIVE
    } else {
        ""
    }
}

/// Milliseconds since the epoch: the Worker's clock, or the host's in native tests. For version
/// reads that are not a request's (the cron's pre-render); a request passes its own.
#[must_use]
pub fn now_ms() -> i64 {
    #[cfg(target_arch = "wasm32")]
    let ms = worker::Date::now().as_millis();
    #[cfg(not(target_arch = "wasm32"))]
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    i64::try_from(ms).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_year_is_in_the_key_only_until_its_end() {
        let end = plumblog_model::zone::settled_until(2026) * 1000;
        assert_eq!(tag_at(Some(2026), end - 1), LIVE);
        assert_eq!(tag_at(Some(2026), end), "");
        assert_eq!(tag_at(None, 0), "");
    }
}
