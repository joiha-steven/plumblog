-- plumblog schema v20: spring's `width` option became a number (the text column in px,
-- 480..1280, default 608) instead of a choice of narrow, standard or wide. Map the stored
-- choices to the px they drew at full body size (19px: 28, 32 and 36 x 19).
--
-- Existing rows: only extension_options WHERE owner_kind = 'theme' AND owner_id = 'spring'
-- AND key = 'width' (value_json is JSON text). "narrow" becomes 532 and "wide" 684.
-- "standard" is deleted, so the option is back at its default (608, the same column). Any
-- other value that is not a JSON integer from 480 to 1280 (an unknown word, a fraction, text
-- that is not JSON) is deleted too: the default, never an error. A valid integer row is not
-- touched, and no other row of any table is read or changed. updated_at is kept: no migration
-- stamps a time, and the content is the owner's choice carried over, not a new edit.
-- Pages: cached pages are keyed by the deployed Worker version, so the deploy that brings the
-- number option renders them again; no content version bump is needed. While this runs the
-- old Worker may still be live: it reads 532 or 684 as an unknown choice and draws Standard
-- (logged once, `option.invalid`) until the new version takes over.
-- Re-running: wrangler and `blog` record applied files and never run one twice; run by hand
-- again, every remaining row is already a valid integer, so nothing matches and nothing changes.
-- Rollback: UPDATE ... SET value_json = '"narrow"' WHERE ... value_json = '532' (and '"wide"'
-- for '684'); deleted rows were Standard or invalid, which an older Worker draws as Standard
-- anyway. A stale value restored later from an old backup ("wide" and so on) is no error
-- either: the Worker replaces any stored value that fails the declaration with the default
-- and logs it once (`option.invalid`).
--
-- Cost: at most one row (one key of one theme), read and written once.
--
-- CASE, not AND, around the JSON functions: SQLite does not promise to skip them on text that
-- is not JSON, and they raise an error on malformed JSON instead of returning NULL.
UPDATE extension_options SET value_json = '532'
  WHERE owner_kind = 'theme' AND owner_id = 'spring' AND key = 'width'
    AND CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END = 'narrow';
UPDATE extension_options SET value_json = '684'
  WHERE owner_kind = 'theme' AND owner_id = 'spring' AND key = 'width'
    AND CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END = 'wide';
DELETE FROM extension_options
  WHERE owner_kind = 'theme' AND owner_id = 'spring' AND key = 'width'
    AND NOT coalesce(
      CASE WHEN json_valid(value_json) THEN
        CASE WHEN json_type(value_json) = 'integer'
          THEN json_extract(value_json, '$') BETWEEN 480 AND 1280 END
      END,
      0);
