-- plumblog schema v21: the `multilang` setting, "off" or "by_lang" (JSON string, like every
-- settings value). by_lang: the site's languages are `site_lang` plus `site_languages`, as
-- before. off (or no row): the whole site is in `site_lang`; `site_languages` stays stored, so
-- turning by_lang back on restores every language. The reader listings of 0019 follow it:
-- `listing_langs` lists `site_languages` only while multilang is "by_lang". The Worker reads
-- the same rule (crates/worker/src/pages/reader_db.rs `parse_settings`).
--
-- Frozen languages (decision 2026-12-01-multilang-switch): by_lang -> off drops nothing. A
-- built language that leaves the list while off goes into `listing_frozen` with its rows as they
-- are; no trigger touches a frozen language's rows (every listing trigger that could is
-- recreated below to act on `listing_langs` only) and nothing reads them. When a frozen
-- language is listed again (off -> by_lang, or the main language changed while off) its rows
-- are made right as a diff, like 0019's backfill: rows of groups with no listed post go,
-- listing and tag rows are upserted where they differ, counters recounted where they differ.
-- Leaving the list while by_lang still drops the language's rows, frozen or not; so do
-- languages not in `site_languages` when by_lang comes back. While off, editing
-- `site_languages` writes no listing row.
--
-- Existing rows: on a site with any setting or post, one settings row is added, never
-- overwritten (ON CONFLICT DO NOTHING); a new, empty database gets none (no row is off):
-- "by_lang" when more than one language is in use (published posts or pages in two languages,
-- or `site_languages` holding a valid language other than the effective `site_lang`, i.e.
-- 0019's view listing two), else "off". So a site that lists several languages keeps them and
-- its listing rows are untouched; a one-language site lists the same either way. The view and
-- nine triggers are dropped and created again under their names (bodies as in 0019 apart from
-- the `listing_langs` conditions); `listing_frozen` starts empty. No other row is changed.
-- Cost: one row written; reads are index probes: one settings or post row, the old view (two
-- settings rows), and the smallest and largest language of published posts and of published
-- pages (four seeks of posts_listing, never a scan of posts).
-- Re-running by hand: the row exists, so nothing is written; the view and triggers are dropped
-- and made again the same. After 0022, rerun 0022 too: this puts back 0021's bodies of the
-- three listing_langs_* triggers, which miss edits made while off (`blog` refuses to deploy
-- until then, crates/cli/src/listing.rs check_triggers).
-- Rollback: turn multilang to by_lang first (frozen languages are rebuilt), deploy a Worker
-- from before this migration, then DROP the nine triggers and the view, run 0019's CREATE VIEW
-- and its triggers again, DROP TABLE listing_frozen and DELETE FROM settings WHERE key =
-- 'multilang'; `blog` heals the listing tables on the next deploy (crates/cli/src/listing.rs).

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

CREATE TABLE IF NOT EXISTS listing_frozen (lang TEXT PRIMARY KEY) WITHOUT ROWID;

DROP TRIGGER IF EXISTS listing_langs_insert;
DROP TRIGGER IF EXISTS listing_langs_update;
DROP TRIGGER IF EXISTS listing_langs_delete;
DROP TRIGGER IF EXISTS listing_post_delete;
DROP TRIGGER IF EXISTS listing_post_update;
DROP TRIGGER IF EXISTS listing_tag_insert;
DROP TRIGGER IF EXISTS listing_tag_delete;
DROP TRIGGER IF EXISTS listing_tag_update;
DROP TRIGGER IF EXISTS listing_tag_gone;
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

-- 0019's triggers that could touch a language no longer listed, now on listed languages only.
CREATE TRIGGER IF NOT EXISTS listing_post_delete AFTER DELETE ON posts
  WHEN OLD.status = 'published' AND OLD.kind = 'post'
BEGIN
  DELETE FROM listing WHERE grp = OLD.translation_group
      AND lang IN (SELECT v FROM listing_langs) AND NOT EXISTS (
    SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = OLD.translation_group
      AND o.status = 'published' AND o.kind = 'post');
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l CROSS JOIN posts p
    WHERE p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang
         WHERE o.translation_group = OLD.translation_group
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang
         WHERE o.translation_group = OLD.translation_group
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
END;

CREATE TRIGGER IF NOT EXISTS listing_post_update AFTER UPDATE OF status, kind, lang,
  translation_group, pinned, published_at, author_id, series_id, series_position ON posts
  WHEN ((OLD.status = 'published' AND OLD.kind = 'post')
     OR (NEW.status = 'published' AND NEW.kind = 'post'))
    AND (OLD.status IS NOT NEW.status OR OLD.kind IS NOT NEW.kind OR OLD.lang IS NOT NEW.lang
      OR OLD.translation_group IS NOT NEW.translation_group OR OLD.pinned IS NOT NEW.pinned
      OR OLD.published_at IS NOT NEW.published_at OR OLD.author_id IS NOT NEW.author_id
      OR OLD.series_id IS NOT NEW.series_id OR OLD.series_position IS NOT NEW.series_position)
BEGIN
  DELETE FROM listing WHERE grp IN (OLD.translation_group, NEW.translation_group)
    AND lang IN (SELECT v FROM listing_langs)
        AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp
      AND o.status = 'published' AND o.kind = 'post');
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM (SELECT NEW.translation_group AS g UNION SELECT OLD.translation_group) gs
    CROSS JOIN listing_langs l CROSS JOIN posts p
    WHERE p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
END;

CREATE TRIGGER IF NOT EXISTS listing_tag_insert AFTER INSERT ON post_tags BEGIN
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, NEW.tag_id, l.published_at, l.post_id, l.native FROM listing l
    WHERE l.grp = (SELECT translation_group FROM posts WHERE id = NEW.post_id)
      AND l.post_id = NEW.post_id AND l.lang IN (SELECT v FROM listing_langs)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
END;

CREATE TRIGGER IF NOT EXISTS listing_tag_delete AFTER DELETE ON post_tags BEGIN
  DELETE FROM tag_listing WHERE tag_id = OLD.tag_id AND post_id = OLD.post_id
    AND grp = (SELECT translation_group FROM posts WHERE id = OLD.post_id)
    AND lang IN (SELECT v FROM listing_langs);
END;

CREATE TRIGGER IF NOT EXISTS listing_tag_update AFTER UPDATE ON post_tags BEGIN
  DELETE FROM tag_listing WHERE tag_id = OLD.tag_id AND post_id = OLD.post_id
    AND grp = (SELECT translation_group FROM posts WHERE id = OLD.post_id)
    AND lang IN (SELECT v FROM listing_langs);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, NEW.tag_id, l.published_at, l.post_id, l.native FROM listing l
    WHERE l.grp = (SELECT translation_group FROM posts WHERE id = NEW.post_id)
      AND l.post_id = NEW.post_id AND l.lang IN (SELECT v FROM listing_langs)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
END;

CREATE TRIGGER IF NOT EXISTS listing_tag_gone BEFORE DELETE ON tags BEGIN
  DELETE FROM listing_counts WHERE kind = 'tag' AND key_id = OLD.id
    AND lang IN (SELECT v FROM listing_langs);
  DELETE FROM tag_listing WHERE tag_id = OLD.id
    AND lang IN (SELECT v FROM listing_langs);
END;

-- Site languages, as in 0019, plus frozen languages: a language that leaves while by_lang is
-- dropped (tag rows first), one that leaves while off is frozen; a listed language that is
-- frozen or not built yet is made right as a diff, then its counters, home row last.
CREATE TRIGGER IF NOT EXISTS listing_langs_insert AFTER INSERT ON settings
  WHEN NEW.key IN ('site_lang', 'site_languages', 'multilang')
BEGIN
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag')
    AND lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  INSERT INTO listing_frozen (lang) SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_frozen
      WHERE lang IN (SELECT v FROM listing_langs))
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post');
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_frozen))
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_frozen
      WHERE lang IN (SELECT v FROM listing_langs))
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_frozen))
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native
    WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native;
  UPDATE listing_counts SET entries = 0, native = 0
    WHERE kind IN ('home', 'author', 'series', 'tag')
        AND lang IN (SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
    AND (entries <> 0 OR native <> 0)
    AND NOT (CASE kind
      WHEN 'home' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_home
        WHERE l.lang = listing_counts.lang)
      WHEN 'author' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_author
        WHERE l.lang = listing_counts.lang AND l.author_id = listing_counts.key_id)
      WHEN 'series' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_series
        WHERE l.lang = listing_counts.lang AND l.series_id = listing_counts.key_id)
      ELSE EXISTS (SELECT 1 FROM tag_listing t INDEXED BY tag_listing_page
        WHERE t.lang = listing_counts.lang AND t.tag_id = listing_counts.key_id) END);
  DELETE FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs)
    OR lang NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0);
END;

CREATE TRIGGER IF NOT EXISTS listing_langs_update AFTER UPDATE OF key, value_json ON settings
  WHEN (NEW.key IN ('site_lang', 'site_languages', 'multilang')
      OR OLD.key IN ('site_lang', 'site_languages', 'multilang'))
    AND (OLD.key IS NOT NEW.key OR OLD.value_json IS NOT NEW.value_json)
BEGIN
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag')
    AND lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  INSERT INTO listing_frozen (lang) SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_frozen
      WHERE lang IN (SELECT v FROM listing_langs))
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post');
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_frozen))
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_frozen
      WHERE lang IN (SELECT v FROM listing_langs))
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_frozen))
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native
    WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native;
  UPDATE listing_counts SET entries = 0, native = 0
    WHERE kind IN ('home', 'author', 'series', 'tag')
        AND lang IN (SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
    AND (entries <> 0 OR native <> 0)
    AND NOT (CASE kind
      WHEN 'home' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_home
        WHERE l.lang = listing_counts.lang)
      WHEN 'author' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_author
        WHERE l.lang = listing_counts.lang AND l.author_id = listing_counts.key_id)
      WHEN 'series' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_series
        WHERE l.lang = listing_counts.lang AND l.series_id = listing_counts.key_id)
      ELSE EXISTS (SELECT 1 FROM tag_listing t INDEXED BY tag_listing_page
        WHERE t.lang = listing_counts.lang AND t.tag_id = listing_counts.key_id) END);
  DELETE FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs)
    OR lang NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0);
END;

CREATE TRIGGER IF NOT EXISTS listing_langs_delete AFTER DELETE ON settings
  WHEN OLD.key IN ('site_lang', 'site_languages', 'multilang')
BEGIN
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag')
    AND lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  INSERT INTO listing_frozen (lang) SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_frozen
      WHERE lang IN (SELECT v FROM listing_langs))
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post');
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_frozen))
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_frozen
      WHERE lang IN (SELECT v FROM listing_langs))
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_frozen))
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native
    WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native;
  UPDATE listing_counts SET entries = 0, native = 0
    WHERE kind IN ('home', 'author', 'series', 'tag')
        AND lang IN (SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs))
    AND (entries <> 0 OR native <> 0)
    AND NOT (CASE kind
      WHEN 'home' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_home
        WHERE l.lang = listing_counts.lang)
      WHEN 'author' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_author
        WHERE l.lang = listing_counts.lang AND l.author_id = listing_counts.key_id)
      WHEN 'series' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_series
        WHERE l.lang = listing_counts.lang AND l.series_id = listing_counts.key_id)
      ELSE EXISTS (SELECT 1 FROM tag_listing t INDEXED BY tag_listing_page
        WHERE t.lang = listing_counts.lang AND t.tag_id = listing_counts.key_id) END);
  DELETE FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs)
    OR lang NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0);
END;
