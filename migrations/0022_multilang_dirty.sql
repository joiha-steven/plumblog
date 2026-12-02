-- plumblog schema v22: while multilang is off, the groups whose listing changed are recorded,
-- so turning it back on rebuilds each frozen language's rows for those groups only
-- (decision 2026-12-01-multilang-switch). 0021 rebuilt a frozen language by reading all of it
-- whatever changed: about 1,060,000 D1 rows read at 15,000 posts with three frozen languages
-- after no edit at all.
--
-- `listing_dirty`: a set of translation group ids (an insert of a group already there writes
-- nothing). Triggers below add a group when a write could change its listing rows: a listed
-- post inserted, deleted, or updated in a listing column (both groups when it changes group);
-- a link of a listed post to a tag added, removed or moved. That covers every other source:
-- a tag deleted or merged removes its links through the FK cascade, a series deleted sets
-- `series_id` NULL through its FK (an UPDATE of posts), authors and series move by UPDATEs of
-- posts, and the languages themselves are the settings triggers' own work. They add only while
-- a language is frozen (`EXISTS` on `listing_frozen`, empty on a by_lang site: a by_lang save
-- reads no row more). A listing row depends only on its group's posts and a tag row on its
-- listing row and that post's links, so the frozen rows of groups not in the set are still
-- right, and counters move by 0019's row triggers as the rebuild rewrites rows (a frozen
-- language has its home row), so nothing is recounted.
--
-- Trust: the set is complete only for languages frozen while it was kept. Row grp = 0 holds
-- the id of the current run (`since`: its start, ms since 1970), written when a language
-- freezes and no run is on; `listing_frozen_since` gives each language frozen from here on the
-- run it froze in. A frozen language is rebuilt from the set (`listing_thaw_dirty`) only when
-- its run is the current one; otherwise (frozen by 0021 before this migration, or the set
-- emptied by hand: the run row goes with it) the whole language is rebuilt and recounted as in
-- 0021 (`listing_thaw_full`). The set is emptied when no language is frozen any more.
--
-- Existing rows: none read-modified. Two empty tables and three views are created, six
-- triggers added, and the three `listing_langs_*` settings triggers dropped and created again
-- (0021's bodies with the frozen part split as above). A language frozen before this migration
-- has no `listing_frozen_since` row, so it takes the full rebuild once.
-- Re-running by hand: every CREATE has IF NOT EXISTS; the settings triggers are dropped and
-- made again the same; no row is written.
-- Rollback: turn multilang to by_lang first (frozen languages are rebuilt and both tables are
-- empty), deploy a Worker from before this migration, DROP the six `listing_dirty_*` triggers,
-- the three views and the three settings triggers, run 0021's three CREATE TRIGGER
-- listing_langs_* again, then DROP TABLE listing_frozen_since and listing_dirty.

CREATE TABLE IF NOT EXISTS listing_dirty (grp INTEGER PRIMARY KEY, since INTEGER);
CREATE TABLE IF NOT EXISTS listing_frozen_since (lang TEXT PRIMARY KEY, since INTEGER NOT NULL)
  WITHOUT ROWID;

-- Frozen languages whose run is the current one: their changes are all in `listing_dirty`.
CREATE VIEW IF NOT EXISTS listing_frozen_tracked (lang) AS
  SELECT s.lang FROM listing_frozen_since s
  WHERE s.lang IN (SELECT lang FROM listing_frozen)
    AND s.since = (SELECT since FROM listing_dirty WHERE grp = 0);
-- Frozen languages listed again: from the set, or whole.
CREATE VIEW IF NOT EXISTS listing_thaw_dirty (lang) AS
  SELECT lang FROM listing_frozen_tracked WHERE lang IN (SELECT v FROM listing_langs);
CREATE VIEW IF NOT EXISTS listing_thaw_full (lang) AS
  SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs)
    AND lang NOT IN (SELECT lang FROM listing_frozen_tracked);

-- The WHENs are those of 0019/0021's listing triggers, plus the frozen gate.
CREATE TRIGGER IF NOT EXISTS listing_dirty_post_insert AFTER INSERT ON posts
  WHEN NEW.status = 'published' AND NEW.kind = 'post' AND EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) VALUES (NEW.translation_group) ON CONFLICT (grp) DO NOTHING;
END;

CREATE TRIGGER IF NOT EXISTS listing_dirty_post_delete AFTER DELETE ON posts
  WHEN OLD.status = 'published' AND OLD.kind = 'post' AND EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) VALUES (OLD.translation_group) ON CONFLICT (grp) DO NOTHING;
END;

CREATE TRIGGER IF NOT EXISTS listing_dirty_post_update AFTER UPDATE OF status, kind, lang,
  translation_group, pinned, published_at, author_id, series_id, series_position ON posts
  WHEN ((OLD.status = 'published' AND OLD.kind = 'post')
     OR (NEW.status = 'published' AND NEW.kind = 'post'))
    AND (OLD.status IS NOT NEW.status OR OLD.kind IS NOT NEW.kind OR OLD.lang IS NOT NEW.lang
      OR OLD.translation_group IS NOT NEW.translation_group OR OLD.pinned IS NOT NEW.pinned
      OR OLD.published_at IS NOT NEW.published_at OR OLD.author_id IS NOT NEW.author_id
      OR OLD.series_id IS NOT NEW.series_id OR OLD.series_position IS NOT NEW.series_position)
    AND EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) VALUES (NEW.translation_group) ON CONFLICT (grp) DO NOTHING;
  INSERT INTO listing_dirty (grp) SELECT OLD.translation_group
    WHERE OLD.translation_group IS NOT NEW.translation_group ON CONFLICT (grp) DO NOTHING;
END;

-- A link counts only for a listed post (a draft's tags list nothing). On a post's delete,
-- 0016's trigger removes its links first, while the post is still there.
CREATE TRIGGER IF NOT EXISTS listing_dirty_tag_insert AFTER INSERT ON post_tags
  WHEN EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) SELECT translation_group FROM posts
    WHERE id = NEW.post_id AND status = 'published' AND kind = 'post'
    ON CONFLICT (grp) DO NOTHING;
END;

CREATE TRIGGER IF NOT EXISTS listing_dirty_tag_delete AFTER DELETE ON post_tags
  WHEN EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) SELECT translation_group FROM posts
    WHERE id = OLD.post_id AND status = 'published' AND kind = 'post'
    ON CONFLICT (grp) DO NOTHING;
END;

CREATE TRIGGER IF NOT EXISTS listing_dirty_tag_update AFTER UPDATE ON post_tags
  WHEN EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) SELECT translation_group FROM posts
    WHERE id IN (NEW.post_id, OLD.post_id) AND status = 'published' AND kind = 'post'
    ON CONFLICT (grp) DO NOTHING;
END;

DROP TRIGGER IF EXISTS listing_langs_insert;
DROP TRIGGER IF EXISTS listing_langs_update;
DROP TRIGGER IF EXISTS listing_langs_delete;

-- 0021's settings triggers; a frozen language listed again is rebuilt from `listing_dirty`
-- (`listing_thaw_dirty`: its groups' rows deleted, upserted, their tag rows likewise; the row
-- triggers move the counters) or whole (`listing_thaw_full`, 0021's statements). Then the
-- marks of languages no longer frozen go, and the set once nothing is frozen.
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
        OR l.v IN (SELECT lang FROM listing_thaw_full))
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
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post');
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
         AND o.status = 'published' AND o.kind = 'post'))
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
        OR l.v IN (SELECT lang FROM listing_thaw_full))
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
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post');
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
         AND o.status = 'published' AND o.kind = 'post'))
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
        OR l.v IN (SELECT lang FROM listing_thaw_full))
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
      WHERE o.translation_group = listing.grp AND o.status = 'published' AND o.kind = 'post');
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
         AND o.status = 'published' AND o.kind = 'post'))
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
END;
