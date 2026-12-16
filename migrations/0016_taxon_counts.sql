-- plumblog schema v16 (issue #207): per-language counters of listed posts (status 'published',
-- kind 'post') for each tag and series. `/tag` and `/series` read the top 500 counter rows of
-- the language instead of grouping every (post, tag) pair, and the footer's Tags/Series links
-- become one index probe each, exact instead of a window over the 50 newest posts.
--
-- Kept by triggers, not the Worker: every path that changes a post, its tags or a series (the
-- API, the publish cron, FK actions, a restore, hand-run INSERT, UPDATE or DELETE) updates the
-- counters inside the same statement, so concurrent writes cannot leave them half done. Not
-- covered: REPLACE (INSERT OR REPLACE) on post_tags or posts, whose implicit delete fires no
-- trigger while recursive_triggers is off; the app never uses it, and the heal fixes the
-- drift on the next deploy. Rows that reach 0 stay
-- (reads skip `posts > 0`); deleting them would cost a statement on every decrement.
--
-- Existing rows: nothing is read-modified or dropped. The triggers are created first, then
-- the counters are set to a recount (upsert to the absolute value), so a write landing
-- between the two is counted either way. `blog` recounts again right after applying
-- migrations on every setup, deploy and restore (crates/cli/src/taxon_counts.rs) and refuses
-- to go on if a trigger is missing.
-- Re-running by hand: every CREATE has IF NOT EXISTS and the backfill writes absolute values,
-- so a second run changes nothing. Rollback: DROP TRIGGER the six triggers below, then
-- DROP TABLE tag_counts; DROP TABLE series_counts; a Worker from before never names them.
--
-- Cost: see docs/ARCHITECTURE.md (Reader site, budgets): about one counter write per tag of
-- a listed post whose tags, language or listing change.

CREATE TABLE IF NOT EXISTS tag_counts (
  tag_id INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
  lang   TEXT NOT NULL,
  posts  INTEGER NOT NULL,
  PRIMARY KEY (tag_id, lang)
) WITHOUT ROWID;
-- `/tag` of a language: most used first, then the older tag, read in index order.
CREATE INDEX IF NOT EXISTS tag_counts_lang ON tag_counts (lang, posts DESC, tag_id);

CREATE TABLE IF NOT EXISTS series_counts (
  series_id INTEGER NOT NULL REFERENCES series (id) ON DELETE CASCADE,
  lang      TEXT NOT NULL,
  posts     INTEGER NOT NULL,
  PRIMARY KEY (series_id, lang)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS series_counts_lang ON series_counts (lang, posts DESC, series_id);

-- A tag added to a listed post.
CREATE TRIGGER IF NOT EXISTS post_tags_count_insert AFTER INSERT ON post_tags BEGIN
  INSERT INTO tag_counts (tag_id, lang, posts)
    SELECT NEW.tag_id, p.lang, 1 FROM posts p
    WHERE p.id = NEW.post_id AND p.status = 'published' AND p.kind = 'post'
    ON CONFLICT (tag_id, lang) DO UPDATE SET posts = posts + 1;
END;

-- A tag removed from a listed post. A plain UPDATE: when the tag itself is being deleted its
-- counter row may already be gone (FK cascade), which is then a no-op.
CREATE TRIGGER IF NOT EXISTS post_tags_count_delete AFTER DELETE ON post_tags BEGIN
  UPDATE tag_counts SET posts = posts - 1
    WHERE tag_id = OLD.tag_id AND lang = (SELECT p.lang FROM posts p
      WHERE p.id = OLD.post_id AND p.status = 'published' AND p.kind = 'post');
END;

-- A link moved by hand (the app deletes and reinserts instead): out of the old (tag, lang of
-- the old post), into the new one.
CREATE TRIGGER IF NOT EXISTS post_tags_count_update AFTER UPDATE ON post_tags BEGIN
  UPDATE tag_counts SET posts = posts - 1
    WHERE tag_id = OLD.tag_id AND lang = (SELECT p.lang FROM posts p
      WHERE p.id = OLD.post_id AND p.status = 'published' AND p.kind = 'post');
  INSERT INTO tag_counts (tag_id, lang, posts)
    SELECT NEW.tag_id, p.lang, 1 FROM posts p
    WHERE p.id = NEW.post_id AND p.status = 'published' AND p.kind = 'post'
    ON CONFLICT (tag_id, lang) DO UPDATE SET posts = posts + 1;
END;

-- A post created listed in a series (its tags are inserted after it, by the trigger above).
CREATE TRIGGER IF NOT EXISTS posts_count_insert AFTER INSERT ON posts
  WHEN NEW.status = 'published' AND NEW.kind = 'post' AND NEW.series_id IS NOT NULL
BEGIN
  INSERT INTO series_counts (series_id, lang, posts) VALUES (NEW.series_id, NEW.lang, 1)
    ON CONFLICT (series_id, lang) DO UPDATE SET posts = posts + 1;
END;

-- A post entering or leaving the listing, or moving language or series: its current tags
-- (the save replaces them after this, through the post_tags triggers) and series move from
-- the old (lang, series) to the new one. Unchanged parts write nothing.
CREATE TRIGGER IF NOT EXISTS posts_count_update AFTER UPDATE OF status, kind, lang, series_id
  ON posts
  WHEN (OLD.status = 'published' AND OLD.kind = 'post')
    OR (NEW.status = 'published' AND NEW.kind = 'post')
BEGIN
  UPDATE tag_counts SET posts = posts - 1
    WHERE OLD.status = 'published' AND OLD.kind = 'post'
      AND NOT (NEW.status = 'published' AND NEW.kind = 'post' AND NEW.lang = OLD.lang)
      AND lang = OLD.lang
      AND tag_id IN (SELECT tag_id FROM post_tags WHERE post_id = OLD.id);
  INSERT INTO tag_counts (tag_id, lang, posts)
    SELECT tag_id, NEW.lang, 1 FROM post_tags
    WHERE post_id = NEW.id AND NEW.status = 'published' AND NEW.kind = 'post'
      AND NOT (OLD.status = 'published' AND OLD.kind = 'post' AND OLD.lang = NEW.lang)
    ON CONFLICT (tag_id, lang) DO UPDATE SET posts = posts + 1;
  UPDATE series_counts SET posts = posts - 1
    WHERE OLD.status = 'published' AND OLD.kind = 'post'
      AND NOT (NEW.status = 'published' AND NEW.kind = 'post' AND NEW.lang = OLD.lang
               AND NEW.series_id IS OLD.series_id)
      AND series_id = OLD.series_id AND lang = OLD.lang;
  INSERT INTO series_counts (series_id, lang, posts)
    SELECT NEW.series_id, NEW.lang, 1
    WHERE NEW.series_id IS NOT NULL AND NEW.status = 'published' AND NEW.kind = 'post'
      AND NOT (OLD.status = 'published' AND OLD.kind = 'post' AND OLD.lang = NEW.lang
               AND OLD.series_id IS NEW.series_id)
    ON CONFLICT (series_id, lang) DO UPDATE SET posts = posts + 1;
END;

-- A listed post deleted (the API deletes only trashed posts; a restore or hand-run SQL may
-- not). Its tags are removed here, while the post is still listed, so the post_tags trigger
-- counts them down whatever order SQLite runs the FK cascade in; the cascade then finds none.
CREATE TRIGGER IF NOT EXISTS posts_count_delete BEFORE DELETE ON posts
  WHEN OLD.status = 'published' AND OLD.kind = 'post'
BEGIN
  DELETE FROM post_tags WHERE post_id = OLD.id;
  UPDATE series_counts SET posts = posts - 1
    WHERE series_id = OLD.series_id AND lang = OLD.lang;
END;

-- Backfill: the recount of every (tag or series, language) with a listed post.
INSERT INTO tag_counts (tag_id, lang, posts)
  SELECT pt.tag_id, p.lang, COUNT(*) FROM post_tags pt CROSS JOIN posts p ON p.id = pt.post_id
  WHERE p.status = 'published' AND p.kind = 'post' GROUP BY pt.tag_id, p.lang
  ON CONFLICT (tag_id, lang) DO UPDATE SET posts = excluded.posts;
INSERT INTO series_counts (series_id, lang, posts)
  SELECT p.series_id, p.lang, COUNT(*) FROM posts p
  WHERE p.series_id IS NOT NULL AND p.status = 'published' AND p.kind = 'post'
  GROUP BY p.series_id, p.lang
  ON CONFLICT (series_id, lang) DO UPDATE SET posts = excluded.posts;
