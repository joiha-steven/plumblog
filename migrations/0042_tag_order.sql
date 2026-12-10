-- plumblog schema v42: a post's tags keep the writer's order, the first being its primary
-- section; a tag can be a section (docs/ARCHITECTURE.md, sections).
--
-- post_tags.position: 1-based place of the tag in its post; 0 = unset. Every read orders by
-- (position, tag_id): while a deploy runs, the Worker from before inserts links with position 0,
-- and the tie-break on tag_id still gives one stable order (such a link sorts first until the
-- post is saved again).
-- tags.section_order: NULL = not a section; otherwise a section, sections ordered by it.
--
-- Existing rows: no row is written. Every link stays at position 0 until its post is saved
-- again, and the tie-break gives them the order readers saw before (by tag id). No backfill: at
-- 15k posts it would write about two D1 rows per link, past the free plan's daily writes.
-- No row is deleted; no tag is made a section.
-- Re-running the file: wrangler and `blog` record applied files and never run one twice; run by
-- hand a second time, the first ALTER fails ("duplicate column name") before anything else.
-- Rollback: restore the trigger SQL of 0016, 0021, 0022 and 0039 (DROP and CREATE), then
-- DROP INDEX post_tags_order; DROP INDEX tags_section; ALTER TABLE post_tags DROP COLUMN
-- position; ALTER TABLE tags DROP COLUMN section_order. The Worker from before names neither.
--
-- Cost: one more index entry per link (post_tags_order: every post page and list card reads a
-- post's tags in order through it, with no sort), one per section tag (tags_section).
ALTER TABLE post_tags ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tags ADD COLUMN section_order INTEGER;
CREATE INDEX IF NOT EXISTS post_tags_order ON post_tags (post_id, position, tag_id);
CREATE INDEX IF NOT EXISTS tags_section ON tags (section_order, id)
  WHERE section_order IS NOT NULL;

-- A reorder writes only `position`: the tag counts (0016), the tag listing (0021) and its
-- dirty marks (0022) do not depend on it, so their update triggers fire only when a link
-- moves (UPDATE OF post_id, tag_id).
DROP TRIGGER IF EXISTS post_tags_count_update;
CREATE TRIGGER IF NOT EXISTS post_tags_count_update AFTER UPDATE OF post_id, tag_id
  ON post_tags BEGIN
  UPDATE tag_counts SET posts = posts - 1
    WHERE tag_id = OLD.tag_id AND lang = (SELECT p.lang FROM posts p
      WHERE p.id = OLD.post_id AND p.status = 'published' AND p.kind = 'post');
  INSERT INTO tag_counts (tag_id, lang, posts)
    SELECT NEW.tag_id, p.lang, 1 FROM posts p
    WHERE p.id = NEW.post_id AND p.status = 'published' AND p.kind = 'post'
    ON CONFLICT (tag_id, lang) DO UPDATE SET posts = posts + 1;
END;

DROP TRIGGER IF EXISTS listing_tag_update;
CREATE TRIGGER IF NOT EXISTS listing_tag_update AFTER UPDATE OF post_id, tag_id
  ON post_tags BEGIN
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

DROP TRIGGER IF EXISTS listing_dirty_tag_update;
CREATE TRIGGER IF NOT EXISTS listing_dirty_tag_update AFTER UPDATE OF post_id, tag_id
  ON post_tags
  WHEN EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) SELECT translation_group FROM posts
    WHERE id IN (NEW.post_id, OLD.post_id) AND status = 'published' AND kind = 'post'
    ON CONFLICT (grp) DO NOTHING;
END;

-- The content version (0039, crates/worker/src/d1/version_rules.rs): readers see the order
-- and the sections, so both new columns are watched.
DROP TRIGGER IF EXISTS version_post_tags_update;
CREATE TRIGGER IF NOT EXISTS version_post_tags_update AFTER UPDATE OF post_id, tag_id, position
  ON post_tags
  WHEN (EXISTS (SELECT 1 FROM posts WHERE id = OLD.post_id AND status = 'published') OR EXISTS (SELECT 1 FROM posts WHERE id = NEW.post_id AND status = 'published'))
    AND (OLD.post_id IS NOT NEW.post_id OR OLD.tag_id IS NOT NEW.tag_id OR OLD.position IS NOT NEW.position)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;

DROP TRIGGER IF EXISTS version_tags_update;
CREATE TRIGGER IF NOT EXISTS version_tags_update AFTER UPDATE OF slug, name, section_order
  ON tags
  WHEN (EXISTS (SELECT 1 FROM post_tags pt JOIN posts p ON p.id = pt.post_id WHERE pt.tag_id = OLD.id AND p.status = 'published'))
    AND (OLD.slug IS NOT NEW.slug OR OLD.name IS NOT NEW.name OR OLD.section_order IS NOT NEW.section_order)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
