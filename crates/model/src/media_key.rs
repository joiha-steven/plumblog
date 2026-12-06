//! Which media keys already hold only stripped data (docs/decisions/2026-12-06-clean-existing-media.md).
//! `crates/worker/src/d1/media_clean.rs` mirrors this rule in SQL (`not_clean!`); a test there
//! runs both over the same keys.

/// Prefix of every cleaned copy (the clean routes write only there).
pub const CLEAN_PREFIX: &str = "media-clean/";

/// Whether an original's R2 key is already clean: under `media-clean/`, or the shape an upload
/// gets while anonymity mode is on, `media/<id>/<16 lowercase hex>.<ext>` (stripped on the way
/// in, random name). A size's key never has this shape (`<stem>-<width>-<sha>.<ext>`), so only
/// originals are judged here.
///
/// An item uploaded before the mode whose file name was exactly 16 lowercase hex characters
/// also passes; a stage call on it still strips it when there is anything to strip.
#[must_use]
pub fn media_key_is_clean(key: &str) -> bool {
    if key.starts_with(CLEAN_PREFIX) {
        return true;
    }
    let Some((id, name)) = key.strip_prefix("media/").and_then(|r| r.split_once('/')) else {
        return false;
    };
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    !id.is_empty()
        && !id.contains('/')
        && !ext.is_empty()
        && !ext.contains('/')
        && stem.len() == 16
        && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::media_key_is_clean as clean;

    #[test]
    fn judges_original_keys() {
        assert!(clean("media-clean/x/0123456789abcdef.jpg"));
        assert!(clean("media/abc/0123456789abcdef.jpg"));
        assert!(!clean("media/abc/heron.jpg"));
        assert!(!clean("media/abc/0123456789abcde.jpg"));
        assert!(!clean("media/abc/0123456789abcdef0.jpg"));
        assert!(!clean("media/abc/0123456789ABCDEF.jpg"));
        assert!(!clean("media/abc/0123456789abcdef-480-ab.avif"));
        assert!(!clean("media/a/b/0123456789abcdef.jpg"));
        assert!(!clean("media/abc/0123456789abcdef.jpg/x"));
        assert!(!clean("media/abc/0123456789abcdef"));
        assert!(!clean("media//0123456789abcdef.jpg"));
        assert!(!clean("other/abc/0123456789abcdef.jpg"));
    }
}
