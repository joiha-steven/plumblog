// A cron job that fails is visible to the owner: the run writes a `job.run` system-log row with
// an error code (the admin turns the code into a plain message), the other jobs of the same run
// still run, and once the cause is fixed the next run publishes what the failed one left due.
import assert from "node:assert/strict";
import { after, before, test } from "node:test";

import { startWorker } from "./harness.mjs";
import { DAILY, cron } from "./subreq.mjs";

const DAY = 86_400_000;
let w;

before(async () => {
  w = await startWorker();
});
after(async () => {
  await w?.stop();
});

const jobRows = () => w.query("SELECT kind, error_code, detail, request_id FROM system_log WHERE kind = 'job.run' AND detail LIKE 'posts.publish_due%'");

test("a failing publish job is logged with its code, the rest of the run goes on, the next run retries", async () => {
  const now = Date.now();
  w.exec(
    `INSERT INTO users (id, login, slug, display_name, bio, role, password_hash, disabled_at, created_at, updated_at) VALUES (1, 'olga', 'olga', 'Olga', '', 'owner', NULL, NULL, ${now}, ${now});
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES
       (1, 'post', 1, 'en', 'stuck', 'scheduled', ${now - 3_600_000}, 1, 'Stuck', 'x', '<p>x</p>', ${now}, ${now});
     INSERT INTO system_log (at_ms, request_id, kind, detail) VALUES (${now - 120 * DAY}, 'seed-old', 'system.deploy', 'older than 90 days');`,
  );
  // publish_job lists webhooks before it publishes: without the table every run fails there.
  w.exec("ALTER TABLE webhooks RENAME TO webhooks_off");
  try {
    await cron(w, DAILY);
  } finally {
    w.exec("ALTER TABLE webhooks_off RENAME TO webhooks");
  }
  assert.equal(w.query("SELECT status FROM posts WHERE id = 1")[0].status, "scheduled", "the failed job published nothing");
  const failed = jobRows();
  assert.equal(failed.length, 1, JSON.stringify(failed));
  assert.match(failed[0].error_code ?? "", /^[a-z_]+(\.[a-z_]+)*$/, "an error code the admin has a message for");
  assert.match(failed[0].request_id, /^job-[0-9a-f]+$/, "the id that finds the Worker log line");
  // Another job of the same run still ran: the daily retention deleted the old row.
  assert.deepEqual(w.query("SELECT id FROM system_log WHERE request_id = 'seed-old'"), [], "a failing job did not stop the others");

  // Fixed: the next run publishes the post and logs success next to the failure.
  await cron(w, DAILY + 600_000);
  assert.equal(w.query("SELECT status FROM posts WHERE id = 1")[0].status, "published", "retried and published");
  const rows = jobRows();
  assert.equal(rows.length, 2);
  assert.equal(rows[1].error_code, null);
  assert.match(rows[1].detail, /published\t1/);
});
