-- plumblog schema v19: reader listings materialised per site language. Home, tag, series and
-- author pages list each translation group once (crates/store/src/reader.rs `ReaderFilter`):
-- for each site language X and each group with a listed post (status 'published', kind
-- 'post'), the group's post in X, else its smallest id. Decided with a probe per row, a page
-- reads every language's rows of its key; these tables hold the answer, so a page is one
-- ordered index range and a count is one counter row (crates/worker/src/d1/reader_sql.rs).
--
-- Tables: `listing` (one row per (group, language)), `tag_listing` (one row per (group,
-- language, tag of the representative)), `listing_counts` (entries per (kind, language, key):
-- kind 'home' (key 0), 'author', 'series', 'tag'; `native` counts entries whose post is in that
-- language, which decides the 404 of a tag, series or author page). `listing_langs` is the
-- site's language list as the reader parses it (crates/worker/src/pages/reader_db.rs:
-- `site_lang` when valid else 'en', plus the valid items of `site_languages`).
--
-- Kept by triggers, in layers, each writing only what differs (an upsert whose DO UPDATE has a
-- WHERE, a delete of the rows no longer right), so a no-op save writes nothing:
--   posts -> listing: a write that can move a listed post re-derives its group (both groups
--     when it changes group); a draft's autosave or a title/body edit fires nothing.
--   listing -> tag_listing and counters; post_tags -> tag_listing; tag_listing -> counters.
--   settings (`site_lang`, `site_languages`) -> a removed language's rows are dropped, an added
--     one's built for every group, inside the settings statement.
-- Not covered: REPLACE on posts, post_tags or listing (its implicit delete fires no trigger),
-- and SQL run with the triggers dropped; `blog` heals both after migrations
-- (crates/cli/src/listing.rs) and stops when a trigger below is missing.
--
-- Existing rows: nothing else is read-modified or dropped. The triggers are created first, then
-- the backfill below sets every table to its derivation (absolute values, writing only rows
-- that differ), so a write landing between the two is right either way.
-- Re-running by hand: every CREATE has IF NOT EXISTS and the backfill writes only rows that
-- differ, so a second run writes 0 rows. Rows the first run writes: one per row of the three
-- tables afterwards (SELECT (SELECT COUNT(*) FROM listing) + (SELECT COUNT(*) FROM tag_listing)
-- + (SELECT COUNT(*) FROM listing_counts)), billed with their index entries.
-- Rollback: first deploy a Worker from before this migration (this one reads the tables for
-- every listing page), then DROP the triggers named listing_*, DROP VIEW listing_langs, then
-- DROP TABLE listing_counts; DROP TABLE tag_listing; DROP TABLE listing.
--
-- Cost (D1 rows_written on local D1, tools/worker-test/listing-cost.test.mjs, 3 languages): a
-- draft's autosave, a title edit or a re-save 0 more; publishing a post with 5 tags and a series
-- that represents all 3 languages +84, trashing it +60; a language added at 2,000 posts 11,231
-- (one settings statement, about 90 ms of SQLite time), removed 4,954. Per post and language it
-- represents: 1 listing row (+3 index entries) and 1 row per tag (+1), plus their counters.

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
      FROM settings WHERE key = 'site_languages')) j
  WHERE typeof(j.value) = 'text' AND j.value NOT GLOB '*[^a-z0-9-]*' AND j.value NOT GLOB '*--*'
    AND j.value NOT GLOB '-*' AND j.value NOT GLOB '*-'
    AND (j.value GLOB '[a-z][a-z]' OR j.value GLOB '[a-z][a-z][a-z]'
         OR j.value GLOB '[a-z][a-z]-*' OR j.value GLOB '[a-z][a-z][a-z]-*')
    AND j.value NOT GLOB '*-[a-z0-9]' AND j.value NOT GLOB '*-[a-z0-9]-*'
    AND j.value NOT GLOB '*-[^-][^-][^-][^-][^-][^-][^-][^-][^-]*';

-- Primary key by group first: every trigger rewrites one group, and "is post P the
-- representative in X" is one lookup of (P's group, X).
CREATE TABLE IF NOT EXISTS listing (
  grp             INTEGER NOT NULL,
  lang            TEXT NOT NULL,
  post_id         INTEGER NOT NULL,
  pinned          INTEGER NOT NULL,
  published_at    INTEGER NOT NULL,
  author_id       INTEGER NOT NULL,
  series_id       INTEGER,
  series_position INTEGER,
  native          INTEGER NOT NULL,
  PRIMARY KEY (grp, lang)
) WITHOUT ROWID;
-- Home of X: pinned first, newest, then the higher id; read backwards, covering.
CREATE INDEX IF NOT EXISTS listing_home ON listing (lang, pinned, published_at, post_id);
-- Author page of X: newest first, covering.
CREATE INDEX IF NOT EXISTS listing_author ON listing (lang, author_id, published_at, post_id);
-- Series page of X: reading order (position, date, id), covering. Partial: most posts are in no
-- series and would only pay an entry; `series_id = ?` implies the index's WHERE.
CREATE INDEX IF NOT EXISTS listing_series
  ON listing (lang, series_id, series_position, published_at, post_id)
  WHERE series_id IS NOT NULL;

-- One row per tag of a representative. Primary key by group first, for the same reason.
CREATE TABLE IF NOT EXISTS tag_listing (
  grp          INTEGER NOT NULL,
  lang         TEXT NOT NULL,
  tag_id       INTEGER NOT NULL,
  published_at INTEGER NOT NULL,
  post_id      INTEGER NOT NULL,
  native       INTEGER NOT NULL,
  PRIMARY KEY (grp, lang, tag_id)
) WITHOUT ROWID;
-- Tag page of X: newest first, then the higher id; one range read backwards, covering.
CREATE INDEX IF NOT EXISTS tag_listing_page ON tag_listing (lang, tag_id, published_at, post_id);

-- Entries per (kind, language, key); rows that reach 0 stay (reads skip them), as in 0016.
-- Every listed language has its home row, 0 entries included: the triggers count a language
-- only once it has one (see the settings triggers).
CREATE TABLE IF NOT EXISTS listing_counts (
  kind    TEXT NOT NULL CHECK (kind IN ('home', 'author', 'series', 'tag')),
  lang    TEXT NOT NULL,
  key_id  INTEGER NOT NULL,
  entries INTEGER NOT NULL,
  native  INTEGER NOT NULL,
  PRIMARY KEY (kind, lang, key_id)
) WITHOUT ROWID;
-- `/tag` and `/series` of X: most entries first, then the older id. Partial, one per kind: home
-- and author rows are only ever read by primary key, and SQLite uses a partial index only when
-- the query repeats its WHERE (`kind = 'tag' AND native > 0`). `native > 0`: the index lists
-- only taxa whose page in X is no 404 (a post written in X), so the page reads just its rows;
-- `native` is also a column so the read stays covering (SQLite still tests the term).
CREATE INDEX IF NOT EXISTS listing_counts_tag
  ON listing_counts (lang, entries DESC, key_id, native) WHERE kind = 'tag' AND native > 0;
CREATE INDEX IF NOT EXISTS listing_counts_series
  ON listing_counts (lang, entries DESC, key_id, native) WHERE kind = 'series' AND native > 0;

-- Layer 1: posts -> listing. The body re-derives one group G (NEW or OLD.translation_group):
-- rows of G with no listed post left (or in a language no longer listed) go, then each site
-- language's representative is upserted where it differs. A group's posts are read through
-- `INDEXED BY posts_group_lang`: without ANALYZE (D1 has none) the planner takes `posts_by_date
-- (status, kind)` and reads every published post per group and language (19.5 s for this
-- migration at 8,572 posts; plans asserted in crates/cli/tests/listing/plan.rs).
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

-- AFTER: the group is re-derived without the deleted row. 0016's BEFORE DELETE trigger has
-- already removed a listed post's tags (counted down through tag_listing below).
CREATE TRIGGER IF NOT EXISTS listing_post_delete AFTER DELETE ON posts
  WHEN OLD.status = 'published' AND OLD.kind = 'post'
BEGIN
  DELETE FROM listing WHERE grp = OLD.translation_group AND NOT EXISTS (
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

-- A save sets every column, so the WHEN compares values: only a listed (or once listed) post
-- whose listing columns really changed fires. Both groups when the post changes group.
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

-- Layer 2: listing -> tag_listing and the home, author and series counters.
CREATE TRIGGER IF NOT EXISTS listing_row_insert AFTER INSERT ON listing BEGIN
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT NEW.grp, NEW.lang, pt.tag_id, NEW.published_at, NEW.post_id, NEW.native
    FROM post_tags pt WHERE pt.post_id = NEW.post_id
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  -- A language without its home row is being built by the settings triggers, which count
  -- it once at the end instead of once per row.
  UPDATE listing_counts SET entries = entries + 1, native = native + NEW.native
    WHERE kind = 'home' AND lang = NEW.lang AND key_id = 0;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', NEW.lang, NEW.author_id, 1, NEW.native WHERE EXISTS (SELECT 1 FROM listing_counts WHERE kind = 'home' AND lang = NEW.lang AND key_id = 0)
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = entries + 1,
      native = native + excluded.native;
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'series', NEW.lang, NEW.series_id, 1, NEW.native
    WHERE NEW.series_id IS NOT NULL AND EXISTS (SELECT 1 FROM listing_counts WHERE kind = 'home' AND lang = NEW.lang AND key_id = 0)
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = entries + 1,
      native = native + excluded.native;
END;

-- A language no longer listed is dropped by the settings triggers below, which delete its tag
-- rows and counters wholesale; counting each of its rows down first would only add writes.
CREATE TRIGGER IF NOT EXISTS listing_row_delete AFTER DELETE ON listing
  WHEN OLD.lang IN (SELECT v FROM listing_langs)
BEGIN
  DELETE FROM tag_listing WHERE grp = OLD.grp AND lang = OLD.lang;
  UPDATE listing_counts SET entries = entries - 1, native = native - OLD.native
    WHERE (kind = 'home' AND lang = OLD.lang AND key_id = 0)
       OR (kind = 'author' AND lang = OLD.lang AND key_id = OLD.author_id)
       OR (kind = 'series' AND lang = OLD.lang AND key_id = OLD.series_id);
END;

-- The representative changed (another post: its tags replace the old one's) or its date or
-- nativeness did (copied into its tag rows); author, series and nativeness move counters.
CREATE TRIGGER IF NOT EXISTS listing_row_update AFTER UPDATE ON listing
  WHEN OLD.post_id IS NOT NEW.post_id OR OLD.published_at IS NOT NEW.published_at
    OR OLD.native IS NOT NEW.native OR OLD.author_id IS NOT NEW.author_id
    OR OLD.series_id IS NOT NEW.series_id
BEGIN
  DELETE FROM tag_listing WHERE grp = NEW.grp AND lang = NEW.lang
    AND OLD.post_id IS NOT NEW.post_id
    AND tag_id NOT IN (SELECT tag_id FROM post_tags WHERE post_id = NEW.post_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT NEW.grp, NEW.lang, pt.tag_id, NEW.published_at, NEW.post_id, NEW.native
    FROM post_tags pt WHERE pt.post_id = NEW.post_id
      AND (OLD.post_id IS NOT NEW.post_id OR OLD.published_at IS NOT NEW.published_at
           OR OLD.native IS NOT NEW.native)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
  UPDATE listing_counts SET native = native + NEW.native - OLD.native
    WHERE kind = 'home' AND lang = NEW.lang AND key_id = 0 AND OLD.native <> NEW.native;
  -- Same key: only nativeness moves. Another key: out of the old one, into the new one.
  UPDATE listing_counts SET entries = entries - (OLD.author_id IS NOT NEW.author_id),
      native = native - OLD.native
        + CASE WHEN OLD.author_id IS NEW.author_id THEN NEW.native ELSE 0 END
    WHERE kind = 'author' AND lang = OLD.lang AND key_id = OLD.author_id
      AND (OLD.author_id IS NOT NEW.author_id OR OLD.native <> NEW.native);
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'author', NEW.lang, NEW.author_id, 1, NEW.native
    WHERE OLD.author_id IS NOT NEW.author_id
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = entries + 1,
      native = native + excluded.native;
  UPDATE listing_counts SET entries = entries - (OLD.series_id IS NOT NEW.series_id),
      native = native - OLD.native
        + CASE WHEN OLD.series_id IS NEW.series_id THEN NEW.native ELSE 0 END
    WHERE kind = 'series' AND lang = OLD.lang AND key_id = OLD.series_id
      AND (OLD.series_id IS NOT NEW.series_id OR OLD.native <> NEW.native);
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    SELECT 'series', NEW.lang, NEW.series_id, 1, NEW.native
    WHERE NEW.series_id IS NOT NULL AND OLD.series_id IS NOT NEW.series_id
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = entries + 1,
      native = native + excluded.native;
END;

-- Layer 2: post_tags -> tag_listing, for each language where the post is the representative
-- (none for a draft: a lookup of its group's few listing rows, no write).
CREATE TRIGGER IF NOT EXISTS listing_tag_insert AFTER INSERT ON post_tags BEGIN
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, NEW.tag_id, l.published_at, l.post_id, l.native FROM listing l
    WHERE l.grp = (SELECT translation_group FROM posts WHERE id = NEW.post_id)
      AND l.post_id = NEW.post_id
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
END;

CREATE TRIGGER IF NOT EXISTS listing_tag_delete AFTER DELETE ON post_tags BEGIN
  DELETE FROM tag_listing WHERE tag_id = OLD.tag_id AND post_id = OLD.post_id
    AND grp = (SELECT translation_group FROM posts WHERE id = OLD.post_id);
END;

CREATE TRIGGER IF NOT EXISTS listing_tag_update AFTER UPDATE ON post_tags BEGIN
  DELETE FROM tag_listing WHERE tag_id = OLD.tag_id AND post_id = OLD.post_id
    AND grp = (SELECT translation_group FROM posts WHERE id = OLD.post_id);
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, NEW.tag_id, l.published_at, l.post_id, l.native FROM listing l
    WHERE l.grp = (SELECT translation_group FROM posts WHERE id = NEW.post_id)
      AND l.post_id = NEW.post_id
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
END;

-- Layer 3: tag_listing -> tag counters.
CREATE TRIGGER IF NOT EXISTS listing_tag_row_insert AFTER INSERT ON tag_listing
  WHEN EXISTS (SELECT 1 FROM listing_counts WHERE kind = 'home' AND lang = NEW.lang AND key_id = 0)
BEGIN
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    VALUES ('tag', NEW.lang, NEW.tag_id, 1, NEW.native)
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = entries + 1,
      native = native + excluded.native;
END;

CREATE TRIGGER IF NOT EXISTS listing_tag_row_delete AFTER DELETE ON tag_listing
  WHEN OLD.lang IN (SELECT v FROM listing_langs)
BEGIN
  UPDATE listing_counts SET entries = entries - 1, native = native - OLD.native
    WHERE kind = 'tag' AND lang = OLD.lang AND key_id = OLD.tag_id;
END;

CREATE TRIGGER IF NOT EXISTS listing_tag_row_update AFTER UPDATE OF native ON tag_listing
  WHEN OLD.native <> NEW.native
BEGIN
  UPDATE listing_counts SET native = native + NEW.native - OLD.native
    WHERE kind = 'tag' AND lang = NEW.lang AND key_id = NEW.tag_id;
END;

-- A tag deleted (or merged away): its rows and counters go at once, counters first so the row
-- deletes count nothing down; the FK cascade of its links then finds no row to delete. Saves a
-- counter write per link.
CREATE TRIGGER IF NOT EXISTS listing_tag_gone BEFORE DELETE ON tags BEGIN
  DELETE FROM listing_counts WHERE kind = 'tag' AND key_id = OLD.id
    AND lang IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0);
  DELETE FROM tag_listing WHERE tag_id = OLD.id
    AND lang IN (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0);
END;

-- Site languages: a language that left the list loses its rows (tag rows first, so the
-- triggers above count nothing down) and counters, one that joined gets a row per group, then
-- its counters in one recount, home row last. "Joined" is a listed language with no home row:
-- every listed language has one (0 entries when it lists nothing), from the backfill or from
-- here. Inside the settings statement, so it is never half done.
CREATE TRIGGER IF NOT EXISTS listing_langs_insert AFTER INSERT ON settings
  WHEN NEW.key IN ('site_lang', 'site_languages')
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
  WHEN (NEW.key IN ('site_lang', 'site_languages') OR OLD.key IN ('site_lang', 'site_languages'))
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
  WHEN OLD.key IN ('site_lang', 'site_languages')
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

-- Backfill: every table set to its derivation, writing only rows that differ. Listing rows go
-- through the triggers above (tag rows and counters follow); the last statements set the tag
-- rows and counters to absolute values in case they were already there and wrong.
DELETE FROM listing WHERE lang NOT IN (SELECT v FROM listing_langs) OR NOT EXISTS (
  SELECT 1 FROM posts o INDEXED BY posts_group_lang WHERE o.translation_group = listing.grp
    AND o.status = 'published' AND o.kind = 'post');
INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id,
                     series_position, native)
  SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, p.series_id,
         p.series_position, p.lang = l.v
  FROM listing_langs l
  CROSS JOIN (SELECT DISTINCT translation_group AS g FROM posts
              WHERE status = 'published' AND kind = 'post') gs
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
DELETE FROM tag_listing WHERE NOT EXISTS (SELECT 1 FROM listing l CROSS JOIN post_tags pt
  ON pt.post_id = l.post_id WHERE l.grp = tag_listing.grp AND l.lang = tag_listing.lang
  AND pt.tag_id = tag_listing.tag_id);
INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
  SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native
  FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id WHERE true
  ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
    post_id = excluded.post_id, native = excluded.native
  WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
    OR native IS NOT excluded.native;
DELETE FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag')
  AND lang NOT IN (SELECT v FROM listing_langs);
INSERT INTO listing_counts (kind, lang, key_id, entries, native)
  SELECT 'home', lang, 0, COUNT(*), SUM(native) FROM listing GROUP BY lang
  UNION ALL SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing
    GROUP BY lang, author_id
  UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing
    WHERE series_id IS NOT NULL GROUP BY lang, series_id
  UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing
    GROUP BY lang, tag_id
  ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries,
    native = excluded.native
  WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native;
INSERT INTO listing_counts (kind, lang, key_id, entries, native)
  SELECT 'home', v, 0, 0, 0 FROM listing_langs WHERE true ON CONFLICT DO NOTHING;
-- One probe per counter row, by kind (CASE evaluates only its branch): a single EXISTS with an
-- OR of kinds read a whole language of `listing` for every tag row.
UPDATE listing_counts SET entries = 0, native = 0 WHERE (entries <> 0 OR native <> 0)
  AND NOT CASE kind
    WHEN 'home' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_home
      WHERE l.lang = listing_counts.lang)
    WHEN 'author' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_author
      WHERE l.lang = listing_counts.lang AND l.author_id = listing_counts.key_id)
    WHEN 'series' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_series
      WHERE l.lang = listing_counts.lang AND l.series_id = listing_counts.key_id)
    ELSE EXISTS (SELECT 1 FROM tag_listing t INDEXED BY tag_listing_page
      WHERE t.lang = listing_counts.lang AND t.tag_id = listing_counts.key_id) END;
