-- plumblog schema v28: no fallback listing rows while `multilang` is "by_lang" (issue #332).
-- Migration 0019 lists, per site language X and translation group, the group's post in X, else
-- its smallest id (a "fallback" row, `native = 0`). Since 0025 no by_lang page reads a fallback
-- row (every by_lang reader filters `native = 1` or `native > 0`), yet the triggers still wrote
-- one per group and language: most of a publish's rows on a site in three languages. Now the
-- rule is: the group's post in X; else, only while multilang is not "by_lang", the group's
-- smallest listed id; else no row. Off lists only `site_lang`, so fallbacks exist only there.
--
-- `listing_fallbacks`: the languages whose fallback rows are built (meaningful while off). The
-- settings triggers, after their freeze and thaw work: while by_lang and the table is not
-- empty, delete every `native = 0` row of the marked languages (the row triggers of 0019 drop
-- their tag rows and move the counters) and empty it; while off, build the missing rows of
-- each listed language not marked (a diff: groups with a listed post and no row in X), then
-- mark it. A language frozen while off keeps its rows and its mark, so flipping to by_lang
-- purges its fallbacks too; a frozen language thawed while off is rebuilt from the dirty set
-- (0022), which reaches only changed groups, and the build adds the rest. While off and built,
-- or by_lang with nothing marked, a settings save reads the list and the marks and writes no
-- row. A language that is not listed is never built.
--
-- Recreated with the new rule: the three posts -> listing triggers (bodies of 0019 / 0021; the
-- delete step also drops a row whose language has no listed post while by_lang) and the three
-- settings triggers (0022's body, same rule, plus the steps above). The row and tag triggers
-- copy `native` from the listing row and need no change.
--
-- Existing rows: while by_lang, every `native = 0` row of `listing` (its tag rows and counters
-- follow through the row triggers) and of `tag_listing` is deleted; the marks stay empty.
-- While off nothing is deleted: every built language (the main one and frozen ones) holds its
-- fallbacks from before, so each is marked. Nothing else is read-modified.
-- Re-running by hand: the triggers are dropped and made again the same; no `native = 0` row is
-- left while by_lang and the marks exist while off, so a second run writes 0 rows.
-- Rollback: deploy a Worker from before this migration, DROP the six triggers named below, run
-- 0019's CREATE TRIGGER listing_post_insert, 0021's listing_post_delete and listing_post_update
-- and 0022's three listing_langs_* again, then DROP TABLE listing_fallbacks; `blog` heals the
-- missing fallback rows on the next deploy (crates/cli/src/listing.rs).
-- Cost: the purge (here and on turning by_lang on) reads each marked language's rows once by a
-- language index; turning by_lang off builds the main language's fallbacks once (one listing row,
-- its tag rows and counters per group with no post in it). A publish of a post alone in its group
-- with 5 tags and a series, 3 languages: 120 D1 rows written before, 68 after
-- (tools/worker-test/by-lang-no-fallback.test.mjs).

CREATE TABLE IF NOT EXISTS listing_fallbacks (lang TEXT PRIMARY KEY) WITHOUT ROWID;

DROP TRIGGER IF EXISTS listing_post_insert;
DROP TRIGGER IF EXISTS listing_post_delete;
DROP TRIGGER IF EXISTS listing_post_update;
DROP TRIGGER IF EXISTS listing_langs_insert;
DROP TRIGGER IF EXISTS listing_langs_update;
DROP TRIGGER IF EXISTS listing_langs_delete;

-- 0019's body; the fallback is NULL while by_lang.
CREATE TRIGGER IF NOT EXISTS listing_post_insert AFTER INSERT ON posts
  WHEN NEW.status = 'published' AND NEW.kind = 'post'
BEGIN
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l CROSS JOIN posts p
    WHERE p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang
         WHERE o.translation_group = NEW.translation_group
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang
         WHERE o.translation_group = NEW.translation_group
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
END;

-- 0021's bodies; a row also goes while by_lang when its language has no listed post left.
CREATE TRIGGER IF NOT EXISTS listing_post_delete AFTER DELETE ON posts
  WHEN OLD.status = 'published' AND OLD.kind = 'post'
BEGIN
  DELETE FROM listing WHERE grp = OLD.translation_group
      AND lang IN (SELECT v FROM listing_langs) AND NOT EXISTS (
    SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = OLD.translation_group
      AND o.status = 'published' AND o.kind = 'post'
      AND (o.lang = listing.lang
        OR NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang'));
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
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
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
      AND o.status = 'published' AND o.kind = 'post'
      AND (o.lang = listing.lang
        OR NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang'));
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
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
END;

-- 0022's settings body under the new rule (its thaw deletes and fallbacks), then: while
-- by_lang the marked languages' fallback rows go and the marks with them; while off each
-- listed language not marked gets its missing rows and its mark. Both tests sit in the
-- language list each statement is driven by (CROSS JOIN keeps it outermost): with nothing to
-- purge or build no listing row or post is read (SQLite would test a constant term per row).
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
  INSERT INTO listing_dirty (grp, since)
    SELECT 0, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
    WHERE EXISTS (SELECT 1 FROM listing_counts
      WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
        FROM settings WHERE key = 'multilang') IS 'by_lang'
      AND lang NOT IN (SELECT lang FROM listing_frozen))
    ON CONFLICT (grp) DO NOTHING;
  INSERT INTO listing_frozen_since (lang, since)
    SELECT lang, (SELECT since FROM listing_dirty WHERE grp = 0) FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
      AND lang NOT IN (SELECT lang FROM listing_frozen)
    ON CONFLICT (lang) DO UPDATE SET since = excluded.since;
  INSERT INTO listing_frozen (lang) SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_thaw_full)
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post'
      AND (o.lang = listing.lang
        OR NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang'));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_thaw_full))
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_thaw_full)
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_thaw_full)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  DELETE FROM listing WHERE grp IN (SELECT grp FROM listing_dirty WHERE grp > 0)
    AND lang IN (SELECT lang FROM listing_thaw_dirty)
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post'
      AND (o.lang = listing.lang
        OR NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang'));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM (SELECT lang AS v FROM listing_thaw_dirty) l
    CROSS JOIN (SELECT grp AS g FROM listing_dirty WHERE grp > 0) gs
    CROSS JOIN posts p
    WHERE p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE grp IN (SELECT grp FROM listing_dirty WHERE grp > 0)
    AND lang IN (SELECT lang FROM listing_thaw_dirty)
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM (SELECT grp AS g FROM listing_dirty WHERE grp > 0) d
    CROSS JOIN listing l ON l.grp = d.g
    CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_thaw_dirty)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_thaw_full))
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native
    WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native;
  UPDATE listing_counts SET entries = 0, native = 0
    WHERE kind IN ('home', 'author', 'series', 'tag')
        AND lang IN (SELECT lang FROM listing_thaw_full)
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
  DELETE FROM listing_frozen_since WHERE lang NOT IN (SELECT lang FROM listing_frozen);
  DELETE FROM listing_dirty WHERE NOT EXISTS (SELECT 1 FROM listing_frozen);
  DELETE FROM listing WHERE native = 0 AND lang IN (SELECT lang FROM listing_fallbacks
    WHERE (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing_fallbacks
    WHERE (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang';
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM (SELECT v FROM listing_langs WHERE v NOT IN (SELECT lang FROM listing_fallbacks)
          AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang') l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE NOT EXISTS (SELECT 1 FROM listing x WHERE x.grp = gs.g AND x.lang = l.v)
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO NOTHING;
  INSERT INTO listing_fallbacks (lang) SELECT v FROM listing_langs
    WHERE NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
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
  INSERT INTO listing_dirty (grp, since)
    SELECT 0, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
    WHERE EXISTS (SELECT 1 FROM listing_counts
      WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
        FROM settings WHERE key = 'multilang') IS 'by_lang'
      AND lang NOT IN (SELECT lang FROM listing_frozen))
    ON CONFLICT (grp) DO NOTHING;
  INSERT INTO listing_frozen_since (lang, since)
    SELECT lang, (SELECT since FROM listing_dirty WHERE grp = 0) FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
      AND lang NOT IN (SELECT lang FROM listing_frozen)
    ON CONFLICT (lang) DO UPDATE SET since = excluded.since;
  INSERT INTO listing_frozen (lang) SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_thaw_full)
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post'
      AND (o.lang = listing.lang
        OR NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang'));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_thaw_full))
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_thaw_full)
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_thaw_full)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  DELETE FROM listing WHERE grp IN (SELECT grp FROM listing_dirty WHERE grp > 0)
    AND lang IN (SELECT lang FROM listing_thaw_dirty)
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post'
      AND (o.lang = listing.lang
        OR NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang'));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM (SELECT lang AS v FROM listing_thaw_dirty) l
    CROSS JOIN (SELECT grp AS g FROM listing_dirty WHERE grp > 0) gs
    CROSS JOIN posts p
    WHERE p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE grp IN (SELECT grp FROM listing_dirty WHERE grp > 0)
    AND lang IN (SELECT lang FROM listing_thaw_dirty)
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM (SELECT grp AS g FROM listing_dirty WHERE grp > 0) d
    CROSS JOIN listing l ON l.grp = d.g
    CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_thaw_dirty)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_thaw_full))
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native
    WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native;
  UPDATE listing_counts SET entries = 0, native = 0
    WHERE kind IN ('home', 'author', 'series', 'tag')
        AND lang IN (SELECT lang FROM listing_thaw_full)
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
  DELETE FROM listing_frozen_since WHERE lang NOT IN (SELECT lang FROM listing_frozen);
  DELETE FROM listing_dirty WHERE NOT EXISTS (SELECT 1 FROM listing_frozen);
  DELETE FROM listing WHERE native = 0 AND lang IN (SELECT lang FROM listing_fallbacks
    WHERE (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing_fallbacks
    WHERE (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang';
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM (SELECT v FROM listing_langs WHERE v NOT IN (SELECT lang FROM listing_fallbacks)
          AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang') l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE NOT EXISTS (SELECT 1 FROM listing x WHERE x.grp = gs.g AND x.lang = l.v)
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO NOTHING;
  INSERT INTO listing_fallbacks (lang) SELECT v FROM listing_langs
    WHERE NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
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
  INSERT INTO listing_dirty (grp, since)
    SELECT 0, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER)
    WHERE EXISTS (SELECT 1 FROM listing_counts
      WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
      AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
        FROM settings WHERE key = 'multilang') IS 'by_lang'
      AND lang NOT IN (SELECT lang FROM listing_frozen))
    ON CONFLICT (grp) DO NOTHING;
  INSERT INTO listing_frozen_since (lang, since)
    SELECT lang, (SELECT since FROM listing_dirty WHERE grp = 0) FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
      AND lang NOT IN (SELECT lang FROM listing_frozen)
    ON CONFLICT (lang) DO UPDATE SET since = excluded.since;
  INSERT INTO listing_frozen (lang) SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0 AND lang NOT IN (SELECT v FROM listing_langs)
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
  DELETE FROM listing WHERE lang IN (SELECT lang FROM listing_thaw_full)
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post'
      AND (o.lang = listing.lang
        OR NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang'));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM listing_langs l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_thaw_full))
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE lang IN (SELECT lang FROM listing_thaw_full)
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_thaw_full)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  DELETE FROM listing WHERE grp IN (SELECT grp FROM listing_dirty WHERE grp > 0)
    AND lang IN (SELECT lang FROM listing_thaw_dirty)
    AND NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post'
      AND (o.lang = listing.lang
        OR NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang'));
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM (SELECT lang AS v FROM listing_thaw_dirty) l
    CROSS JOIN (SELECT grp AS g FROM listing_dirty WHERE grp > 0) gs
    CROSS JOIN posts p
    WHERE p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'
           AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
             FROM settings WHERE key = 'multilang') IS 'by_lang'))
    ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, pinned = excluded.pinned,
      published_at = excluded.published_at, author_id = excluded.author_id,
      series_id = excluded.series_id, series_position = excluded.series_position,
      native = excluded.native
    WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned
      OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id
      OR series_id IS NOT excluded.series_id OR series_position IS NOT excluded.series_position
      OR native IS NOT excluded.native;
  DELETE FROM tag_listing WHERE grp IN (SELECT grp FROM listing_dirty WHERE grp > 0)
    AND lang IN (SELECT lang FROM listing_thaw_dirty)
    AND NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id
      WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
      AND pt.tag_id = tag_listing.tag_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
    FROM (SELECT grp AS g FROM listing_dirty WHERE grp > 0) d
    CROSS JOIN listing l ON l.grp = d.g
    CROSS JOIN post_tags pt ON pt.post_id = l.post_id
    WHERE l.lang IN (SELECT lang FROM listing_thaw_dirty)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, author_id
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
      WHERE series_id IS NOT NULL AND lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, series_id
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
      WHERE lang IN (SELECT v FROM listing_langs WHERE v NOT IN (
        SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        UNION SELECT lang FROM listing_thaw_full)
      GROUP BY lang, tag_id
    UNION ALL SELECT 'home', l.v, 0, (SELECT COUNT(*) FROM listing WHERE lang = l.v),
      (SELECT COALESCE(SUM(native), 0) FROM listing WHERE lang = l.v) FROM listing_langs l
      WHERE (l.v NOT IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0)
        OR l.v IN (SELECT lang FROM listing_thaw_full))
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
      native = excluded.native
    WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native;
  UPDATE listing_counts SET entries = 0, native = 0
    WHERE kind IN ('home', 'author', 'series', 'tag')
        AND lang IN (SELECT lang FROM listing_thaw_full)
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
  DELETE FROM listing_frozen_since WHERE lang NOT IN (SELECT lang FROM listing_frozen);
  DELETE FROM listing_dirty WHERE NOT EXISTS (SELECT 1 FROM listing_frozen);
  DELETE FROM listing WHERE native = 0 AND lang IN (SELECT lang FROM listing_fallbacks
    WHERE (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang');
  DELETE FROM listing_fallbacks
    WHERE (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang';
  INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                       series_position, native)
    SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
           p.series_position, p.lang = l.v
    FROM (SELECT v FROM listing_langs WHERE v NOT IN (SELECT lang FROM listing_fallbacks)
          AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
          FROM settings WHERE key = 'multilang') IS 'by_lang') l
    CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
                WHERE status = 'published' AND kind = 'post') gs
    CROSS JOIN posts p
    WHERE NOT EXISTS (SELECT 1 FROM listing x WHERE x.grp = gs.g AND x.lang = l.v)
      AND p.id = COALESCE(
      (SELECT o.id FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.lang = l.v AND o.status = 'published' AND o.kind = 'post'),
      (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = gs.g
         AND o.status = 'published' AND o.kind = 'post'))
    ON CONFLICT (grp, lang) DO NOTHING;
  INSERT INTO listing_fallbacks (lang) SELECT v FROM listing_langs
    WHERE NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
    ON CONFLICT (lang) DO NOTHING;
END;

-- Existing sites. While by_lang: no fallback row is wanted; deleting each listing row fires
-- 0019's row trigger (its tag rows, its counters). Every built language is listed then, so the
-- trigger's language test passes; the tag_listing statement only catches strays (it finds none
-- when the tables match the triggers). Read by language; the test sits in the language list, so
-- while off (or on a re-run) no row is read.
DELETE FROM listing WHERE native = 0 AND lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
        FROM settings WHERE key = 'multilang') IS 'by_lang');
DELETE FROM tag_listing WHERE native = 0 AND lang IN (SELECT lang FROM listing_counts
    WHERE kind = 'home' AND key_id = 0
      AND (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
        FROM settings WHERE key = 'multilang') IS 'by_lang');
-- While off: every built language holds its fallbacks (the rule before this migration), the
-- frozen ones included, so each is marked built.
INSERT INTO listing_fallbacks (lang) SELECT lang FROM listing_counts
  WHERE kind = 'home' AND key_id = 0
    AND NOT (SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') END
      FROM settings WHERE key = 'multilang') IS 'by_lang'
  ON CONFLICT (lang) DO NOTHING;
