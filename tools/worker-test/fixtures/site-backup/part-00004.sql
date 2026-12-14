INSERT INTO "tag_listing" ("grp", "lang", "tag_id", "published_at", "post_id", "native") VALUES
(1,'en',1,1795176000000,1,1),
(1,'en',2,1795176000000,1,1),
(2,'en',3,1790942400000,2,1),
(2,'en',4,1790942400000,2,1),
(3,'en',5,1786708800000,3,1),
(3,'en',6,1786708800000,3,1),
(4,'en',6,1784548800000,4,1),
(5,'en',1,1777809600000,5,1),
(5,'en',2,1777809600000,5,1),
(6,'en',10,1770811200000,6,1),
(7,'en',1,1762689600000,7,1),
(7,'en',11,1762689600000,7,1),
(8,'en',10,1755259200000,8,1),
(9,'en',10,1748779200000,9,1),
(9,'vi',10,1748606400000,10,1),
(901,'en',1,5,11,1);
INSERT INTO "listing_counts" ("kind", "lang", "key_id", "entries", "native") VALUES
('author','en',1,10,10),
('author','vi',1,1,1),
('home','en',0,10,10),
('home','vi',0,1,1),
('tag','en',1,4,4),
('tag','en',2,2,2),
('tag','en',3,1,1),
('tag','en',4,1,1),
('tag','en',5,1,1),
('tag','en',6,2,2),
('tag','en',10,3,3),
('tag','en',11,1,1),
('tag','vi',10,1,1);
-- reconcile
DELETE FROM "sessions" WHERE "user_id" IS NOT NULL AND "user_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "passkeys" WHERE "user_id" IS NOT NULL AND "user_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "invites" WHERE "used_by" IS NOT NULL AND "used_by" NOT IN (SELECT "id" FROM "users");
DELETE FROM "invites" WHERE "created_by" IS NOT NULL AND "created_by" NOT IN (SELECT "id" FROM "users");
DELETE FROM "media" WHERE "uploaded_by" IS NOT NULL AND "uploaded_by" NOT IN (SELECT "id" FROM "users");
DELETE FROM "posts" WHERE "series_id" IS NOT NULL AND "series_id" NOT IN (SELECT "id" FROM "series");
DELETE FROM "posts" WHERE "cover_media_id" IS NOT NULL AND "cover_media_id" NOT IN (SELECT "id" FROM "media");
DELETE FROM "posts" WHERE "author_id" IS NOT NULL AND "author_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "post_tags" WHERE "tag_id" IS NOT NULL AND "tag_id" NOT IN (SELECT "id" FROM "tags");
DELETE FROM "post_tags" WHERE "post_id" IS NOT NULL AND "post_id" NOT IN (SELECT "id" FROM "posts");
DELETE FROM "post_media" WHERE "media_id" IS NOT NULL AND "media_id" NOT IN (SELECT "id" FROM "media");
DELETE FROM "post_media" WHERE "post_id" IS NOT NULL AND "post_id" NOT IN (SELECT "id" FROM "posts");
DELETE FROM "revisions" WHERE "author_id" IS NOT NULL AND "author_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "revisions" WHERE "post_id" IS NOT NULL AND "post_id" NOT IN (SELECT "id" FROM "posts");
DELETE FROM "system_log" WHERE "actor_id" IS NOT NULL AND "actor_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "auth_challenges" WHERE "user_id" IS NOT NULL AND "user_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "webhook_deliveries" WHERE "webhook_id" IS NOT NULL AND "webhook_id" NOT IN (SELECT "id" FROM "webhooks");
DELETE FROM "tag_counts" WHERE "tag_id" IS NOT NULL AND "tag_id" NOT IN (SELECT "id" FROM "tags");
DELETE FROM "series_counts" WHERE "series_id" IS NOT NULL AND "series_id" NOT IN (SELECT "id" FROM "series");
DELETE FROM "api_tokens" WHERE "user_id" IS NOT NULL AND "user_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "media_uploads" WHERE "media_id" IS NOT NULL AND "media_id" NOT IN (SELECT "id" FROM "media");
DELETE FROM "media_uploads" WHERE "user_id" IS NOT NULL AND "user_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "media_upload_parts" WHERE "upload_id" IS NOT NULL AND "upload_id" NOT IN (SELECT "id" FROM "media_uploads");
DELETE FROM "comments" WHERE "reply_to_id" IS NOT NULL AND "reply_to_id" NOT IN (SELECT "id" FROM "comments");
DELETE FROM "comments" WHERE "author_user_id" IS NOT NULL AND "author_user_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "comments" WHERE "commenter_id" IS NOT NULL AND "commenter_id" NOT IN (SELECT "id" FROM "commenters");
DELETE FROM "comments" WHERE "parent_id" IS NOT NULL AND "parent_id" NOT IN (SELECT "id" FROM "comments");
DELETE FROM "comments" WHERE "post_id" IS NOT NULL AND "post_id" NOT IN (SELECT "id" FROM "posts");
DELETE FROM "comment_subscriptions" WHERE "comment_id" IS NOT NULL AND "comment_id" NOT IN (SELECT "id" FROM "comments");
DELETE FROM "comment_reply_mail" WHERE "comment_id" IS NOT NULL AND "comment_id" NOT IN (SELECT "id" FROM "comments");
DELETE FROM "comment_events_seen" WHERE "comment_id" IS NOT NULL AND "comment_id" NOT IN (SELECT "id" FROM "comments");
DELETE FROM "two_step" WHERE "user_id" IS NOT NULL AND "user_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "two_step_recovery" WHERE "user_id" IS NOT NULL AND "user_id" NOT IN (SELECT "id" FROM "users");
DELETE FROM "two_step_challenges" WHERE "user_id" IS NOT NULL AND "user_id" NOT IN (SELECT "id" FROM "users");
CREATE INDEX sessions_user ON sessions (user_id);
CREATE INDEX sessions_expiry ON sessions (expires_at);
CREATE INDEX passkeys_user ON passkeys (user_id);
CREATE INDEX invites_created ON invites (created_at);
CREATE INDEX invites_creator ON invites (created_by);
CREATE INDEX invites_used_by ON invites (used_by);
CREATE INDEX media_created ON media (created_at, id);
CREATE INDEX media_uploader ON media (uploaded_by);
CREATE UNIQUE INDEX posts_lang_slug ON posts (lang, slug);
CREATE UNIQUE INDEX posts_group_lang ON posts (translation_group, lang);
CREATE INDEX posts_listing ON posts (status, kind, lang, published_at);
CREATE INDEX posts_author ON posts (author_id, status, published_at);
CREATE INDEX posts_series ON posts (series_id, series_position);
CREATE INDEX posts_admin ON posts (status, updated_at);
CREATE INDEX posts_cover ON posts (cover_media_id);
CREATE INDEX post_tags_tag ON post_tags (tag_id, post_id);
CREATE INDEX post_media_media ON post_media (media_id, post_id);
CREATE INDEX revisions_post ON revisions (post_id, created_at);
CREATE INDEX revisions_author ON revisions (author_id);
CREATE INDEX redirects_to ON redirects (to_path);
CREATE INDEX comments_post ON comments (post_id, status, created_at);
CREATE INDEX comments_status ON comments (status, created_at);
CREATE INDEX comments_parent ON comments (parent_id);
CREATE INDEX system_log_at ON system_log (at_ms);
CREATE INDEX system_log_kind ON system_log (kind, at_ms);
CREATE INDEX system_log_actor ON system_log (actor_id, at_ms);
CREATE INDEX auth_challenges_expiry ON auth_challenges (expires_at);
CREATE INDEX auth_challenges_user ON auth_challenges (user_id);
CREATE INDEX webhook_deliveries_due ON webhook_deliveries (next_at_ms);
CREATE INDEX webhook_deliveries_webhook ON webhook_deliveries (webhook_id, id);
CREATE INDEX webhook_deliveries_finished ON webhook_deliveries (created_at_ms) WHERE next_at_ms IS NULL;
CREATE INDEX posts_home ON posts (status, kind, lang, pinned, published_at);
CREATE INDEX posts_by_date ON posts (status, kind, published_at);
CREATE UNIQUE INDEX posts_author_client ON posts (author_id, client_id)
  WHERE client_id IS NOT NULL;
CREATE INDEX posts_author_listing ON posts (author_id, status, kind, lang, published_at);
CREATE INDEX tags_sort_key ON tags (sort_key, id);
CREATE INDEX tag_counts_lang ON tag_counts (lang, posts DESC, tag_id);
CREATE INDEX series_counts_lang ON series_counts (lang, posts DESC, series_id);
CREATE INDEX posts_excerpt_auto_unknown ON posts (id) WHERE excerpt_auto IS NULL;
CREATE INDEX listing_home ON listing (lang, pinned, published_at, post_id);
CREATE INDEX listing_author ON listing (lang, author_id, published_at, post_id);
CREATE INDEX listing_series
  ON listing (lang, series_id, series_position, published_at, post_id)
  WHERE series_id IS NOT NULL;
CREATE INDEX tag_listing_page ON tag_listing (lang, tag_id, published_at, post_id);
CREATE INDEX listing_counts_tag
  ON listing_counts (lang, entries DESC, key_id, native) WHERE kind = 'tag' AND native > 0;
CREATE INDEX listing_counts_series
  ON listing_counts (lang, entries DESC, key_id, native) WHERE kind = 'series' AND native > 0;
CREATE INDEX posts_scheduled ON posts (status, published_at)
  WHERE status = 'scheduled';
CREATE INDEX listing_home_native
  ON listing (lang, pinned, published_at, post_id) WHERE native = 1;
CREATE INDEX listing_author_native
  ON listing (lang, author_id, published_at, post_id) WHERE native = 1;
CREATE INDEX listing_series_native
  ON listing (lang, series_id, series_position, published_at, post_id)
  WHERE native = 1 AND series_id IS NOT NULL;
CREATE INDEX tag_listing_native
  ON tag_listing (lang, tag_id, published_at, post_id) WHERE native = 1;
CREATE INDEX listing_counts_tag_native
  ON listing_counts (lang, native DESC, key_id) WHERE kind = 'tag' AND native > 0;
CREATE INDEX listing_counts_series_native
  ON listing_counts (lang, native DESC, key_id) WHERE kind = 'series' AND native > 0;
CREATE UNIQUE INDEX media_uploader_sha256 ON media (uploaded_by, sha256, stripped);
CREATE INDEX api_tokens_user ON api_tokens (user_id);
CREATE INDEX media_kind_created ON media (kind, created_at, id);
CREATE INDEX media_uploads_created ON media_uploads (created_at, id);
CREATE INDEX media_uploads_user ON media_uploads (user_id);
CREATE INDEX media_uploads_media ON media_uploads (media_id);
CREATE UNIQUE INDEX packages_one_active
  ON packages (kind, CASE WHEN kind = 'theme' THEN '' ELSE id END) WHERE status = 'active';
CREATE UNIQUE INDEX packages_one_previous
  ON packages (kind, CASE WHEN kind = 'theme' THEN '' ELSE id END) WHERE status = 'previous';
CREATE UNIQUE INDEX packages_one_stopped ON packages (kind, id) WHERE stopped = 1;
CREATE INDEX comments_commenter ON comments (commenter_id) WHERE commenter_id IS NOT NULL;
CREATE INDEX comments_author_user ON comments (author_user_id) WHERE author_user_id IS NOT NULL;
CREATE INDEX comments_reply_to ON comments (reply_to_id) WHERE reply_to_id IS NOT NULL;
CREATE INDEX post_tags_order ON post_tags (post_id, position, tag_id);
CREATE INDEX tags_section ON tags (section_order, id)
  WHERE section_order IS NOT NULL;
CREATE INDEX comments_pending_id ON comments (id) WHERE status = 'pending';
CREATE INDEX comment_subscriptions_unsent ON comment_subscriptions (id)
  WHERE status = 'pending' AND confirm_sent_at IS NULL;
CREATE INDEX comment_subscriptions_pending_age ON comment_subscriptions (created_at)
  WHERE status = 'pending';
CREATE INDEX comment_subscriptions_sent_email
  ON comment_subscriptions (email, confirm_sent_at)
  WHERE confirm_sent_at IS NOT NULL;
CREATE INDEX comment_subscriptions_email ON comment_subscriptions (email);
CREATE INDEX comment_reply_mail_queued ON comment_reply_mail (id) WHERE state = 'queued';
CREATE INDEX comment_reply_mail_sent ON comment_reply_mail (done_at) WHERE state = 'sent';
CREATE INDEX comment_reply_mail_sub ON comment_reply_mail (sub_id, done_at) WHERE state = 'sent';
CREATE INDEX two_step_challenges_expiry ON two_step_challenges (expires_at);
CREATE INDEX two_step_challenges_user ON two_step_challenges (user_id);
CREATE VIEW listing_langs (v) AS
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
CREATE VIEW listing_frozen_tracked (lang) AS
  SELECT s.lang FROM listing_frozen_since s
  WHERE s.lang IN (SELECT lang FROM listing_frozen)
    AND s.since = (SELECT since FROM listing_dirty WHERE grp = 0);
CREATE VIEW listing_thaw_dirty (lang) AS
  SELECT lang FROM listing_frozen_tracked WHERE lang IN (SELECT v FROM listing_langs);
CREATE VIEW listing_thaw_full (lang) AS
  SELECT lang FROM listing_frozen WHERE lang IN (SELECT v FROM listing_langs)
    AND lang NOT IN (SELECT lang FROM listing_frozen_tracked);
CREATE TRIGGER post_tags_count_insert AFTER INSERT ON post_tags BEGIN
  INSERT INTO tag_counts (tag_id, lang, posts)
    SELECT NEW.tag_id, p.lang, 1 FROM posts p
    WHERE p.id = NEW.post_id AND p.status = 'published' AND p.kind = 'post'
    ON CONFLICT (tag_id, lang) DO UPDATE SET posts = posts + 1;
END;
CREATE TRIGGER post_tags_count_delete AFTER DELETE ON post_tags BEGIN
  UPDATE tag_counts SET posts = posts - 1
    WHERE tag_id = OLD.tag_id AND lang = (SELECT p.lang FROM posts p
      WHERE p.id = OLD.post_id AND p.status = 'published' AND p.kind = 'post');
END;
CREATE TRIGGER posts_count_insert AFTER INSERT ON posts
  WHEN NEW.status = 'published' AND NEW.kind = 'post' AND NEW.series_id IS NOT NULL
BEGIN
  INSERT INTO series_counts (series_id, lang, posts) VALUES (NEW.series_id, NEW.lang, 1)
    ON CONFLICT (series_id, lang) DO UPDATE SET posts = posts + 1;
END;
CREATE TRIGGER posts_count_update AFTER UPDATE OF status, kind, lang, series_id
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
CREATE TRIGGER posts_count_delete BEFORE DELETE ON posts
  WHEN OLD.status = 'published' AND OLD.kind = 'post'
BEGIN
  DELETE FROM post_tags WHERE post_id = OLD.id;
  UPDATE series_counts SET posts = posts - 1
    WHERE series_id = OLD.series_id AND lang = OLD.lang;
END;
CREATE TRIGGER listing_row_insert AFTER INSERT ON listing BEGIN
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
CREATE TRIGGER listing_row_delete AFTER DELETE ON listing
  WHEN OLD.lang IN (SELECT v FROM listing_langs)
BEGIN
  DELETE FROM tag_listing WHERE grp = OLD.grp AND lang = OLD.lang;
  UPDATE listing_counts SET entries = entries - 1, native = native - OLD.native
    WHERE (kind = 'home' AND lang = OLD.lang AND key_id = 0)
       OR (kind = 'author' AND lang = OLD.lang AND key_id = OLD.author_id)
       OR (kind = 'series' AND lang = OLD.lang AND key_id = OLD.series_id);
END;
CREATE TRIGGER listing_row_update AFTER UPDATE ON listing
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
CREATE TRIGGER listing_tag_row_insert AFTER INSERT ON tag_listing
  WHEN EXISTS (SELECT 1 FROM listing_counts WHERE kind = 'home' AND lang = NEW.lang AND key_id = 0)
BEGIN
  INSERT INTO listing_counts (kind, lang, key_id, entries, native)
    VALUES ('tag', NEW.lang, NEW.tag_id, 1, NEW.native)
    ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = entries + 1,
      native = native + excluded.native;
END;
CREATE TRIGGER listing_tag_row_delete AFTER DELETE ON tag_listing
  WHEN OLD.lang IN (SELECT v FROM listing_langs)
BEGIN
  UPDATE listing_counts SET entries = entries - 1, native = native - OLD.native
    WHERE kind = 'tag' AND lang = OLD.lang AND key_id = OLD.tag_id;
END;
CREATE TRIGGER listing_tag_row_update AFTER UPDATE OF native ON tag_listing
  WHEN OLD.native <> NEW.native
BEGIN
  UPDATE listing_counts SET native = native + NEW.native - OLD.native
    WHERE kind = 'tag' AND lang = NEW.lang AND key_id = NEW.tag_id;
END;
CREATE TRIGGER listing_tag_insert AFTER INSERT ON post_tags BEGIN
  INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native)
    SELECT l.grp, l.lang, NEW.tag_id, l.published_at, l.post_id, l.native FROM listing l
    WHERE l.grp = (SELECT translation_group FROM posts WHERE id = NEW.post_id)
      AND l.post_id = NEW.post_id AND l.lang IN (SELECT v FROM listing_langs)
    ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at,
      post_id = excluded.post_id, native = excluded.native
    WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id
      OR native IS NOT excluded.native;
END;
CREATE TRIGGER listing_tag_delete AFTER DELETE ON post_tags BEGIN
  DELETE FROM tag_listing WHERE tag_id = OLD.tag_id AND post_id = OLD.post_id
    AND grp = (SELECT translation_group FROM posts WHERE id = OLD.post_id)
    AND lang IN (SELECT v FROM listing_langs);
END;
CREATE TRIGGER listing_tag_gone BEFORE DELETE ON tags BEGIN
  DELETE FROM listing_counts WHERE kind = 'tag' AND key_id = OLD.id
    AND lang IN (SELECT v FROM listing_langs);
  DELETE FROM tag_listing WHERE tag_id = OLD.id
    AND lang IN (SELECT v FROM listing_langs);
END;
CREATE TRIGGER listing_dirty_post_insert AFTER INSERT ON posts
  WHEN NEW.status = 'published' AND NEW.kind = 'post' AND EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) VALUES (NEW.translation_group) ON CONFLICT (grp) DO NOTHING;
END;
CREATE TRIGGER listing_dirty_post_delete AFTER DELETE ON posts
  WHEN OLD.status = 'published' AND OLD.kind = 'post' AND EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) VALUES (OLD.translation_group) ON CONFLICT (grp) DO NOTHING;
END;
CREATE TRIGGER listing_dirty_post_update AFTER UPDATE OF status, kind, lang,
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
CREATE TRIGGER listing_dirty_tag_insert AFTER INSERT ON post_tags
  WHEN EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) SELECT translation_group FROM posts
    WHERE id = NEW.post_id AND status = 'published' AND kind = 'post'
    ON CONFLICT (grp) DO NOTHING;
END;
CREATE TRIGGER listing_dirty_tag_delete AFTER DELETE ON post_tags
  WHEN EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) SELECT translation_group FROM posts
    WHERE id = OLD.post_id AND status = 'published' AND kind = 'post'
    ON CONFLICT (grp) DO NOTHING;
END;
CREATE TRIGGER invites_anonymity AFTER UPDATE OF used_at ON invites
  WHEN NEW.used_at IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  DELETE FROM invites WHERE id = NEW.id;
END;
CREATE TRIGGER passkeys_anonymity_insert AFTER INSERT ON passkeys
  WHEN (NEW.name <> '' OR NEW.last_used_at IS NOT NULL)
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  UPDATE passkeys SET name = '', last_used_at = NULL WHERE id = NEW.id;
END;
CREATE TRIGGER passkeys_anonymity_update AFTER UPDATE OF name, last_used_at ON passkeys
  WHEN (NEW.name <> '' OR NEW.last_used_at IS NOT NULL)
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  UPDATE passkeys SET name = '', last_used_at = NULL WHERE id = NEW.id;
END;
CREATE TRIGGER settings_zone_anonymity_insert BEFORE INSERT ON settings
  WHEN NEW.key = 'site_timezone'
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  SELECT RAISE(ABORT, 'settings.anonymity_on');
END;
CREATE TRIGGER settings_zone_anonymity_update BEFORE UPDATE ON settings
  WHEN NEW.key = 'site_timezone'
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  SELECT RAISE(ABORT, 'settings.anonymity_on');
END;
CREATE TRIGGER listing_post_insert AFTER INSERT ON posts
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
CREATE TRIGGER listing_post_delete AFTER DELETE ON posts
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
CREATE TRIGGER listing_post_update AFTER UPDATE OF status, kind, lang,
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
CREATE TRIGGER listing_langs_insert AFTER INSERT ON settings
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
CREATE TRIGGER listing_langs_update AFTER UPDATE OF key, value_json ON settings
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
CREATE TRIGGER listing_langs_delete AFTER DELETE ON settings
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
CREATE TRIGGER api_tokens_anonymity AFTER UPDATE OF revoked_at ON api_tokens
  WHEN NEW.revoked_at IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true')
BEGIN
  DELETE FROM api_tokens WHERE id = NEW.id;
END;
CREATE TRIGGER due_posts_insert AFTER INSERT ON posts
  WHEN NEW.status = 'scheduled'
BEGIN
  UPDATE site SET next_due_at = (SELECT MIN(published_at) FROM posts WHERE status = 'scheduled')
    WHERE id = 1
      AND next_due_at IS NOT (SELECT MIN(published_at) FROM posts WHERE status = 'scheduled');
END;
CREATE TRIGGER due_posts_update AFTER UPDATE OF status, published_at ON posts
  WHEN (OLD.status = 'scheduled' OR NEW.status = 'scheduled')
    AND (OLD.status IS NOT NEW.status OR OLD.published_at IS NOT NEW.published_at)
BEGIN
  UPDATE site SET next_due_at = (SELECT MIN(published_at) FROM posts WHERE status = 'scheduled')
    WHERE id = 1
      AND next_due_at IS NOT (SELECT MIN(published_at) FROM posts WHERE status = 'scheduled');
END;
CREATE TRIGGER due_posts_delete AFTER DELETE ON posts
  WHEN OLD.status = 'scheduled'
BEGIN
  UPDATE site SET next_due_at = (SELECT MIN(published_at) FROM posts WHERE status = 'scheduled')
    WHERE id = 1
      AND next_due_at IS NOT (SELECT MIN(published_at) FROM posts WHERE status = 'scheduled');
END;
CREATE TRIGGER version_comments_insert AFTER INSERT ON comments
  WHEN (NEW.status = 'approved')
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_comments_delete BEFORE DELETE ON comments
  WHEN (OLD.status = 'approved')
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_extension_options_insert AFTER INSERT ON extension_options
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_extension_options_update AFTER UPDATE OF owner_kind, owner_id, key, value_json
  ON extension_options
  WHEN (OLD.owner_kind IS NOT NEW.owner_kind OR OLD.owner_id IS NOT NEW.owner_id OR OLD.key IS NOT NEW.key OR OLD.value_json IS NOT NEW.value_json)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_extension_options_delete BEFORE DELETE ON extension_options
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_media_update AFTER UPDATE OF r2_key, mime, width, height, alt, variants_json, kind, bytes
  ON media
  WHEN (EXISTS (SELECT 1 FROM post_media pm JOIN posts p ON p.id = pm.post_id WHERE pm.media_id = NEW.id AND p.status = 'published') OR EXISTS (SELECT 1 FROM posts WHERE cover_media_id = NEW.id AND status = 'published') OR EXISTS (SELECT 1 FROM settings WHERE instr(value_json, '/media/' || NEW.id || '/') > 0) OR EXISTS (SELECT 1 FROM extension_options WHERE instr(value_json, '/media/' || NEW.id || '/') > 0))
    AND (OLD.r2_key IS NOT NEW.r2_key OR OLD.mime IS NOT NEW.mime OR OLD.width IS NOT NEW.width OR OLD.height IS NOT NEW.height OR OLD.alt IS NOT NEW.alt OR OLD.variants_json IS NOT NEW.variants_json OR OLD.kind IS NOT NEW.kind OR OLD.bytes IS NOT NEW.bytes)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_media_delete BEFORE DELETE ON media
  WHEN (EXISTS (SELECT 1 FROM post_media pm JOIN posts p ON p.id = pm.post_id WHERE pm.media_id = OLD.id AND p.status = 'published') OR EXISTS (SELECT 1 FROM posts WHERE cover_media_id = OLD.id AND status = 'published') OR EXISTS (SELECT 1 FROM settings WHERE instr(value_json, '/media/' || OLD.id || '/') > 0) OR EXISTS (SELECT 1 FROM extension_options WHERE instr(value_json, '/media/' || OLD.id || '/') > 0))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_plugins_insert AFTER INSERT ON plugins
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_plugins_update AFTER UPDATE OF id, enabled
  ON plugins
  WHEN (OLD.id IS NOT NEW.id OR OLD.enabled IS NOT NEW.enabled)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_plugins_delete BEFORE DELETE ON plugins
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_post_media_insert AFTER INSERT ON post_media
  WHEN (EXISTS (SELECT 1 FROM posts WHERE id = NEW.post_id AND status = 'published'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_post_media_update AFTER UPDATE OF post_id, media_id
  ON post_media
  WHEN (EXISTS (SELECT 1 FROM posts WHERE id = OLD.post_id AND status = 'published') OR EXISTS (SELECT 1 FROM posts WHERE id = NEW.post_id AND status = 'published'))
    AND (OLD.post_id IS NOT NEW.post_id OR OLD.media_id IS NOT NEW.media_id)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_post_media_delete BEFORE DELETE ON post_media
  WHEN (EXISTS (SELECT 1 FROM posts WHERE id = OLD.post_id AND status = 'published'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_post_tags_insert AFTER INSERT ON post_tags
  WHEN (EXISTS (SELECT 1 FROM posts WHERE id = NEW.post_id AND status = 'published'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_post_tags_delete BEFORE DELETE ON post_tags
  WHEN (EXISTS (SELECT 1 FROM posts WHERE id = OLD.post_id AND status = 'published'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_posts_insert AFTER INSERT ON posts
  WHEN (NEW.status = 'published')
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_posts_update AFTER UPDATE OF kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, toc_json, excerpt, word_count, reading_minutes, pinned, comments_enabled, cover_media_id, series_id, series_position
  ON posts
  WHEN (OLD.status = 'published' OR NEW.status = 'published')
    AND (OLD.kind IS NOT NEW.kind OR OLD.translation_group IS NOT NEW.translation_group OR OLD.lang IS NOT NEW.lang OR OLD.slug IS NOT NEW.slug OR OLD.status IS NOT NEW.status OR OLD.published_at IS NOT NEW.published_at OR OLD.author_id IS NOT NEW.author_id OR OLD.title IS NOT NEW.title OR OLD.markdown IS NOT NEW.markdown OR OLD.html IS NOT NEW.html OR OLD.toc_json IS NOT NEW.toc_json OR OLD.excerpt IS NOT NEW.excerpt OR OLD.word_count IS NOT NEW.word_count OR OLD.reading_minutes IS NOT NEW.reading_minutes OR OLD.pinned IS NOT NEW.pinned OR OLD.comments_enabled IS NOT NEW.comments_enabled OR OLD.cover_media_id IS NOT NEW.cover_media_id OR OLD.series_id IS NOT NEW.series_id OR OLD.series_position IS NOT NEW.series_position)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_posts_delete BEFORE DELETE ON posts
  WHEN (OLD.status = 'published')
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_redirect_prefixes_insert AFTER INSERT ON redirect_prefixes
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_redirect_prefixes_update AFTER UPDATE OF from_prefix, to_path
  ON redirect_prefixes
  WHEN (OLD.from_prefix IS NOT NEW.from_prefix OR OLD.to_path IS NOT NEW.to_path)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_redirect_prefixes_delete BEFORE DELETE ON redirect_prefixes
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_redirects_insert AFTER INSERT ON redirects
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_redirects_update AFTER UPDATE OF from_path, to_path
  ON redirects
  WHEN (OLD.from_path IS NOT NEW.from_path OR OLD.to_path IS NOT NEW.to_path)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_redirects_delete BEFORE DELETE ON redirects
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_series_update AFTER UPDATE OF slug, title, description
  ON series
  WHEN (EXISTS (SELECT 1 FROM posts INDEXED BY posts_series WHERE series_id = OLD.id AND status = 'published'))
    AND (OLD.slug IS NOT NEW.slug OR OLD.title IS NOT NEW.title OR OLD.description IS NOT NEW.description)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_series_delete BEFORE DELETE ON series
  WHEN (EXISTS (SELECT 1 FROM posts INDEXED BY posts_series WHERE series_id = OLD.id AND status = 'published'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_site_update AFTER UPDATE OF theme_package, plugin_packages
  ON site
  WHEN (OLD.content_version IS NEW.content_version)
    AND (OLD.theme_package IS NOT NEW.theme_package OR OLD.plugin_packages IS NOT NEW.plugin_packages)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_tags_delete BEFORE DELETE ON tags
  WHEN (EXISTS (SELECT 1 FROM post_tags pt JOIN posts p ON p.id = pt.post_id WHERE pt.tag_id = OLD.id AND p.status = 'published'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_users_update AFTER UPDATE OF slug, display_name, bio
  ON users
  WHEN (OLD.slug IS NOT NEW.slug OR OLD.display_name IS NOT NEW.display_name OR OLD.bio IS NOT NEW.bio)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_comments_update AFTER UPDATE OF post_id, parent_id, author_name, body, body_html, status, author_user_id, reply_to_id, edited_at
  ON comments
  WHEN (OLD.status = 'approved' OR NEW.status = 'approved')
    AND (OLD.post_id IS NOT NEW.post_id OR OLD.parent_id IS NOT NEW.parent_id OR OLD.author_name IS NOT NEW.author_name OR OLD.body IS NOT NEW.body OR OLD.body_html IS NOT NEW.body_html OR OLD.status IS NOT NEW.status OR OLD.author_user_id IS NOT NEW.author_user_id OR OLD.reply_to_id IS NOT NEW.reply_to_id OR OLD.edited_at IS NOT NEW.edited_at)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER post_tags_count_update AFTER UPDATE OF post_id, tag_id
  ON post_tags BEGIN
  UPDATE tag_counts SET posts = posts - 1
    WHERE tag_id = OLD.tag_id AND lang = (SELECT p.lang FROM posts p
      WHERE p.id = OLD.post_id AND p.status = 'published' AND p.kind = 'post');
  INSERT INTO tag_counts (tag_id, lang, posts)
    SELECT NEW.tag_id, p.lang, 1 FROM posts p
    WHERE p.id = NEW.post_id AND p.status = 'published' AND p.kind = 'post'
    ON CONFLICT (tag_id, lang) DO UPDATE SET posts = posts + 1;
END;
CREATE TRIGGER listing_tag_update AFTER UPDATE OF post_id, tag_id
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
CREATE TRIGGER listing_dirty_tag_update AFTER UPDATE OF post_id, tag_id
  ON post_tags
  WHEN EXISTS (SELECT 1 FROM listing_frozen)
BEGIN
  INSERT INTO listing_dirty (grp) SELECT translation_group FROM posts
    WHERE id IN (NEW.post_id, OLD.post_id) AND status = 'published' AND kind = 'post'
    ON CONFLICT (grp) DO NOTHING;
END;
CREATE TRIGGER version_post_tags_update AFTER UPDATE OF post_id, tag_id, position
  ON post_tags
  WHEN (EXISTS (SELECT 1 FROM posts WHERE id = OLD.post_id AND status = 'published') OR EXISTS (SELECT 1 FROM posts WHERE id = NEW.post_id AND status = 'published'))
    AND (OLD.post_id IS NOT NEW.post_id OR OLD.tag_id IS NOT NEW.tag_id OR OLD.position IS NOT NEW.position)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_tags_update AFTER UPDATE OF slug, name, section_order
  ON tags
  WHEN (EXISTS (SELECT 1 FROM post_tags pt JOIN posts p ON p.id = pt.post_id WHERE pt.tag_id = OLD.id AND p.status = 'published'))
    AND (OLD.slug IS NOT NEW.slug OR OLD.name IS NOT NEW.name OR OLD.section_order IS NOT NEW.section_order)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_settings_insert AFTER INSERT ON settings
  WHEN (NEW.key NOT IN ('setup_code_hash', 'setup_code_expires_at', 'last_backup', 'owner_reset_hash', 'owner_reset_user', 'owner_reset_expires_at', 'owner_reset_at', 'owner_reset_keep_tokens', 'device_key', 'limit_key_epoch', 'update_probe', 'weekly_backup', 'site_id'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_settings_update AFTER UPDATE OF key, value_json
  ON settings
  WHEN (NEW.key NOT IN ('setup_code_hash', 'setup_code_expires_at', 'last_backup', 'owner_reset_hash', 'owner_reset_user', 'owner_reset_expires_at', 'owner_reset_at', 'owner_reset_keep_tokens', 'device_key', 'limit_key_epoch', 'update_probe', 'weekly_backup', 'site_id') OR OLD.key NOT IN ('setup_code_hash', 'setup_code_expires_at', 'last_backup', 'owner_reset_hash', 'owner_reset_user', 'owner_reset_expires_at', 'owner_reset_at', 'owner_reset_keep_tokens', 'device_key', 'limit_key_epoch', 'update_probe', 'weekly_backup', 'site_id'))
    AND (OLD.key IS NOT NEW.key OR OLD.value_json IS NOT NEW.value_json)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_settings_delete BEFORE DELETE ON settings
  WHEN (OLD.key NOT IN ('setup_code_hash', 'setup_code_expires_at', 'last_backup', 'owner_reset_hash', 'owner_reset_user', 'owner_reset_expires_at', 'owner_reset_at', 'owner_reset_keep_tokens', 'device_key', 'limit_key_epoch', 'update_probe', 'weekly_backup', 'site_id'))
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER comment_subscriptions_hidden AFTER UPDATE OF status ON comments
  WHEN NEW.status IN ('spam', 'trashed') AND OLD.status IS NOT NEW.status
BEGIN
  DELETE FROM comment_subscriptions WHERE comment_id = NEW.id;
END;
CREATE TRIGGER comment_subscriptions_uncover AFTER DELETE ON comment_subscriptions
  WHEN OLD.status = 'pending' AND OLD.confirm_sent_at IS NOT NULL AND OLD.covered = 0
BEGIN
  UPDATE comment_subscriptions SET confirm_sent_at = NULL, covered = 0
    WHERE email = OLD.email AND status = 'pending' AND confirm_sent_at = OLD.confirm_sent_at;
END;
CREATE TRIGGER comment_reply_mail_insert AFTER INSERT ON comments
  WHEN NEW.status = 'approved' AND NEW.parent_id IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_replies' AND value_json = 'true')
    AND EXISTS (SELECT 1 FROM comment_subscriptions s
      WHERE s.comment_id = COALESCE(NEW.reply_to_id, NEW.parent_id) AND s.status = 'active')
BEGIN
  INSERT OR IGNORE INTO comment_reply_mail (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;
CREATE TRIGGER comment_reply_mail_update AFTER UPDATE OF status ON comments
  WHEN NEW.status = 'approved' AND OLD.status IS NOT 'approved' AND NEW.parent_id IS NOT NULL
    AND EXISTS (SELECT 1 FROM settings WHERE key = 'mail_replies' AND value_json = 'true')
    AND EXISTS (SELECT 1 FROM comment_subscriptions s
      WHERE s.comment_id = COALESCE(NEW.reply_to_id, NEW.parent_id) AND s.status = 'active')
BEGIN
  INSERT OR IGNORE INTO comment_reply_mail (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;
CREATE TRIGGER comment_events_insert AFTER INSERT ON comments
  WHEN NEW.status = 'approved'
    AND EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1
      AND ((',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.approved,%'
        OR (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.replied,%'))
BEGIN
  INSERT OR IGNORE INTO comment_events_seen (comment_id) VALUES (NEW.id);
  INSERT INTO comment_events (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;
CREATE TRIGGER comment_events_update AFTER UPDATE OF status ON comments
  WHEN NEW.status = 'approved' AND OLD.status IS NOT 'approved'
    AND OLD.edit_locked = 0
    AND NOT EXISTS (SELECT 1 FROM comment_events_seen WHERE comment_id = NEW.id)
    AND EXISTS (SELECT 1 FROM webhooks w WHERE w.enabled = 1
      AND ((',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.approved,%'
        OR (',' || replace(w.events, ' ', '') || ',') LIKE '%,comment.replied,%'))
BEGIN
  INSERT OR IGNORE INTO comment_events_seen (comment_id) VALUES (NEW.id);
  INSERT INTO comment_events (comment_id, created_at)
    VALUES (NEW.id, CAST(strftime('%s', 'now') AS INTEGER) * 1000);
END;
CREATE TRIGGER version_plugin_results_insert AFTER INSERT ON plugin_results
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_plugin_results_update AFTER UPDATE OF plugin, key, value_json
  ON plugin_results
  WHEN (OLD.plugin IS NOT NEW.plugin OR OLD.key IS NOT NEW.key OR OLD.value_json IS NOT NEW.value_json)
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER version_plugin_results_delete BEFORE DELETE ON plugin_results
BEGIN
  UPDATE site SET content_version = content_version + 1, version_mark = ((total_changes() + 1) || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'))
    WHERE id = 1 AND version_mark IS NOT (total_changes() || ' ' || strftime('%Y-%m-%d %H:%M:%f', 'now'));
END;
CREATE TRIGGER plugin_pending_on_schedule AFTER UPDATE OF status ON posts
  WHEN OLD.status = 'scheduled' AND NEW.status = 'published' AND NEW.kind = 'post'
    AND OLD.updated_at IS NEW.updated_at
    AND EXISTS (SELECT 1 FROM plugin_dispatch)
BEGIN
  -- `at`: now, in ms (a post published late still waits its full day, plugin_events::pending).
  INSERT OR IGNORE INTO plugin_pending (post_id, at)
    VALUES (NEW.id, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER));
END;
-- sequence "d1_migrations" 51
-- sequence "posts" 11
-- sequence "tags" 15
-- sequence "users" 1
-- rows "d1_migrations" 51
-- rows "site" 1
-- rows "users" 1
-- rows "sessions" 0
-- rows "passkeys" 0
-- rows "invites" 0
-- rows "media" 0
-- rows "series" 0
-- rows "tags" 8
-- rows "posts" 10
-- rows "post_tags" 16
-- rows "post_media" 0
-- rows "revisions" 0
-- rows "redirects" 0
-- rows "settings" 8
-- rows "extension_options" 0
-- rows "plugins" 1
-- rows "webhooks" 0
-- rows "system_log" 0
-- rows "login_failures" 0
-- rows "auth_challenges" 0
-- rows "webhook_deliveries" 0
-- rows "stats_daily" 0
-- rows "upload_usage" 0
-- rows "log_claims" 0
-- rows "tag_counts" 9
-- rows "series_counts" 0
-- rows "rate_counts" 0
-- rows "listing" 11
-- rows "tag_listing" 16
-- rows "listing_counts" 13
-- rows "listing_frozen" 0
-- rows "listing_dirty" 0
-- rows "listing_frozen_since" 0
-- rows "listing_fallbacks" 0
-- rows "media_trash" 0
-- rows "api_tokens" 0
-- rows "media_uploads" 0
-- rows "media_upload_parts" 0
-- rows "packages" 0
-- rows "redirect_prefixes" 0
-- rows "generated_keys" 0
-- rows "package_keys" 0
-- rows "commenters" 0
-- rows "comments" 0
-- rows "mail_state" 0
-- rows "comment_events" 0
-- rows "comment_subscriptions" 0
-- rows "comment_reply_mail" 0
-- rows "comment_events_seen" 0
-- rows "plugin_results" 0
-- rows "plugin_dispatch" 0
-- rows "plugin_dispatch_seen" 0
-- rows "plugin_pending" 0
-- rows "plugin_dispatch_key" 0
-- rows "two_step" 0
-- rows "two_step_recovery" 0
-- rows "two_step_challenges" 0
-- rows "posts_fts" 10
-- end of plumblog dump
