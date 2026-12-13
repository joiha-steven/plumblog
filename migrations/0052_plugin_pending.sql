-- Server plugins: scheduled posts' `post.published`, and a cron wake key that ordinary content
-- writes leave alone (docs/architecture/plugin-server.md). Additive: two new tables and one
-- trigger; no backfill.
--
-- `plugin_pending`: posts the cron (or a reader request, pages::due) published on schedule, whose
-- `post.published` the plugin step has not sent yet. The cron sends them oldest first inside its
-- per-run cap and deletes each one sent, so a post over the cap goes next run, never lost (one
-- still unsent after a day, the plugin Worker down all along, is dropped). A post
-- published by hand gets its event from the save itself and is never queued here.
CREATE TABLE IF NOT EXISTS plugin_pending (
  post_id INTEGER PRIMARY KEY,
  at INTEGER NOT NULL
);

-- Queues a scheduled post as it goes live. Only the schedule's publish (webhooks::publish_job's
-- one-column UPDATE) leaves `updated_at` as it was; every save sets it, so a save never queues.
-- Only while some server part has a dispatch row (switched on, with a plugin Worker bound): a
-- blog without server parts writes nothing here.
CREATE TRIGGER IF NOT EXISTS plugin_pending_on_schedule AFTER UPDATE OF status ON posts
  WHEN OLD.status = 'scheduled' AND NEW.status = 'published' AND NEW.kind = 'post'
    AND OLD.updated_at IS NEW.updated_at
    AND EXISTS (SELECT 1 FROM plugin_dispatch)
BEGIN
  -- `at`: now, in ms (a post published late still waits its full day, plugin_events::pending).
  INSERT OR IGNORE INTO plugin_pending (post_id, at)
    VALUES (NEW.id, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER));
END;

-- `plugin_dispatch_key`: the plugin set the plugin events last planned for, as
-- `<site.plugin_packages>|<id>:<enabled>,...` over `plugins` in id order. The cron gate
-- (entry.mjs `due`) builds the same text and wakes the wasm only when it differs, so a post save
-- (which moves `site.content_version`) never wakes it. Replaces `plugin_dispatch_seen` (0050),
-- which this Worker no longer reads; an older Worker still writes it harmlessly.
CREATE TABLE IF NOT EXISTS plugin_dispatch_key (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  plugins TEXT NOT NULL
);
