// Owner notices for comments waiting for review (comments phase C5): a `comment.pending` webhook
// gets one summary per cron run, from the cron only, with the cursor moved in the same batch as
// the queued delivery. Real Worker over HTTP, local D1; comments are seeded with SQL (the form
// itself is comments.test.mjs), the cron is fired at a fixed non-daily time.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";
import { contentVersion, r2Row, versionId } from "./r2.mjs";
import { NORMAL, assertWithinBudget, cron, dueDeliveries, gate, gateRuns, jobRuns } from "./subreq.mjs";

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

describe("comment notices", () => {
  let w;
  let recv;
  let hook;
  let post;
  let n = 0;
  let seq = 0;

  /** Fires one cron run and returns its gate line. */
  async function fire() {
    n = gateRuns(w).length + 1;
    await cron(w, NORMAL);
    return gate(w, n);
  }

  /** Runs the cron until this version's pre-render is marked done, so the gate's other reasons are quiet. */
  async function settle() {
    const y = Number.parseInt(w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v, 10);
    const done = `pages/${await versionId(w)}/.done-v${contentVersion(w)}${Number.isSafeInteger(y) && Date.now() < Date.UTC(y, 11, 29, 12) ? "-y" : ""}`;
    for (let i = 0; i < 5 && !r2Row(w, done); i++) await cron(w, NORMAL);
    n = gateRuns(w).length;
  }

  /** The Worker log arrives a moment after the run: waits for a line, up to five seconds. */
  async function logged(re) {
    for (let i = 0; i < 50 && !re.test(w.log()); i++) await new Promise((r) => setTimeout(r, 100));
    return re.test(w.log());
  }

  const comment = (status, body = "A comment.", name = "Reader") => {
    seq++;
    w.exec(
      `INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES (${post.id}, '${name}', '${body.replaceAll("'", "''")}', '<p>x</p>', '${status}', ${Date.now() + seq})`,
    );
    return w.query("SELECT max(id) id FROM comments")[0].id;
  };
  const cursor = () => w.query(`SELECT comment_cursor c FROM webhooks WHERE id = ${hook}`)[0].c;
  const notices = () => w.query("SELECT id, event, attempts, last_status FROM webhook_deliveries WHERE event = 'comment.pending' ORDER BY id");

  before(async () => {
    recv = await recorder();
    w = await startWorker();
    await seedSample(w);
    post = w.query("SELECT id FROM posts WHERE status = 'published' ORDER BY id LIMIT 1")[0];
    const res = await fetch(`${w.url}/__webhooks/create?${new URLSearchParams({ url: recv.url, events: "comment.pending" })}`, { method: "POST" });
    assert.equal(res.status, 200, await res.text());
    hook = w.query("SELECT id FROM webhooks")[0].id;
    assert.equal(cursor(), 0, "a new webhook has been told of nothing");
    await settle();
  });
  after(async () => {
    await w?.stop();
    await recv?.close();
  });

  test("nothing pending: the run is idle and sends nothing", async () => {
    const g = await fire();
    assert.equal(g.idle, true, JSON.stringify(g));
    assert.equal(recv.got.length, 0);
  });

  test("a pending comment makes one plain-text notice, sent in the same run, and moves the cursor", async () => {
    const id = comment("pending", "Hello <script>alert(1)</script> <b>there</b> &lt;i&gt;", "Ann <b>B</b>");
    const g = await fire();
    assert.match(g.why, /comments/);
    assert.equal(recv.got.length, 1, "one POST");
    const msg = recv.got[0];
    assert.equal(msg.type, "comment.pending");
    assert.equal(msg.data.count, 1);
    assert.equal(msg.data.more, 0);
    assert.equal(msg.data.waiting, 1);
    assert.match(msg.data.review_url, /\/admin\/comments$/);
    assert.deepEqual(Object.keys(msg.data.items[0]), ["author", "comment_id", "excerpt", "post"]);
    assert.equal(msg.data.items[0].comment_id, id);
    assert.equal(msg.data.items[0].author, "Ann B");
    assert.equal(msg.data.items[0].excerpt, "Hello there &lt;i&gt;", "tags and the script gone, the entity left as typed");
    assert.ok(msg.data.items[0].post.url.startsWith("http"), msg.data.items[0].post.url);
    assert.equal(cursor(), id);
    assert.deepEqual(notices().map((r) => [r.attempts, r.last_status]), [[1, 200]]);
    assert.ok(!JSON.stringify(msg).includes("alert(1)"));
  });

  test("the next run, with nothing new, is quiet", async () => {
    await settle();
    const before = recv.got.length;
    const g = await fire();
    assert.doesNotMatch(g.why, /comments/);
    assert.equal(recv.got.length, before);
  });

  test("a burst of 30 is one notice: five by name, the rest counted", async () => {
    const before = recv.got.length;
    const first = comment("pending", "burst 1");
    for (let i = 2; i <= 30; i++) comment("pending", `burst ${i}`);
    await fire();
    assert.equal(recv.got.length, before + 1, "one POST for thirty comments");
    const msg = recv.got.at(-1);
    assert.equal(msg.data.count, 30);
    assert.equal(msg.data.more, 25);
    assert.equal(msg.data.items.length, 5);
    assert.equal(msg.data.items[0].comment_id, first);
    assert.equal(msg.data.waiting, 31, "the earlier one still waits too");
    assert.equal(cursor(), w.query("SELECT max(id) id FROM comments")[0].id);
    assert.equal(notices().length, 2);
  });

  test("approved and spam comments send nothing", async () => {
    await settle();
    const before = recv.got.length;
    comment("approved");
    comment("spam");
    comment("trashed");
    const g = await fire();
    assert.doesNotMatch(g.why, /comments/);
    assert.equal(recv.got.length, before);
  });

  test("a failed enqueue moves no cursor and queues nothing; the next run sends it", async () => {
    await settle();
    const before = { posts: recv.got.length, cursor: cursor(), rows: notices().length };
    const id = comment("pending", "while the write fails");
    w.exec("CREATE TRIGGER fail_notice BEFORE INSERT ON webhook_deliveries WHEN NEW.event = 'comment.pending' BEGIN SELECT RAISE(ABORT, 'test: enqueue fails'); END");
    try {
      await fire();
      assert.equal(cursor(), before.cursor, "the cursor did not move");
      assert.equal(notices().length, before.rows, "no delivery was queued");
      assert.equal(recv.got.length, before.posts, "nothing was sent");
      assert.ok(await logged(/job\.run comments\.notify failed/), "the failure is logged for the next agent");
    } finally {
      w.exec("DROP TRIGGER IF EXISTS fail_notice");
    }
    const g = await fire();
    assert.match(g.why, /comments/, "still due: nothing was lost");
    assert.equal(recv.got.length, before.posts + 1);
    assert.equal(recv.got.at(-1).data.items[0].comment_id, id);
    assert.equal(cursor(), id);
  });

  test("a paused webhook and one that does not listen get nothing, and the gate stays idle", async () => {
    await settle();
    const before = recv.got.length;
    w.exec(`UPDATE webhooks SET enabled = 0 WHERE id = ${hook}`);
    comment("pending", "nobody to tell");
    let g = await fire();
    assert.doesNotMatch(g.why, /comments/, "paused");
    w.exec(`UPDATE webhooks SET enabled = 1, events = 'post.published' WHERE id = ${hook}`);
    g = await fire();
    assert.doesNotMatch(g.why, /comments/, "not subscribed");
    assert.equal(recv.got.length, before);
  });
});

describe("comment notices: where a webhook starts, and what the cron spends", () => {
  let w;
  let recv;
  let post;
  let seq = 0;
  const comment = (status) => {
    seq++;
    w.exec(`INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES (${post.id}, 'R', 'c${seq}', '<p>x</p>', '${status}', ${Date.now() + seq})`);
  };
  const fire = async () => {
    const n = gateRuns(w).length + 1;
    await cron(w, NORMAL);
    return gate(w, n);
  };

  before(async () => {
    recv = await recorder();
    w = await startWorker();
    await seedSample(w);
    post = w.query("SELECT id FROM posts WHERE status = 'published' ORDER BY id LIMIT 1")[0];
    // Let the pre-render finish, so the gate's other reasons are quiet.
    const y = Number.parseInt(w.query("SELECT value_json v FROM settings WHERE key = 'this_year'")[0]?.v, 10);
    const done = `pages/${await versionId(w)}/.done-v${contentVersion(w)}${Number.isSafeInteger(y) && Date.now() < Date.UTC(y, 11, 29, 12) ? "-y" : ""}`;
    for (let i = 0; i < 5 && !r2Row(w, done); i++) await cron(w, NORMAL);
  });
  after(async () => {
    await w?.stop();
    await recv?.close();
  });

  test("a webhook added over 150 old waiting comments announces none of them, then the next new one alone", async () => {
    for (let i = 0; i < 150; i++) comment("pending");
    const res = await fetch(`${w.url}/__webhooks/create?${new URLSearchParams({ url: recv.url, events: "comment.pending" })}`, { method: "POST" });
    assert.equal(res.status, 200, await res.text());
    const hook = w.query("SELECT id, comment_cursor c FROM webhooks")[0];
    assert.equal(hook.c, w.query("SELECT max(id) m FROM comments WHERE status = 'pending'")[0].m, "starts at the newest waiting comment");
    const g = await fire();
    assert.doesNotMatch(g.why, /comments/, "nothing to announce");
    assert.equal(recv.got.length, 0);
    comment("pending");
    const g2 = await fire();
    assert.match(g2.why, /comments/);
    assert.equal(recv.got.length, 1);
    assert.equal(recv.got[0].data.count, 1);
    assert.equal(recv.got[0].data.items.length, 1);
    assert.equal(recv.got[0].data.waiting, 151);
  });

  test("a run with deliveries due but nothing to announce spends no call on the notice job; one with a comment does", async () => {
    const hook = w.query("SELECT id FROM webhooks")[0].id;
    const spent = () => (w.log().match(/job\.subrequests comments\.notify/g) ?? []).length;
    const before = spent();
    dueDeliveries(w, hook, 2);
    const g = await fire();
    assert.match(g.why, /deliveries/);
    assert.doesNotMatch(g.why, /comments/);
    assert.equal(spent(), before, "skipped: no read, no share of the 50");
    comment("pending");
    const g2 = await fire();
    assert.match(g2.why, /comments/);
    assert.equal(spent(), before + 1, "the notice job ran");
    assertWithinBudget(jobRuns(w, "comments.notify"), "comments.notify");
  });
});
