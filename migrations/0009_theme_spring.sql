-- plumblog schema v9: the bundled default theme was renamed from `minimal` to `spring`.
-- Theme options are stored per theme name (extension_options.owner_id), so a site that saved
-- options under `minimal` would lose them on the new Worker. Copy them to `spring`.
--
-- Existing rows: the `minimal` rows are kept, not moved. The Worker version that was live
-- while this ran (and a rollback to it) still reads them; the new one reads `spring`. A
-- `spring` row that already exists (a pushed theme of that name) wins: OR IGNORE skips it.
-- Re-running: the INSERT OR IGNORE finds every row already there and changes nothing.
-- Rollback: DELETE FROM extension_options WHERE owner_kind = 'theme' AND owner_id = 'spring';
-- an older Worker never reads `spring` rows anyway.
--
-- Cost: one copied row per saved option of the default theme (a handful).
INSERT OR IGNORE INTO extension_options (owner_kind, owner_id, key, value_json, updated_at)
  SELECT 'theme', 'spring', key, value_json, updated_at
  FROM extension_options
  WHERE owner_kind = 'theme' AND owner_id = 'minimal';
