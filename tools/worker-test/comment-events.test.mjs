// Webhook events for comments that became visible (comments phase C7): `comment.approved` for
// each, `comment.replied` besides for a reply. A trigger leaves an outbox row only while a webhook
// listens; the cron queues the deliveries and drops the rows in one batch. Real Worker over HTTP,
// local D1; comments are seeded with SQL and approved with an UPDATE (the trigger is the same for
// every approval route), the cron is fired at a fixed non-daily time.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";
import { contentVersion, r2Row, versionId } from "./r2.mjs";
import { NORMAL, assertWithinBudget, cron, gate, gateRuns, jobRuns } from "./subreq.mjs";

/** A receiver that keeps every body it was sent. */
function recorder() {
  const got = [];
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      got.push(JSON.parse(body));
      res.writeHead(200).end("ok");
    });
  });
  return new Promise((ok) =>
    server.listen(0, "127.0.0.1", () =>
      ok({
        got,
        url: `http://127.0.0.1:${server.address().port}/hook`,
        close: () =>
          new Promise((done) => {
            server.closeAllConnections();
            server.close(done);
          }),
      }),
    ),
  );
}

describe("comment events", () => {
  let w;
  let recv;
  let post;
  let hook;
  let seq = 0;

  const fire = async () => {
    const n = gateRuns(w).length + 1;
    await cron(w, NORMAL);
    return gate(w, n);
  };
  const settle = async () => {
    const y = Number.parseInt(w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v, 10);
    const done = `pages/${await versionId(w)}/.done-v${contentVersion(w)}${Number.isSafeInteger(y) && Date.now() < Date.UTC(y, 11, 29, 12) ? "-y" : ""}`;
    for (let i = 0; i < 5 && !r2Row(w, done); i++) await cron(w, NORMAL);
  };
  /** A pending comment; `parent` makes it a reply to that comment. */
  const comment = (name, body, parent = null) => {
    seq++;
    w.exec(
      `INSERT INTO comments (post_id, parent_id, reply_to_id, author_name, body, body_html, status, created_at) VALUES (${post.id}, ${parent ?? "NULL"}, ${parent ?? "NULL"}, '${name}', '${body.replaceAll("'", "''")}', '<p>x</p>', 'pending', ${Date.now() + seq})`,
    );
    return w.query("SELECT max(id) id FROM comments")[0].id;
  };
  // The statement the Worker's moderation runs (d1.rs set_comment_status): the first approval locks the author's edit right.
  const setStatus = (status, ...ids) =>
    w.exec(`UPDATE comments SET status = '${status}', edit_locked = CASE WHEN status != 'approved' AND '${status}' = 'approved' THEN 1 ELSE edit_locked END WHERE id IN (${ids.join(",")})`);
  const approve = (...ids) => setStatus("approved", ...ids);
  const outbox = () => w.query("SELECT comment_id FROM comment_events ORDER BY id").map((r) => r.comment_id);
  const deliveries = (event) => w.query(`SELECT id FROM webhook_deliveries WHERE event = '${event}'`).length;
  const logged = async (re) => {
    for (let i = 0; i < 50 && !re.test(w.log()); i++) await new Promise((r) => setTimeout(r, 100));
    return re.test(w.log());
  };
  const events = (type) => recv.got.filter((m) => m.type === type);

  before(async () => {
    recv = await recorder();
    w = await startWorker();
    await seedSample(w);
    post = w.query("SELECT id FROM posts WHERE status = 'published' ORDER BY id LIMIT 1")[0];
    await settle();
  });
  after(async () => {
    await w?.stop();
    await recv?.close();
  });

  test("no webhook listens: an approval leaves nothing in the outbox and the gate does not ask for the job", async () => {
    approve(comment("Early", "before any webhook"));
    assert.deepEqual(outbox(), [], "the trigger writes nothing while nobody listens");
    const g = await fire();
    assert.doesNotMatch(g.why, /comments/, "the gate does not wake the events job (the approval itself still bumps the pages)");
  });

  test("a root comment becomes one comment.approved, sent in the same run", async () => {
    const res = await fetch(`${w.url}/__webhooks/create?${new URLSearchParams({ url: recv.url, events: "comment.approved,comment.replied" })}`, { method: "POST" });
    assert.equal(res.status, 200, await res.text());
    hook = w.query("SELECT id FROM webhooks")[0].id;
    await settle();
    const id = comment("Ann <b>B</b>", "Hello <script>alert(1)</script> <b>there</b>");
    assert.deepEqual(outbox(), [], "pending is not an event");
    approve(id);
    assert.deepEqual(outbox(), [id]);
    const g = await fire();
    assert.match(g.why, /comments/);
    assert.equal(events("comment.approved").length, 1);
    assert.equal(events("comment.replied").length, 0, "a root answers nobody");
    const m = events("comment.approved")[0];
    assert.equal(m.data.comment.id, id);
    assert.equal(m.data.comment.author, "Ann B");
    assert.equal(m.data.comment.excerpt, "Hello there");
    assert.match(m.data.comment.url, new RegExp(`#c${id}$`));
    assert.ok(m.data.post.url.startsWith("http"), m.data.post.url);
    assert.equal(m.data.comment.reply_to, undefined);
    assert.doesNotMatch(JSON.stringify(m), /alert\(1\)|email|key_hash|[a-f0-9]{64}/);
    assert.deepEqual(outbox(), [], "the row is gone with its delivery");
    assert.ok(await logged(/job\.run comments\.events comments=1 deliveries=1/));
  });

  test("a reply makes comment.approved and comment.replied, naming the comment it answers", async () => {
    const root = comment("Rita", "A root");
    approve(root);
    await fire();
    const reply = comment("Sam", "Thanks Rita", root);
    approve(reply);
    const approved = events("comment.approved").length;
    await fire();
    assert.equal(events("comment.approved").length, approved + 1);
    const r = events("comment.replied");
    assert.equal(r.length, 1);
    assert.equal(r[0].data.comment.id, reply);
    assert.deepEqual(r[0].data.comment.reply_to, { comment_id: root, author: "Rita" });
  });

  test("a comment trashed before the cron ran announces nothing, and its row is dropped", async () => {
    await settle();
    const before = recv.got.length;
    const id = comment("Gone", "removed quickly");
    approve(id);
    w.exec(`UPDATE comments SET status = 'trashed' WHERE id = ${id}`);
    assert.deepEqual(outbox(), [id]);
    await fire();
    assert.equal(recv.got.length, before);
    assert.deepEqual(outbox(), []);
  });

  test("approved, trashed, approved again is announced once, not twice", async () => {
    await settle();
    const before = recv.got.length;
    const id = comment("Flip", "approve me twice");
    approve(id);
    setStatus("trashed", id);
    setStatus("spam", id);
    approve(id);
    assert.deepEqual(outbox(), [id], "one row for the first approval only");
    await fire();
    assert.equal(recv.got.length, before + 1);
    assert.equal(events("comment.approved").filter((m) => m.data.comment.id === id).length, 1);
  });

  test("a comment stored already approved (a trusted browser) is announced once: trash and approve again adds nothing", async () => {
    await settle();
    seq++;
    w.exec(`INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES (${post.id}, 'Trusted', 'posted straight to the page', '<p>x</p>', 'approved', ${Date.now() + seq})`);
    const id = w.query("SELECT max(id) id FROM comments")[0].id;
    assert.deepEqual(outbox(), [id], "the insert queued it");
    await fire();
    const before = events("comment.approved").length;
    assert.deepEqual(outbox(), []);
    setStatus("trashed", id);
    approve(id);
    assert.deepEqual(outbox(), [], "no second row for the same comment");
    await fire();
    assert.equal(events("comment.approved").length, before, "no second event");
  });

  test("a comment approved before migration 0049 is not announced again on trash and approve (the file's backfill)", async () => {
    await settle();
    seq++;
    w.exec(`INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES (${post.id}, 'Old', 'stored approved long ago', '<p>x</p>', 'approved', ${Date.now() + seq})`);
    const id = w.query("SELECT max(id) id FROM comments")[0].id;
    await fire();
    // The state before the migration: nothing remembered. Then the migration's own text runs again.
    w.exec("DELETE FROM comment_events_seen");
    w.exec(readFileSync(new URL("../../migrations/0049_comment_events_once.sql", import.meta.url), "utf8"));
    assert.deepEqual(w.query(`SELECT comment_id FROM comment_events_seen WHERE comment_id = ${id}`).map((r) => r.comment_id), [id], "backfilled");
    setStatus("trashed", id);
    approve(id);
    assert.deepEqual(outbox(), [], "no extra event");
  });

  test("a burst of 25 approvals is queued ten per run, each once, within the budget", async () => {
    await settle();
    const before = events("comment.approved").length;
    const ids = Array.from({ length: 25 }, (_, i) => comment("Bulk", `burst ${i + 1}`));
    approve(...ids);
    assert.equal(outbox().length, 25);
    await fire();
    assert.equal(outbox().length, 15, "ten taken");
    await fire();
    await fire();
    assert.deepEqual(outbox(), []);
    const seen = events("comment.approved").slice(before).map((m) => m.data.comment.id);
    assert.deepEqual([...seen].sort((a, b) => a - b), ids, "each comment once");
    assertWithinBudget(jobRuns(w, "comments.events"), "comments.events");
  });

  test("a failed enqueue queues nothing and keeps the rows; the next run sends them", async () => {
    await settle();
    const before = recv.got.length;
    const queued = deliveries("comment.approved");
    const id = comment("Late", "while the write fails");
    approve(id);
    w.exec("CREATE TRIGGER fail_events BEFORE INSERT ON webhook_deliveries WHEN NEW.event = 'comment.approved' BEGIN SELECT RAISE(ABORT, 'test: enqueue fails'); END");
    try {
      await fire();
      assert.deepEqual(outbox(), [id], "the row stays");
      assert.equal(deliveries("comment.approved"), queued, "nothing queued");
      assert.equal(recv.got.length, before);
      assert.ok(await logged(/job\.run comments\.events failed/), "the failure is logged");
    } finally {
      w.exec("DROP TRIGGER IF EXISTS fail_events");
    }
    const g = await fire();
    assert.match(g.why, /comments/, "still due: nothing was lost");
    assert.equal(recv.got.length, before + 1);
    assert.deepEqual(outbox(), []);
  });

  test("a webhook that stops listening: rows still in the outbox are dropped without a delivery", async () => {
    await settle();
    const before = recv.got.length;
    const id = comment("Stale", "row left behind");
    approve(id);
    w.exec(`UPDATE webhooks SET events = 'post.published' WHERE id = ${hook}`);
    await fire();
    assert.equal(recv.got.length, before);
    assert.deepEqual(outbox(), []);
    approve(comment("After", "nobody listens now"));
    assert.deepEqual(outbox(), [], "and the trigger writes none");
  });
});
