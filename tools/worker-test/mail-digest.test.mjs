// The owner's comment digest by email (comments phase C6): off by default; once on, one plain-text
// mail per cron run at most one an hour, from the cron only, with the cursor and backoff in
// `mail_state`. Real Worker over HTTP, local D1. The mail service is a local receiver: test builds
// post the message there (PLUMBLOG_TEST_MAIL_URL) instead of calling the Cloudflare Email binding,
// so the real binding call is NOT covered here (docs/architecture/mail.md says how it is set up).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { createServer } from "node:http";
import { after, before, describe, test } from "node:test";

import { seedSample, startWorker } from "./harness.mjs";
import { PASSWORD_HASH, withProof } from "./owner-proof.mjs";
import { contentVersion, r2Row, versionId } from "./r2.mjs";
import { NORMAL, assertWithinBudget, cron, gate, gateRuns, jobRuns } from "./subreq.mjs";

const sha = (s) => createHash("sha256").update(s).digest("hex");
const T = Date.now();
const OWNER_SESSION = randomBytes(32).toString("base64url");
const READ_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const WRITER_SESSION = randomBytes(32).toString("base64url");
const OWNER_TOKEN = `plb_${randomBytes(32).toString("base64url")}`;

/** A mail service that keeps every message and answers with `status` (switchable). */
function mailbox() {
  const got = [];
  const box = { got, status: 200 };
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      if (box.status < 300) got.push(JSON.parse(body));
      res.writeHead(box.status).end("x");
    });
  });
  return new Promise((ok) =>
    server.listen(0, "127.0.0.1", () =>
      ok(
        Object.assign(box, {
          url: `http://127.0.0.1:${server.address().port}/mail`,
          close: () =>
            new Promise((done) => {
              server.closeAllConnections();
              server.close(done);
            }),
        }),
      ),
    ),
  );
}

describe("owner mail digest", () => {
  let w;
  let box;
  let post;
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
  const comment = (status, body = "A comment.", name = "Reader") => {
    seq++;
    w.exec(`INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES (${post.id}, '${name}', '${body.replaceAll("'", "''")}', '<p>x</p>', '${status}', ${Date.now() + seq})`);
    return w.query("SELECT max(id) id FROM comments")[0].id;
  };
  const state = () => w.query("SELECT * FROM mail_state WHERE id = 1")[0];
  const put = (key, value, as) =>
    fetch(`${w.url}/api/v1/settings/${key}`, {
      method: "PUT",
      headers: { "content-type": "application/json", origin: w.url, ...(as.cookie ? { cookie: `__Host-plumblog_session=${as.cookie}` } : { authorization: `Bearer ${as.bearer}` }) },
      body: JSON.stringify(withProof(`/settings/${key}`, { value })),
    });
  const owner = { cookie: OWNER_SESSION };
  /** The spacing and backoff, skipped: the next run may send. */
  const due = () => w.exec("UPDATE mail_state SET next_at_ms = 0");

  before(async () => {
    box = await mailbox();
    w = await startWorker({ vars: { PLUMBLOG_TEST_MAIL_URL: box.url, PLUMBLOG_TEST_PAUSES: "1" } });
    await seedSample(w);
    w.exec(`INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('origin', '"${w.url}"', 0)`);
    const ownerId = w.query("SELECT id FROM users WHERE role = 'owner' ORDER BY id LIMIT 1")[0].id;
    w.exec(`INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(OWNER_SESSION)}', ${ownerId}, ${T}, ${T + 86_400_000})`);
    w.exec(`INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (11, ${ownerId}, 'boss', '${sha(OWNER_TOKEN)}', 'owner', ${T}, NULL, NULL)`);
    w.exec(`INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (12, ${ownerId}, 'reader', '${sha(READ_TOKEN)}', 'read', ${T}, NULL, NULL)`);
    w.exec(`UPDATE users SET password_hash = ${PASSWORD_HASH} WHERE role = 'owner'`);
    w.exec(`INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES (77, 'wr', 'wr', 'Writer', 'writer', 'x', NULL, ${T}, ${T})`);
    w.exec(`INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(WRITER_SESSION)}', 77, ${T}, ${T + 86_400_000})`);
    post = w.query("SELECT id FROM posts WHERE status = 'published' ORDER BY id LIMIT 1")[0];
    await settle();
  });
  after(async () => {
    await w?.stop();
    await box?.close();
  });

  test("off by default: a waiting comment sends nothing and the gate stays idle", async () => {
    comment("pending", "waiting while mail is off");
    const g = await fire();
    assert.doesNotMatch(g.why, /comments/);
    assert.equal(box.got.length, 0);
    assert.equal(w.query("SELECT count(*) n FROM mail_state")[0].n, 0, "no state until it is switched on");
  });

  test("only a signed-in session sets it; a bad address is refused; a token is not allowed", async () => {
    for (const key of ["mail_comments", "mail_to", "mail_from"]) {
      const r = await put(key, key === "mail_comments" ? true : "me@example.com", { bearer: OWNER_TOKEN });
      assert.equal(r.status, 403, `${key} by token`);
      assert.equal((await r.json()).error, "auth.forbidden");
    }
    for (const bad of ["nope", "a@b", "a b@c.de", "x@y.zz\r\nBcc: e@f.gh", 5]) {
      const r = await put("mail_to", bad, owner);
      assert.equal(r.status, 400, `${JSON.stringify(bad)} ${await r.text()}`);
    }
    assert.equal((await put("mail_comments", "yes", owner)).status, 400);
    assert.equal(w.query("SELECT count(*) n FROM settings WHERE key LIKE 'mail\\_%' ESCAPE '\\'")[0].n, 0, "nothing was stored");
  });

  test("switched on, with the addresses: a backlog is not mailed, the next new comment is, as one plain-text digest", async () => {
    assert.equal((await put("mail_to", "me@example.com", owner)).status, 204);
    assert.equal((await put("mail_from", "blog@example.com", owner)).status, 204);
    assert.equal((await put("mail_comments", true, owner)).status, 204);
    const waiting = w.query("SELECT max(id) m FROM comments WHERE status = 'pending'")[0].m;
    assert.equal(state().comment_cursor, waiting, "starts at the newest waiting comment");
    await settle();
    let g = await fire();
    assert.doesNotMatch(g.why, /comments/, "the backlog is not due");
    assert.equal(box.got.length, 0);
    const id = comment("pending", "Hello <b>there</b> <script>x()</script>", "Ann <i>B</i>");
    g = await fire();
    assert.match(g.why, /comments/);
    assert.equal(box.got.length, 1, "one mail");
    const m = box.got[0];
    assert.equal(m.to, "me@example.com");
    assert.equal(m.from, "blog@example.com");
    assert.ok(m.subject.includes("comment"), m.subject);
    assert.ok(m.text.includes("Ann B"), m.text);
    assert.ok(m.text.includes("Hello there"), m.text);
    assert.ok(!/<|script|x\(\)/.test(m.text), "no markup");
    assert.match(m.text, /\/admin\/comments/);
    assert.doesNotMatch(JSON.stringify(m), /author_email|key_hash|[a-f0-9]{64}/);
    assert.equal(state().comment_cursor, id);
    assert.ok(state().next_at_ms > Date.now(), "the next one waits for the spacing");
    assert.equal(state().failures, 0);
  });

  test("inside the spacing the next comment waits (the gate is idle); after it, one digest for a burst of 30", async () => {
    comment("pending", "too soon");
    let g = await fire();
    assert.doesNotMatch(g.why, /comments/, "spaced");
    assert.equal(box.got.length, 1);
    const first = comment("pending", "burst 1");
    for (let i = 2; i <= 30; i++) comment("pending", `burst ${i}`);
    due();
    g = await fire();
    assert.match(g.why, /comments/);
    assert.equal(box.got.length, 2, "30+1 comments, one mail");
    const m = box.got[1];
    assert.equal((m.text.match(/^Reader on /gm) ?? []).length, 5, "five by name");
    assert.match(m.text, /26 more|and 26/, m.text);
    assert.ok(first > 0);
    assert.equal(state().comment_cursor, w.query("SELECT max(id) m FROM comments")[0].m);
    assertWithinBudget(jobRuns(w, "mail.comments"), "mail.comments");
  });

  test("a refused send keeps the cursor, backs off, is logged by code only, and the next try sends", async () => {
    const id = comment("pending", "while the mail service is down");
    const before = state().comment_cursor;
    box.status = 500;
    due();
    await fire();
    const s = state();
    assert.equal(s.comment_cursor, before, "nothing marked as mailed");
    assert.equal(s.failures, 1);
    assert.equal(s.last_error, "mail.send_failed");
    assert.ok(s.next_at_ms > Date.now() + 9 * 60_000, "backs off about 10 minutes");
    const setup = await (await fetch(`${w.url}/api/v1/comments/setup`, { headers: { cookie: `__Host-plumblog_session=${OWNER_SESSION}` } })).json();
    assert.equal(setup.mail, "failing");
    const logged = w.query("SELECT detail FROM system_log WHERE detail LIKE '%mail.comments%'");
    assert.ok(logged.length > 0, "the failed run is in the system log");
    assert.doesNotMatch(JSON.stringify(w.query("SELECT detail FROM system_log")), /example\.com/, "no address in the system log");
    const g = await fire();
    assert.doesNotMatch(g.why, /comments/, "backing off: idle");
    box.status = 200;
    due();
    const sent = box.got.length;
    await fire();
    assert.equal(box.got.length, sent + 1);
    assert.equal(state().comment_cursor, id);
    assert.equal(state().failures, 0);
    assert.equal(state().last_error, null);
  });

  test("the addresses are read by the owner's session only, not a read token or a writer", async () => {
    const list = async (headers) => JSON.stringify(await (await fetch(`${w.url}/api/v1/settings`, { headers })).json());
    assert.match(await list({ cookie: `__Host-plumblog_session=${OWNER_SESSION}` }), /me@example\.com/);
    assert.doesNotMatch(await list({ authorization: `Bearer ${READ_TOKEN}` }), /example\.com|mail_to|mail_from/);
    assert.doesNotMatch(await list({ authorization: `Bearer ${OWNER_TOKEN}` }), /example\.com|mail_to|mail_from/);
    assert.doesNotMatch(await list({ cookie: `__Host-plumblog_session=${WRITER_SESSION}` }), /example\.com|mail_to|mail_from/);
  });

  test("two runs that read the same state send one mail: the second loses the claim", async () => {
    w.exec("CREATE TABLE IF NOT EXISTS test_pause (point TEXT PRIMARY KEY, holder TEXT, released INTEGER NOT NULL DEFAULT 0); DELETE FROM test_pause");
    const id = comment("pending", "both runs see this");
    due();
    const sent = box.got.length;
    const skipped = () => (w.log().match(/another run took this turn/g) ?? []).length;
    const before = skipped();
    w.exec("INSERT INTO test_pause (point) VALUES ('mail:before_claim')");
    const held = cron(w, NORMAL); // run A: read the state, held before its claim
    try {
      for (let i = 0; i < 100 && !w.query("SELECT holder FROM test_pause")[0]?.holder; i++) await new Promise((r) => setTimeout(r, 100));
      assert.ok(w.query("SELECT holder FROM test_pause")[0]?.holder, "run A is held before its claim");
      await cron(w, NORMAL); // run B reads the same state, claims, sends
      assert.equal(box.got.length, sent + 1, "run B sent");
    } finally {
      w.exec("UPDATE test_pause SET released = 1");
    }
    await held; // run A resumes: its claim finds the state moved
    w.exec("DELETE FROM test_pause");
    assert.equal(box.got.length, sent + 1, "one mail, not two");
    assert.equal(state().comment_cursor, id);
    for (let i = 0; i < 50 && skipped() === before; i++) await new Promise((r) => setTimeout(r, 100));
    assert.equal(skipped(), before + 1, "run A logged that it lost the turn");
    assert.equal(w.query("SELECT count(*) n FROM system_log WHERE detail LIKE '%claimed%'")[0].n, 1, "and one job.run entry says skipped=claimed");
    // A run that finds a lease still running sends nothing.
    comment("pending", "behind a lease");
    w.exec(`UPDATE mail_state SET next_at_ms = ${Date.now() + 240_000}`);
    await fire();
    assert.equal(box.got.length, sent + 1);
  });

  test("with no usable address nothing is sent, and the panel says so", async () => {
    w.exec("DELETE FROM settings WHERE key = 'mail_from'");
    comment("pending", "no sender");
    due();
    const sent = box.got.length;
    const g = await fire();
    assert.doesNotMatch(g.why, /comments/, "a missing address never wakes the wasm");
    assert.equal(box.got.length, sent);
    const setup = await (await fetch(`${w.url}/api/v1/comments/setup`, { headers: { cookie: `__Host-plumblog_session=${OWNER_SESSION}` } })).json();
    assert.equal(setup.mail, "address");
    w.exec(`INSERT INTO settings (key, value_json, updated_at) VALUES ('mail_from', '"blog@example.com"', ${Date.now()})`);
  });

  test("anonymity mode: switching the digest on is refused, and turning the mode on clears it and the addresses", async () => {
    assert.equal((await put("anonymity", true, owner)).status, 204);
    assert.equal(w.query("SELECT count(*) n FROM settings WHERE key LIKE 'mail\\_%' ESCAPE '\\'")[0].n, 0, "switch and addresses forgotten");
    const r = await put("mail_comments", true, owner);
    const refused = await r.text();
    assert.equal(r.status, 409, refused);
    assert.equal(JSON.parse(refused).error, "settings.anonymity_on");
    comment("pending", "nobody is told");
    due();
    const sent = box.got.length;
    await fire();
    assert.equal(box.got.length, sent);
  });
});
