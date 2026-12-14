-- plumblog database dump, format 1
-- source: weekly-backup plugin
-- Read page by page across cron runs while the site ran, so not one instant.
PRAGMA defer_foreign_keys = true;
CREATE TABLE "d1_migrations"(
		id         INTEGER PRIMARY KEY AUTOINCREMENT,
		name       TEXT UNIQUE,
		applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL
);
CREATE TABLE site (
  id              INTEGER PRIMARY KEY CHECK (id = 1),
  content_version INTEGER NOT NULL DEFAULT 1
, theme_package TEXT, plugin_packages TEXT, version_mark TEXT, next_due_at INTEGER);
CREATE TABLE users (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  login         TEXT    NOT NULL COLLATE NOCASE UNIQUE, -- sign-in name; lookup by login uses this unique index
  slug          TEXT    NOT NULL UNIQUE,                -- author page URL; lookup by slug uses this unique index
  display_name  TEXT    NOT NULL,
  bio           TEXT    NOT NULL DEFAULT '',
  role          TEXT    NOT NULL CHECK (role IN ('owner', 'writer')),
  password_hash TEXT,                                   -- NULL for passkey-only accounts; format owned by crates/auth
  disabled_at   INTEGER,                                -- NULL = active; disabled users keep their posts
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL
);
CREATE TABLE sessions (
  id         INTEGER PRIMARY KEY,
  token_hash TEXT    NOT NULL UNIQUE,                   -- every authenticated request: lookup by hash
  user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);
CREATE TABLE passkeys (
  id            INTEGER PRIMARY KEY,
  user_id       INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  credential_id TEXT    NOT NULL UNIQUE,                -- sign-in: lookup by credential id (base64url)
  public_key    TEXT    NOT NULL,                       -- COSE key, base64url
  sign_count    INTEGER NOT NULL DEFAULT 0,
  name          TEXT    NOT NULL DEFAULT '',
  created_at    INTEGER NOT NULL,
  last_used_at  INTEGER
);
CREATE TABLE invites (
  id         INTEGER PRIMARY KEY,
  code_hash  TEXT    NOT NULL UNIQUE,                   -- accepting an invite: lookup by hash
  role       TEXT    NOT NULL CHECK (role IN ('owner', 'writer')),
  created_by INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  used_at    INTEGER,
  used_by    INTEGER REFERENCES users (id) ON DELETE SET NULL
);
CREATE TABLE media (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  r2_key        TEXT    NOT NULL UNIQUE,                -- the original; also guards against double inserts
  mime          TEXT    NOT NULL,
  bytes         INTEGER NOT NULL CHECK (bytes >= 0),
  width         INTEGER NOT NULL CHECK (width > 0),
  height        INTEGER NOT NULL CHECK (height > 0),
  alt           TEXT    NOT NULL DEFAULT '',            -- '' = missing description (media filter)
  variants_json TEXT    NOT NULL DEFAULT '[]',          -- encoded sizes: [{key, width, height, bytes, mime}]
  uploaded_by   INTEGER REFERENCES users (id) ON DELETE SET NULL,
  created_at    INTEGER NOT NULL
, sha256 TEXT, clean_run TEXT, stripped INTEGER NOT NULL DEFAULT 0, kind TEXT NOT NULL DEFAULT 'picture' CHECK (kind IN ('picture', 'file', 'video')));
CREATE TABLE series (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  slug        TEXT    NOT NULL UNIQUE,                  -- series page: lookup by slug
  title       TEXT    NOT NULL,
  description TEXT    NOT NULL DEFAULT ''
);
CREATE TABLE tags (
  id   INTEGER PRIMARY KEY AUTOINCREMENT,
  slug TEXT    NOT NULL UNIQUE,                         -- tag page: lookup by slug
  name TEXT    NOT NULL
, sort_key TEXT NOT NULL DEFAULT '', section_order INTEGER);
CREATE TABLE posts (
  id                INTEGER PRIMARY KEY AUTOINCREMENT,
  kind              TEXT    NOT NULL CHECK (kind IN ('post', 'page')),
  translation_group INTEGER NOT NULL,                   -- id of the first post in the group
  lang              TEXT    NOT NULL,
  slug              TEXT    NOT NULL,
  status            TEXT    NOT NULL CHECK (status IN ('draft', 'scheduled', 'published', 'trashed')),
  trashed_from      TEXT    CHECK (trashed_from IN ('draft', 'scheduled', 'published')), -- restore target
  published_at      INTEGER,                            -- set for scheduled and published
  author_id         INTEGER NOT NULL REFERENCES users (id) ON DELETE RESTRICT, -- reassign posts before deleting a user
  title             TEXT    NOT NULL,
  markdown          TEXT    NOT NULL,
  html              TEXT    NOT NULL,                   -- rendered on save; reading never parses Markdown
  toc_json          TEXT    NOT NULL DEFAULT '[]',
  excerpt           TEXT    NOT NULL DEFAULT '',        -- author-written; '' = cut from text by the theme
  word_count        INTEGER NOT NULL DEFAULT 0,
  reading_minutes   INTEGER NOT NULL DEFAULT 0,
  pinned            INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
  comments_enabled  INTEGER NOT NULL DEFAULT 1 CHECK (comments_enabled IN (0, 1)),
  cover_media_id    INTEGER REFERENCES media (id) ON DELETE RESTRICT, -- media in use cannot be deleted
  series_id         INTEGER REFERENCES series (id) ON DELETE SET NULL,
  series_position   INTEGER,
  created_at        INTEGER NOT NULL,
  updated_at        INTEGER NOT NULL,
  version           INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1), client_id TEXT, excerpt_auto INTEGER, word_goal INTEGER, -- optimistic lock: every save must name the version it edited
  CHECK ((status = 'trashed') = (trashed_from IS NOT NULL)),
  CHECK (status NOT IN ('scheduled', 'published') OR published_at IS NOT NULL)
);
CREATE TABLE post_tags (
  post_id INTEGER NOT NULL REFERENCES posts (id) ON DELETE CASCADE,
  tag_id  INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE, position INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (post_id, tag_id)                         -- tags of a post
) WITHOUT ROWID;
CREATE TABLE post_media (
  post_id  INTEGER NOT NULL REFERENCES posts (id) ON DELETE CASCADE,
  media_id INTEGER NOT NULL REFERENCES media (id) ON DELETE RESTRICT,
  PRIMARY KEY (post_id, media_id)                       -- media of a post (replaced on save)
) WITHOUT ROWID;
CREATE TABLE revisions (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  post_id    INTEGER NOT NULL REFERENCES posts (id) ON DELETE CASCADE,
  author_id  INTEGER REFERENCES users (id) ON DELETE SET NULL,
  title      TEXT    NOT NULL,
  markdown   TEXT    NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE redirects (
  from_path  TEXT    PRIMARY KEY,                       -- before a 404: lookup by path
  to_path    TEXT    NOT NULL,
  created_at INTEGER NOT NULL,
  CHECK (from_path <> to_path)
) WITHOUT ROWID;
CREATE TABLE settings (
  key        TEXT    PRIMARY KEY,                       -- every page: read all settings in one query
  value_json TEXT    NOT NULL,
  updated_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE extension_options (
  owner_kind TEXT    NOT NULL CHECK (owner_kind IN ('theme', 'plugin')),
  owner_id   TEXT    NOT NULL,                          -- theme or plugin id
  key        TEXT    NOT NULL,
  value_json TEXT    NOT NULL,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (owner_kind, owner_id, key)               -- render: all options of one theme or plugin
) WITHOUT ROWID;
CREATE TABLE plugins (
  id              TEXT    PRIMARY KEY,
  enabled         INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
  disabled_reason TEXT,                                 -- NULL unless disabled automatically
  updated_at      INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE webhooks (
  id          INTEGER PRIMARY KEY,
  url         TEXT    NOT NULL,
  events      TEXT    NOT NULL,                         -- comma-separated event codes
  secret      TEXT    NOT NULL,                         -- HMAC signing key; readable by design (see header)
  enabled     INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  created_at  INTEGER NOT NULL
, comment_cursor INTEGER NOT NULL DEFAULT 0);
CREATE TABLE system_log (
  id         INTEGER PRIMARY KEY AUTOINCREMENT, -- monotonic, so the timeline cursor never revisits an id
  at_ms      INTEGER NOT NULL,
  request_id TEXT    NOT NULL,
  kind       TEXT    NOT NULL,                          -- syslog::EventKind code
  actor_id   INTEGER REFERENCES users (id) ON DELETE SET NULL,
  error_code TEXT,                                      -- model::ErrorCode code
  detail     TEXT    NOT NULL DEFAULT ''
);
CREATE TABLE login_failures (
  key_hash     TEXT    PRIMARY KEY,                     -- every sign-in: read the keys of this attempt
  count        INTEGER NOT NULL CHECK (count >= 1),
  window_start INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE auth_challenges (
  challenge_hash TEXT    PRIMARY KEY,                   -- passkey ceremony: take the challenge by hash
  purpose        TEXT    NOT NULL CHECK (purpose IN ('register', 'login')),
  user_id        INTEGER REFERENCES users (id) ON DELETE CASCADE, -- NULL for a login challenge
  expires_at     INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE webhook_deliveries (
  id            INTEGER PRIMARY KEY,
  webhook_id    INTEGER NOT NULL REFERENCES webhooks (id) ON DELETE CASCADE,
  msg_id        TEXT    NOT NULL,                         -- `webhook-id` header; the same on every retry
  event         TEXT    NOT NULL,                         -- webhook event code (post.published...)
  payload       TEXT    NOT NULL,                         -- exact JSON body, so retries sign identical bytes
  attempts      INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  next_at_ms    INTEGER,                                  -- NULL = finished (delivered or given up)
  last_status   INTEGER,                                  -- HTTP status of the last attempt, NULL if none came back
  last_error    TEXT,                                     -- failure reason code of the last attempt, NULL on success
  created_at_ms INTEGER NOT NULL
);
CREATE TABLE stats_daily (
  day TEXT NOT NULL,
  kind TEXT NOT NULL,
  key TEXT NOT NULL,
  visitors INTEGER NOT NULL DEFAULT 0,
  views INTEGER NOT NULL DEFAULT 0,
  depth_views INTEGER NOT NULL DEFAULT 0,
  reached_25 INTEGER NOT NULL DEFAULT 0,
  reached_50 INTEGER NOT NULL DEFAULT 0,
  reached_75 INTEGER NOT NULL DEFAULT 0,
  reached_100 INTEGER NOT NULL DEFAULT 0,
  engaged_ms_median INTEGER,
  PRIMARY KEY (day, kind, key)
) WITHOUT ROWID;
CREATE TABLE upload_usage (
  day INTEGER PRIMARY KEY,
  bytes INTEGER NOT NULL CHECK (bytes >= 0)
);
CREATE TABLE log_claims (
  key TEXT NOT NULL,
  minute INTEGER NOT NULL,
  PRIMARY KEY (key, minute)
) WITHOUT ROWID;
CREATE TABLE tag_counts (
  tag_id INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
  lang   TEXT NOT NULL,
  posts  INTEGER NOT NULL,
  PRIMARY KEY (tag_id, lang)
) WITHOUT ROWID;
CREATE TABLE series_counts (
  series_id INTEGER NOT NULL REFERENCES series (id) ON DELETE CASCADE,
  lang      TEXT NOT NULL,
  posts     INTEGER NOT NULL,
  PRIMARY KEY (series_id, lang)
) WITHOUT ROWID;
CREATE TABLE rate_counts (
  key TEXT PRIMARY KEY,
  minute INTEGER NOT NULL,
  n INTEGER NOT NULL CHECK (n >= 1),
  day INTEGER NOT NULL,
  day_rows INTEGER NOT NULL CHECK (day_rows >= 0)
) WITHOUT ROWID;
CREATE TABLE listing (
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
CREATE TABLE tag_listing (
  grp          INTEGER NOT NULL,
  lang         TEXT NOT NULL,
  tag_id       INTEGER NOT NULL,
  published_at INTEGER NOT NULL,
  post_id      INTEGER NOT NULL,
  native       INTEGER NOT NULL,
  PRIMARY KEY (grp, lang, tag_id)
) WITHOUT ROWID;
CREATE TABLE listing_counts (
  kind    TEXT NOT NULL CHECK (kind IN ('home', 'author', 'series', 'tag')),
  lang    TEXT NOT NULL,
  key_id  INTEGER NOT NULL,
  entries INTEGER NOT NULL,
  native  INTEGER NOT NULL,
  PRIMARY KEY (kind, lang, key_id)
) WITHOUT ROWID;
CREATE TABLE listing_frozen (lang TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE listing_dirty (grp INTEGER PRIMARY KEY, since INTEGER);
CREATE TABLE listing_frozen_since (lang TEXT PRIMARY KEY, since INTEGER NOT NULL)
  WITHOUT ROWID;
CREATE TABLE listing_fallbacks (lang TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE media_trash (
  key      TEXT    PRIMARY KEY,                         -- R2 key to delete
  media_id INTEGER NOT NULL,                            -- the item it belonged to (no FK: kept if the item goes)
  at       INTEGER NOT NULL                             -- ms, when the commit recorded it
) WITHOUT ROWID;
CREATE TABLE "api_tokens" (
  id         INTEGER PRIMARY KEY,
  user_id    INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  name       TEXT    NOT NULL,
  token_hash TEXT    NOT NULL UNIQUE,                   -- every API call: lookup by hash
  scope      TEXT    NOT NULL CHECK (scope IN ('read', 'writer', 'owner', 'media_clean')),
  created_at INTEGER NOT NULL,
  expires_at INTEGER,                                   -- NULL = no expiry
  revoked_at INTEGER                                    -- NULL = active; kept for the audit trail
);
CREATE TABLE media_uploads (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  user_id      INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  r2_key       TEXT    NOT NULL UNIQUE,
  r2_upload_id TEXT    NOT NULL,
  mime         TEXT    NOT NULL,                   -- declared, checked against the bytes on completion
  stored_mime  TEXT    NOT NULL,                   -- application/octet-stream for a picture
  name         TEXT    NOT NULL,
  alt          TEXT    NOT NULL DEFAULT '',
  bytes        INTEGER NOT NULL CHECK (bytes > 0),
  part_bytes   INTEGER NOT NULL CHECK (part_bytes > 0),
  parts        INTEGER NOT NULL CHECK (parts = (bytes + part_bytes - 1) / part_bytes),
  day          INTEGER NOT NULL,
  created_at   INTEGER NOT NULL,
  scrubbed     INTEGER NOT NULL DEFAULT 0 CHECK (scrubbed IN (0, 1)), -- the browser removed location (pictures)
  media_id     INTEGER REFERENCES media (id) ON DELETE CASCADE
);
CREATE TABLE media_upload_parts (
  upload_id INTEGER NOT NULL REFERENCES media_uploads (id) ON DELETE CASCADE,
  n         INTEGER NOT NULL CHECK (n >= 1),
  etag      TEXT    NOT NULL,
  bytes     INTEGER NOT NULL CHECK (bytes >= 0),
  PRIMARY KEY (upload_id, n)
) WITHOUT ROWID;
CREATE TABLE packages (
  kind         TEXT    NOT NULL CHECK (kind IN ('theme', 'plugin')),
  id           TEXT    NOT NULL,           -- `<author>/<name>`
  version      TEXT    NOT NULL,           -- semver
  hash         TEXT    NOT NULL,           -- SHA-256 hex of the document's content
  status       TEXT    NOT NULL CHECK (status IN ('active', 'previous', 'installed')),
  installed_at INTEGER NOT NULL, signed INTEGER NOT NULL DEFAULT 0 CHECK (signed IN (0, 1)), stopped INTEGER NOT NULL DEFAULT 0 CHECK (stopped IN (0, 1)),
  PRIMARY KEY (kind, id, version)
);
CREATE TABLE redirect_prefixes (
  from_prefix TEXT    PRIMARY KEY CHECK (from_prefix LIKE '/%/'),
  to_path     TEXT    NOT NULL,
  created_at  INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE generated_keys (
  name       TEXT    PRIMARY KEY CHECK (name IN ('WEBHOOK_KEY', 'LIMIT_KEY')),
  value      TEXT    NOT NULL CHECK (length(value) > 0),
  created_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE package_keys (
  kind       TEXT    NOT NULL CHECK (kind IN ('theme', 'plugin')),
  id         TEXT    NOT NULL,           -- `<author>/<name>`
  key_id     TEXT    NOT NULL,           -- 16 hex digits
  public_key TEXT    NOT NULL,           -- 64 lowercase hex
  pinned_at  INTEGER NOT NULL,
  PRIMARY KEY (kind, id)
);
CREATE TABLE commenters (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  key_hash   TEXT    NOT NULL UNIQUE,
  name       TEXT    NOT NULL,
  status     TEXT    NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'trusted', 'blocked')),
  created_at INTEGER NOT NULL
);
CREATE TABLE comments (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  post_id     INTEGER NOT NULL REFERENCES posts (id) ON DELETE CASCADE,
  parent_id   INTEGER REFERENCES comments (id) ON DELETE CASCADE,
  author_name TEXT    NOT NULL,
  body        TEXT    NOT NULL,
  status      TEXT    NOT NULL CHECK (status IN ('pending', 'approved', 'spam', 'trashed')),
  created_at  INTEGER NOT NULL
, body_html TEXT, commenter_id INTEGER REFERENCES commenters (id) ON DELETE SET NULL, author_user_id INTEGER REFERENCES users (id) ON DELETE SET NULL, reply_to_id INTEGER REFERENCES comments (id) ON DELETE SET NULL, edited_at INTEGER, edit_locked INTEGER NOT NULL DEFAULT 0);
CREATE TABLE mail_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  comment_cursor INTEGER NOT NULL DEFAULT 0,
  next_at_ms INTEGER NOT NULL DEFAULT 0,
  last_sent_ms INTEGER NOT NULL DEFAULT 0,
  failures INTEGER NOT NULL DEFAULT 0,
  last_error TEXT
);
CREATE TABLE comment_events (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  comment_id INTEGER NOT NULL,
  created_at INTEGER NOT NULL
);
CREATE TABLE comment_subscriptions (
  id              INTEGER PRIMARY KEY,
  comment_id      INTEGER NOT NULL UNIQUE REFERENCES comments(id) ON DELETE CASCADE,
  email           TEXT NOT NULL,
  status          TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'active')),
  confirm_sent_at INTEGER,
  covered         INTEGER NOT NULL DEFAULT 0,
  created_at      INTEGER NOT NULL
);
CREATE TABLE comment_reply_mail (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  comment_id INTEGER NOT NULL UNIQUE REFERENCES comments(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  state      TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'sent', 'skipped', 'failed')),
  attempts   INTEGER NOT NULL DEFAULT 0,
  sub_id     INTEGER,
  done_at    INTEGER
);
CREATE TABLE comment_events_seen (
  comment_id INTEGER PRIMARY KEY REFERENCES comments(id) ON DELETE CASCADE
);
CREATE TABLE plugin_results (
  plugin TEXT NOT NULL,
  key TEXT NOT NULL,
  value_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL,
  PRIMARY KEY (plugin, key)
) WITHOUT ROWID;
CREATE TABLE plugin_dispatch (
  plugin TEXT PRIMARY KEY,
  hourly_at INTEGER NOT NULL DEFAULT 0,
  daily_at INTEGER NOT NULL DEFAULT 0,
  install_failures INTEGER NOT NULL DEFAULT 0,
  install_next_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE plugin_dispatch_seen (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  content_version INTEGER NOT NULL
);
CREATE TABLE plugin_pending (
  post_id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL
);
CREATE TABLE plugin_dispatch_key (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  plugins TEXT NOT NULL
);
CREATE TABLE two_step (
  user_id       INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
  secret_sealed TEXT    NOT NULL,
  enabled_at    INTEGER,
  last_step     INTEGER NOT NULL DEFAULT 0,
  created_at    INTEGER NOT NULL
);
CREATE TABLE two_step_recovery (
  user_id   INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  code_hash TEXT    NOT NULL,
  PRIMARY KEY (user_id, code_hash)
) WITHOUT ROWID;
CREATE TABLE two_step_challenges (
  challenge_hash TEXT    PRIMARY KEY,
  user_id        INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  proof          TEXT    NOT NULL,
  tries          INTEGER NOT NULL DEFAULT 0,
  expires_at     INTEGER NOT NULL
) WITHOUT ROWID;
CREATE VIRTUAL TABLE posts_fts USING fts5 (
  title,
  body,
  tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO "d1_migrations" ("id", "name", "applied_at") VALUES
(1,'0001_init.sql','2026-12-14 11:06:48'),
(2,'0002_auth.sql','2026-12-14 11:06:48'),
(3,'0003_webhook_deliveries.sql','2026-12-14 11:06:48'),
(4,'0004_comment_html.sql','2026-12-14 11:06:48'),
(5,'0005_token_read_scope.sql','2026-12-14 11:06:48'),
(6,'0006_reader_indexes.sql','2026-12-14 11:06:49'),
(7,'0007_media_sha256.sql','2026-12-14 11:06:49'),
(8,'0008_post_client_id.sql','2026-12-14 11:06:49'),
(9,'0009_theme_spring.sql','2026-12-14 11:06:49'),
(10,'0012_posts_author_listing.sql','2026-12-14 11:06:49'),
(11,'0013_stats.sql','2026-12-14 11:06:49'),
(12,'0014_rate_limits.sql','2026-12-14 11:06:49'),
(13,'0015_tag_sort_key.sql','2026-12-14 11:06:50'),
(14,'0016_taxon_counts.sql','2026-12-14 11:06:50'),
(15,'0017_post_excerpt_auto.sql','2026-12-14 11:06:50'),
(16,'0018_rate_counts.sql','2026-12-14 11:06:50'),
(17,'0019_listing.sql','2026-12-14 11:06:50'),
(18,'0020_spring_width_px.sql','2026-12-14 11:06:50'),
(19,'0021_multilang.sql','2026-12-14 11:06:51'),
(20,'0022_multilang_dirty.sql','2026-12-14 11:06:51'),
(21,'0023_post_word_goal.sql','2026-12-14 11:06:51'),
(22,'0024_posts_scheduled.sql','2026-12-14 11:06:51'),
(23,'0025_listing_native.sql','2026-12-14 11:06:51'),
(24,'0026_login_failures_unkeyed.sql','2026-12-14 11:06:51'),
(25,'0027_anonymity.sql','2026-12-14 11:06:52'),
(26,'0028_listing_no_fallback.sql','2026-12-14 11:06:52'),
(27,'0029_media_trash.sql','2026-12-14 11:06:52'),
(28,'0030_token_media_clean_scope.sql','2026-12-14 11:06:52'),
(29,'0031_media_kind.sql','2026-12-14 11:06:52'),
(30,'0032_media_uploads.sql','2026-12-14 11:06:52'),
(31,'0033_packages.sql','2026-12-14 11:06:53'),
(32,'0034_redirect_prefixes.sql','2026-12-14 11:06:53'),
(33,'0035_generated_keys.sql','2026-12-14 11:06:53'),
(34,'0036_package_keys.sql','2026-12-14 11:06:53'),
(35,'0037_plugin_packages.sql','2026-12-14 11:06:53'),
(36,'0038_package_slots.sql','2026-12-14 11:06:53'),
(37,'0039_version_triggers.sql','2026-12-14 11:06:54'),
(38,'0040_package_stopped.sql','2026-12-14 11:06:54'),
(39,'0041_commenters.sql','2026-12-14 11:06:54'),
(40,'0042_tag_order.sql','2026-12-14 11:06:54'),
(41,'0043_comment_notices.sql','2026-12-14 11:06:54'),
(42,'0044_weekly_backup_state.sql','2026-12-14 11:06:54'),
(43,'0045_mail_state.sql','2026-12-14 11:06:55'),
(44,'0046_comment_events.sql','2026-12-14 11:06:55'),
(45,'0047_comment_subscriptions.sql','2026-12-14 11:06:55'),
(46,'0048_comment_reply_mail.sql','2026-12-14 11:06:55'),
(47,'0049_comment_events_once.sql','2026-12-14 11:06:55'),
(48,'0050_plugin_server.sql','2026-12-14 11:06:55'),
(49,'0051_embeds_on.sql','2026-12-14 11:06:56'),
(50,'0052_plugin_pending.sql','2026-12-14 11:06:56'),
(51,'0053_two_step.sql','2026-12-14 11:06:56');
