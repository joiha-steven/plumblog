-- plumblog schema v21: the `multilang` setting, "off" or "by_lang" (JSON string, like every
-- settings value). by_lang: the site's languages are `site_lang` plus `site_languages`, as
-- before. off (or no row): the whole site is in `site_lang`; `site_languages` stays stored, so
-- turning by_lang back on restores every language. Only the reader listings of 0019 follow it
-- here: `listing_langs` lists `site_languages` only when multilang is "by_lang", and the three
-- settings triggers also fire on 'multilang', so off -> by_lang builds the extra languages'
-- rows and by_lang -> off drops them (the main language's rows already list each group once:
-- its version in the main language, else the group's original). The Worker reads the same
-- rule (crates/worker/src/pages/reader_db.rs `parse_settings`).
--
-- Existing rows: on a site with any setting or post, one settings row is added, never
-- overwritten (ON CONFLICT DO NOTHING); a new, empty database gets none (no row is off):
-- "by_lang" when more than one language is in use (published posts or pages in two languages,
-- or `site_languages` holding a valid language other than the effective `site_lang`, i.e.
-- 0019's view listing two), else "off". So a site that lists several languages keeps them and
-- its listing rows are untouched; a one-language site lists the same either way. The view and
-- the three triggers are dropped and created again (same names, bodies identical to 0019's
-- apart from the key list). No other row is read-modified.
-- Cost: one row written; reads are index probes: one settings or post row, the old view (two
-- settings rows), and the smallest and largest language of published posts and of published
-- pages (four seeks of posts_listing, never a scan of posts).
-- Re-running by hand: the row exists, so nothing is written; the view and triggers are dropped
-- and made again the same.
-- Rollback: deploy a Worker from before this migration first (it ignores the row). Then DROP
-- the three listing_langs_* triggers and the view, run 0019's CREATE VIEW and its three
-- settings triggers again, and DELETE FROM settings WHERE key = 'multilang'. The listing
-- tables then miss the languages that were off; `blog` heals them on the next deploy
-- (crates/cli/src/listing.rs builds every language the view lists).

INSERT INTO settings (key, value_json, updated_at)
  SELECT 'multilang', CASE WHEN (SELECT COUNT(*) FROM listing_langs) > 1
      OR (SELECT COUNT(DISTINCT l) FROM (
        SELECT * FROM (SELECT lang AS l FROM posts INDEXED BY posts_listing
          WHERE status = 'published' AND kind = 'post' ORDER BY lang LIMIT 1)
        UNION ALL SELECT * FROM (SELECT lang FROM posts INDEXED BY posts_listing
          WHERE status = 'published' AND kind = 'post' ORDER BY lang DESC LIMIT 1)
        UNION ALL SELECT * FROM (SELECT lang FROM posts INDEXED BY posts_listing
          WHERE status = 'published' AND kind = 'page' ORDER BY lang LIMIT 1)
        UNION ALL SELECT * FROM (SELECT lang FROM posts INDEXED BY posts_listing
          WHERE status = 'published' AND kind = 'page' ORDER BY lang DESC LIMIT 1))) > 1
    THEN '"by_lang"' ELSE '"off"' END, 0
  WHERE EXISTS (SELECT 1 FROM settings WHERE key > '') OR EXISTS (SELECT 1 FROM posts WHERE id > 0)
  ON CONFLICT (key) DO NOTHING;

DROP TRIGGER IF EXISTS listing_langs_insert;
DROP TRIGGER IF EXISTS listing_langs_update;
DROP TRIGGER IF EXISTS listing_langs_delete;
DROP VIEW IF EXISTS listing_langs;

-- 0019's view; the `site_languages` part counts only while multilang is "by_lang".
CREATE VIEW IF NOT EXISTS listing_langs (v) AS
  SELECT CASE WHEN typeof(x) = 'text' AND x NOT GLOB '*[^a-z0-9-]*' AND x NOT GLOB '*--*'
      AND x NOT GLOB '-*' AND x NOT GLOB '*-'
      AND (x GLOB '[a-z][a-z]' OR x GLOB '[a-z][a-z][a-z]' OR x GLOB '[a-z][a-z]-*'
           OR x GLOB '[a-z][a-z][a-z]-*')
      AND x NOT GLOB '*-[a-z0-9]' AND x NOT GLOB '*-[a-z0-9]-*'
      AND x NOT GLOB '*-[^-][^-][^-][^-][^-][^-][^-][^-][^-]*'
    THEN x ELSE 'en' END
  FROM (SELECT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
                FROM settings WHERE key = 'site_lang') AS x)
  UNION
  SELECT j.value FROM json_each((SELECT CASE WHEN json_valid(value_json)
      THEN CASE WHEN json_type(value_json) = 'array' THEN value_json END END
      FROM settings WHERE key = 'site_languages'
        AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') = 'by_lang')) j
  WHERE typeof(j.value) = 'text' AND j.value NOT GLOB '*[^a-z0-9-]*' AND j.value NOT GLOB '*--*'
    AND j.value NOT GLOB '-*' AND j.value NOT GLOB '*-'
    AND (j.value GLOB '[a-z][a-z]' OR j.value GLOB '[a-z][a-z][a-z]'
         OR j.value GLOB '[a-z][a-z]-*' OR j.value GLOB '[a-z][a-z][a-z]-*')
    AND j.value NOT GLOB '*-[a-z0-9]' AND j.value NOT GLOB '*-[a-z0-9]-*'
    AND j.value NOT GLOB '*-[^-][^-][^-][^-][^-][^-][^-][^-][^-]*';

-- 0019's settings triggers, also on 'multilang'.
CREATE TRIGGER IF NOT EXISTS listing_langs_insert AFTER INSERT ON settings
  WHEN NEW.key IN ('site_lang', 'site_languages', 'multilang')
BEGIN
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  DELETE FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag')
    AND lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO NOTHING;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native;
END;

CREATE TRIGGER IF NOT EXISTS listing_langs_update AFTER UPDATE OF key, value_json ON settings
  WHEN (NEW.key IN ('site_lang', 'site_languages', 'multilang')
      OR OLD.key IN ('site_lang', 'site_languages', 'multilang'))
    AND (OLD.key IS NOT NEW.key OR OLD.value_json IS NOT NEW.value_json)
BEGIN
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  DELETE FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag')
    AND lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO NOTHING;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native;
END;

CREATE TRIGGER IF NOT EXISTS listing_langs_delete AFTER DELETE ON settings
  WHEN OLD.key IN ('site_lang', 'site_languages', 'multilang')
BEGIN
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  DELETE FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag')
    AND lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO NOTHING;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native;
END;
