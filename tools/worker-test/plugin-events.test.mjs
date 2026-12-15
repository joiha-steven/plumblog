// Plugin server parts, the blog Worker's side (docs/architecture/plugin-server.md; decision
// 2026-12-13-plugin-worker): events to the plugin Worker bound as JOBS from the cron and after a
// save, the permissioned API it calls back on, install backoff, and the System log lines. The
// plugin Worker is faked in the Worker's own isolate (jobs-fake.mjs): what crosses is the same
// JSON the RPC carries.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

import { startWorker } from "./harness.mjs";
import { fakeJobsCloudflare } from "./jobs-cf-fake.mjs";
import { wrapperSource } from "./jobs-fake.mjs";
import { minisignKey, packageZip } from "./package-zip.mjs";
import { NORMAL, assertWithinBudget, createHook, cron, duePosts, gate, gateRuns, jobRuns, receiver } from "./subreq.mjs";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const OUT = process.env.WORKER_TEST_OUT ?? join(ROOT, "target/worker-test");
const T = Date.now();
const HOUR = 3_600_000;
const sha = (b) => createHash("sha256").update(b).digest("hex");
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const OWNER = `plb_${randomBytes(32).toString("base64url")}`;
const WRITER = `plb_${randomBytes(32).toString("base64url")}`;
const tok = () => `plb_${randomBytes(32).toString("base64url")}`;
/** Tokens that must not manage plugins: a read and a media_clean token of the owner, and an
 * owner-scoped token of a user demoted to writer. */
const NOT_OWNERS = { read: tok(), media_clean: tok(), demoted: tok() };
const KEY = minisignKey();

/** `PushedPlugin::hash_input`, as packages-plugin.test.mjs has it. */
function hashOf(files) {
  const parts = [Buffer.from("plumblog-plugin 1\n")];
  for (const p of Object.keys(files).sort()) {
    const t = Buffer.from(files[p]);
    parts.push(Buffer.from(`f ${Buffer.byteLength(p)} ${p} ${t.length}\n`), t, Buffer.from("\n"));
  }
  return sha(Buffer.concat(parts));
}

/** A plugin with a server part wanting `events` and holding `permissions`. */
function serverPlugin(name, { events = ["hourly", "daily", "post.published", "post.updated", "comment.approved"], permissions = ["comments.read"], footer } = {}) {
  const server = { entry: "server/index.mjs", api: { min: 1, max: 1 }, events, permissions };
  const m = { name, id: `test/${name}`, version: "1.0.0", api: { min: 1, max: 1 }, slots: footer ? ["footer"] : [], server };
  const files = { "plugin.toml.json": JSON.stringify(m), "server/index.mjs": "export default {};\n" };
  if (footer) files["partials/footer.html"] = footer;
  return { kind: "plugin", id: m.id, api: 2, name, version: m.version, hash: hashOf(files), files };
}

const seedSql = [
  `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
    (2, 'wes', 'wes', 'Wes', 'writer', NULL, NULL, ${T}, ${T}),
    (3, 'dee', 'dee', 'Dee', 'writer', NULL, NULL, ${T}, ${T});`,
  `INSERT INTO api_tokens (user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES
    (1, 'boss', ${sq(sha(OWNER))}, 'owner', ${T}, NULL, NULL),
    (2, 'pen', ${sq(sha(WRITER))}, 'writer', ${T}, NULL, NULL),
    (1, 'look', ${sq(sha(NOT_OWNERS.read))}, 'read', ${T}, NULL, NULL),
    (1, 'sweep', ${sq(sha(NOT_OWNERS.media_clean))}, 'media_clean', ${T}, NULL, NULL),
    (3, 'was-boss', ${sq(sha(NOT_OWNERS.demoted))}, 'owner', ${T}, NULL, NULL);`,
].join("\n");

// An API token sends its own Cloudflare token with every change that redeploys (test value).
const CF = { token: `cfut_${randomBytes(24).toString("hex")}` };
let w, cf;
before(async () => {
  const dir = mkdtempSync(join(process.env.WORKER_TEST_RUN_DIR ?? tmpdir(), "plumblog-jobs-"));
  const main = join(dir, "jobs-wrapper.mjs");
  writeFileSync(main, wrapperSource(join(OUT, "entry.mjs")));
  // Switching a server part on rebuilds the jobs Worker first.
  cf = await fakeJobsCloudflare();
  w = await startWorker({ seedSql, main, vars: cf.vars });
});
after(async () => {
  await w?.stop();
  await cf?.close();
});

async function call(method, path, body, token = OWNER) {
  const headers = { authorization: `Bearer ${token}` };
  if (body !== undefined) headers["content-type"] = Buffer.isBuffer(body) ? "application/octet-stream" : "application/json";
  const res = await fetch(`${w.url}${path}`, { method, headers, body: Buffer.isBuffer(body) ? body : body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  return { status: res.status, json: text ? JSON.parse(text) : null, text };
}
const jobs = (path, body) => fetch(`${w.url}/__jobs/${path}`, { method: "POST", body: JSON.stringify(body ?? {}) }).then((r) => r.text());
const configure = (c = {}) => jobs("config", c);
let clock = 0;
// Moves the wall clock only (the cron's scheduled times stay NORMAL + clock): a day boundary is UTC midnight.
let wall = 0;
const shift = (ms) => jobs(`clock?shift=${wall + (clock += ms)}`);
/** What the fake got since the last read. */
const seen = () => fetch(`${w.url}/__jobs/seen`).then((r) => r.json());
/** Waits (bounded) for `n` events: a save's events go out after its answer. */
async function events(n, ms = 8_000) {
  const all = { info: 0, events: [], answers: [] };
  const end = Date.now() + ms;
  do {
    const s = await seen();
    all.info += s.info;
    all.events.push(...s.events);
    all.answers.push(...s.answers);
    if (all.events.length >= n) return all;
    await new Promise((ok) => setTimeout(ok, 100));
  } while (Date.now() < end);
  return all;
}
const logs = (kind) => w.query(`SELECT detail FROM system_log WHERE kind = ${sq(kind)} ORDER BY id`).map((r) => r.detail);
const slot = (name) => ({ ...w.query(`SELECT * FROM plugin_dispatch WHERE plugin = ${sq(name)}`)[0] });
/** A cron run in its own hour (the clock moves an hour first). */
async function hourRun() {
  await shift(HOUR);
  await cron(w, NORMAL + clock);
}

test("no server part: one run notes the plugin set, then the gate stays shut for plugins", async () => {
  await configure();
  const n = gateRuns(w).length;
  await cron(w);
  assert.match((await gate(w, n + 1)).why, /plugins/, "the first plan writes the seen version");
  await cron(w);
  assert.doesNotMatch((await gate(w, n + 2)).why, /plugins/);
  assert.equal(w.query("SELECT count(*) n FROM plugin_dispatch")[0].n, 0);
  assert.deepEqual((await seen()).events, [], "no part, no event");
});

test("install first, once; then hourly and daily, each once per hour and day", async () => {
  // Its runs start at 01:00 UTC, so two hour runs never cross midnight by the time CI runs it.
  wall = (((HOUR - Date.now() - clock) % (24 * HOUR)) + 24 * HOUR) % (24 * HOUR);
  const doc = serverPlugin("pulse");
  assert.equal((await call("POST", "/api/v1/packages/zip", packageZip(Buffer.from(JSON.stringify(doc)), [], KEY))).status, 201);
  assert.equal((await call("PUT", "/api/v1/packages/plugins/active", { id: doc.id, version: "1.0.0", ...CF })).status, 200);
  assert.equal((await call("PUT", "/api/v1/plugins/pulse", { enabled: true, ...CF })).status, 204);
  await hourRun();
  const first = await events(1);
  assert.deepEqual(first.events.map((e) => e.kind), ["install"], "a new part gets install and nothing else");
  const e = first.events[0];
  assert.deepEqual([e.v, e.plugin, e.data, e.site.lang], [1, "pulse", { version: "1.0.0" }, "en"]);
  assert.match(e.id, /^install:pulse:/);
  assert.match(e.site.url, /^https?:\/\//);
  assert.equal(slot("pulse").install_failures, 0);
  await hourRun();
  assert.deepEqual((await events(1)).events.map((x) => x.kind), ["hourly"], "the install run counted as today's daily");
  await cron(w, NORMAL + clock);
  assert.deepEqual((await events(1, 1_000)).events, [], "the same hour sends nothing again");
  await shift(23 * HOUR);
  await hourRun();
  assert.deepEqual((await events(2)).events.map((x) => x.kind).sort(), ["daily", "hourly"], "a new day: both");
});

test("the API over RPC: reads, results, logs and each refusal code", async () => {
  // Two runs of four calls: a Free plan's cron run leaves an event only a few calls.
  await configure({
    calls: [
      { op: "posts.list", limit: 2 },
      { op: "nope" },
      { op: "comments.list", post_id: 1, limit: 0 },
      { op: "comments.list", post_id: 999999 },
    ],
  });
  await hourRun();
  const refused = (await events(1)).answers[0];
  assert.deepEqual(refused.map((a) => a.code), ["plugin.permission_denied", "plugin.unsupported", "plugin.bad_request", "plugin.not_found"], "posts.list needs posts.read, which it lacks");
  await configure({
    calls: [
      { op: "results.put", key: "site", value: { n: 1 } },
      { op: "results.put", key: "site", value: "x".repeat(17_000) },
      { op: "log", level: "warn", code: "feed.down", detail: "the feed answered 500" },
      { op: "log", level: "info", code: "Bad Code" },
    ],
  });
  await hourRun();
  const got = (await events(1)).answers[0];
  assert.deepEqual(got.map((a) => a.result === "done" ? "done" : a.code), ["done", "plugin.too_large", "done", "plugin.bad_request"]);
  assert.deepEqual(w.query("SELECT plugin, key, value_json FROM plugin_results").map((r) => ({ ...r })), [{ plugin: "pulse", key: "site", value_json: '{"n":1}' }]);
  const line = logs("plugin.log").at(-1);
  assert.match(line, /feed\.down/);
  assert.match(line, /the feed answered 500/);
});

test("the call allowance: at most 20 calls, fewer when the cron run has less left; then over_budget", async () => {
  await configure({ calls: Array.from({ length: 22 }, () => ({ op: "results.delete", key: "post:1" })) });
  await hourRun();
  const got = (await events(1)).answers[0];
  assert.equal(got.length, 22);
  const done = got.findIndex((a) => a.result !== "done");
  assert.ok(done >= 1 && done <= 20, `${done} calls answered`);
  assert.ok(got.slice(done).every((a) => a.code === "plugin.over_budget"));
});

test("a post saved published sends post.published with public fields only; an edit sends post.updated", async () => {
  await configure();
  const made = await call("POST", "/api/v1/posts", { lang: "en", slug: "hello-pulse", title: "Hello pulse", markdown: "Body.", status: "published" });
  assert.equal(made.status, 201, made.text);
  const e = (await events(1)).events[0];
  assert.equal(e.kind, "post.published");
  assert.deepEqual(Object.keys(e.data.post).sort(), ["id", "published_at", "slug", "tags", "title", "updated_at", "url"]);
  assert.deepEqual([e.data.post.id, e.data.post.slug, e.data.post.title], [made.json.id, "hello-pulse", "Hello pulse"]);
  const draft = await call("POST", "/api/v1/posts", { lang: "en", slug: "draft-pulse", title: "Draft", markdown: "D." });
  assert.equal(draft.status, 201);
  assert.deepEqual((await events(1, 1_500)).events, [], "a draft sends nothing");
});

test("a pending comment sends nothing; approving it sends ids and time only", async () => {
  await configure();
  const post = w.query("SELECT id FROM posts WHERE slug = 'hello-pulse'")[0].id;
  w.exec(`INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES (${post}, 'Mia', 'Nice.', 'pending', ${T});`);
  const id = w.query("SELECT max(id) id FROM comments")[0].id;
  assert.deepEqual((await events(1, 1_500)).events, []);
  assert.equal((await call("PUT", `/api/v1/comments/${id}/status`, { status: "approved" })).status, 204);
  const e = (await events(1)).events[0];
  assert.equal(e?.kind, "comment.approved");
  assert.deepEqual(e.data, { comment: { id, post_id: post, created_at: T } }, "ids and time, no name or text");
});

test("the plugin Worker down or silent: pages and saves answer, one plugin.unavailable line each", async () => {
  await configure({ mode: "throw" });
  assert.equal((await fetch(`${w.url}/`)).status, 200);
  const before = logs("plugin.unavailable").length;
  const made = await call("POST", "/api/v1/posts", { lang: "en", slug: "while-down", title: "Down", markdown: "B.", status: "published" });
  assert.equal(made.status, 201, "a save never waits on the plugin Worker");
  await events(0, 1_500);
  assert.equal(logs("plugin.unavailable").length, before + 1);
  assert.match(logs("plugin.unavailable").at(-1), /down/);
  await configure({ mode: "hang" });
  await hourRun();
  await events(1, 20_000);
  const end = Date.now() + 20_000;
  while (!/timeout/.test(logs("plugin.unavailable").at(-1)) && Date.now() < end) await new Promise((ok) => setTimeout(ok, 200));
  assert.match(logs("plugin.unavailable").at(-1), /timeout/, "no answer in 15 s is a timeout");
  await jobs("unbind?on=1");
  assert.equal((await fetch(`${w.url}/`)).status, 200, "no binding: pages as before");
  await jobs("unbind?on=0");
});

test("failed outcomes: plugin.event_failed and plugin.over_budget lines", async () => {
  await configure({ mode: "failed", code: "boom" });
  await hourRun();
  await events(1);
  assert.match(logs("plugin.event_failed").at(-1), /boom/);
  await configure({ mode: "over_budget", code: "plugin.over_budget.fetches" });
  await hourRun();
  await events(1);
  assert.match(logs("plugin.over_budget").at(-1), /fetches/);
});

test("anonymity mode drops a plugin.log line's detail", async () => {
  // The switch's route needs a signed-in owner; the setting row is what the log write reads.
  w.exec("INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', 0) ON CONFLICT (key) DO UPDATE SET value_json = 'true';");
  await configure({ calls: [{ op: "log", level: "info", code: "anon.check", detail: "secret words" }] });
  await hourRun();
  await events(1);
  const line = logs("plugin.log").at(-1);
  assert.match(line, /anon\.check/);
  assert.doesNotMatch(line, /secret words/);
  w.exec("DELETE FROM settings WHERE key = 'anonymity';");
});

test("a failing install backs off 1 h, then 6 h, with one plugin.install_failed line per streak", async () => {
  const doc = serverPlugin("echo", { events: ["hourly"] });
  assert.equal((await call("POST", "/api/v1/packages/zip", packageZip(Buffer.from(JSON.stringify(doc)), [], KEY))).status, 201);
  assert.equal((await call("PUT", "/api/v1/packages/plugins/active", { id: doc.id, version: "1.0.0", ...CF })).status, 200);
  assert.equal((await call("PUT", "/api/v1/plugins/echo", { enabled: true, ...CF })).status, 204);
  await configure({ failInstall: true });
  const lines = logs("plugin.install_failed").length;
  await hourRun();
  const sent = (await events(2)).events.filter((e) => e.plugin === "echo");
  assert.deepEqual(sent.map((e) => e.kind), ["install"]);
  assert.equal(slot("echo").install_failures, 1);
  assert.equal(logs("plugin.install_failed").length, lines + 1);
  await hourRun();
  assert.deepEqual((await events(2)).events.filter((e) => e.plugin === "echo").map((e) => e.kind), ["install"], "retried after 1 h");
  assert.equal(slot("echo").install_failures, 2);
  assert.equal(logs("plugin.install_failed").length, lines + 1, "logged once per streak");
  await hourRun();
  assert.deepEqual((await events(1)).events.filter((e) => e.plugin === "echo"), [], "the next try waits 6 h");
  await configure();
  await shift(6 * HOUR);
  await cron(w, NORMAL + clock);
  assert.deepEqual((await events(2)).events.filter((e) => e.plugin === "echo").map((e) => e.kind), ["install"]);
  assert.equal(slot("echo").install_failures, 0);
  assert.match(w.query("SELECT detail FROM system_log WHERE kind = 'plugin.changed' ORDER BY id DESC LIMIT 1")[0].detail, /installed/);
});

/** Installs and switches on a server part, then lets one cron run send its `install`. */
async function addPart(doc) {
  assert.equal((await call("POST", "/api/v1/packages/zip", packageZip(Buffer.from(JSON.stringify(doc)), [], KEY))).status, 201);
  assert.equal((await call("PUT", "/api/v1/packages/plugins/active", { id: doc.id, version: "1.0.0", ...CF })).status, 200);
  assert.equal((await call("PUT", `/api/v1/plugins/${doc.name}`, { enabled: true, ...CF })).status, 204);
  await hourRun();
  await events(99, 2_000);
}

test("scheduled posts: post.published once each from the cron, the rest of the cap next run", async () => {
  await configure();
  await cron(w, NORMAL + clock);
  await seen();
  duePosts(w, 9, "timed");
  const got = [];
  for (let run = 0; run < 6 && got.length < 9; run++) {
    await cron(w, NORMAL + clock);
    const sent = (await events(1, 1_500)).events.filter((e) => e.kind === "post.published");
    if (run === 0) assert.ok(sent.length >= 1 && sent.length <= 8, `${sent.length} in the first run`);
    got.push(...sent.map((e) => e.data.post.slug));
  }
  assert.deepEqual(got.sort(), Array.from({ length: 9 }, (_, i) => `timed-${i}`), "each post once, none lost");
  assert.equal(w.query("SELECT count(*) n FROM plugin_pending")[0].n, 0);
  await cron(w, NORMAL + clock);
  assert.deepEqual((await events(1, 1_000)).events, [], "nothing sent twice");
  // A post queued two days ago (by D1's own clock, as the trigger stamps it) is dropped unsent.
  const old = w.query("SELECT id FROM posts WHERE slug = 'timed-0'")[0].id;
  w.exec(`INSERT INTO plugin_pending (post_id, at) VALUES (${old}, CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - 172800000);`);
  await cron(w, NORMAL + clock);
  assert.deepEqual((await events(1, 1_500)).events, [], "a stale row is never sent");
  assert.equal(w.query("SELECT count(*) n FROM plugin_pending")[0].n, 0, "and it is gone");
  // Every plugin run so far, these full ones included, counted within what it claimed and 50.
  assertWithinBudget(jobRuns(w, "plugin.events"), "plugin.events");
});

test("a save between two crons leaves the gate shut for plugins", async () => {
  await configure();
  await cron(w, NORMAL + clock);
  await seen();
  const n = gateRuns(w).length;
  const made = await call("POST", "/api/v1/posts", { lang: "en", slug: "between-runs", title: "Between", markdown: "B.", status: "published" });
  assert.equal(made.status, 201, made.text);
  assert.equal((await events(1)).events[0]?.kind, "post.published", "a hand publish goes from the save");
  await cron(w, NORMAL + clock);
  assert.doesNotMatch((await gate(w, n + 1)).why, /plugins/, "a save moves content_version, not the plugin set");
  assert.equal(w.query("SELECT count(*) n FROM plugin_pending")[0].n, 0, "a save queues nothing");
});

test("comment.approved goes only to parts with comments.read; a save with 2 webhooks and 6 parts stays within 50 calls", async () => {
  await configure();
  await addPart(serverPlugin("quiet", { events: ["hourly", "post.published"], permissions: [] }));
  const post = w.query("SELECT id FROM posts WHERE slug = 'hello-pulse'")[0].id;
  w.exec(`INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES (${post}, 'Ivo', 'Hi.', 'pending', ${T});`);
  const id = w.query("SELECT max(id) id FROM comments")[0].id;
  assert.equal((await call("PUT", `/api/v1/comments/${id}/status`, { status: "approved" })).status, 204);
  const approved = (await events(2, 2_000)).events;
  assert.deepEqual(approved.map((e) => [e.kind, e.plugin]), [["comment.approved", "pulse"]], "quiet has no comments.read");
  const page = await call("POST", "/api/v1/posts", { kind: "page", lang: "en", slug: "about-pulse", title: "About", markdown: "A.", status: "published" });
  assert.equal(page.status, 201, page.text);
  await events(99, 1_500);
  w.exec(`INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES (${page.json.id}, 'Ivo', 'Page.', 'pending', ${T});`);
  const onPage = w.query("SELECT max(id) id FROM comments")[0].id;
  assert.equal((await call("PUT", `/api/v1/comments/${onPage}/status`, { status: "approved" })).status, 204);
  assert.deepEqual((await events(1, 1_500)).events, [], "a comment on a page sends nothing (comments.list reads posts only)");
  const extra = ["e1", "e2", "e3", "e4"];
  for (const name of extra) await addPart(serverPlugin(name, { events: ["post.published"], permissions: [] }));
  const recv = [await receiver(), await receiver()];
  for (const r of recv) await createHook(w, r);
  await configure({ calls: Array.from({ length: 20 }, () => ({ op: "results.delete", key: "post:1" })) });
  const lines = () => [...w.log().matchAll(/request\.subrequests counted=(\d+)/g)].map((m) => Number(m[1]));
  const before = lines().length;
  const made = await call("POST", "/api/v1/posts", { lang: "en", slug: "two-parts", title: "Two", markdown: "Two.", status: "published" });
  assert.equal(made.status, 201, made.text);
  const got = (await events(6, 4_000)).events.map((e) => e.plugin);
  assert.ok(got.includes("pulse") && got.length >= 2, `events to ${got.join(", ")}`);
  for (let i = 0; i < 50 && lines().length === before; i++) await new Promise((ok) => setTimeout(ok, 100));
  const counted = lines()[before];
  assert.ok(counted > 10 && counted <= 50, `the save with 6 installed parts made ${counted} calls`);
  for (const name of ["quiet", ...extra]) assert.equal((await call("PUT", `/api/v1/plugins/${name}`, { enabled: false, ...CF })).status, 204);
  w.exec("DELETE FROM webhook_deliveries; DELETE FROM webhooks;");
  await Promise.all(recv.map((r) => r.close()));
  await configure();
});

/** Switches every plugin off, so the fake's calls land on the one part a test switches on. */
async function allOff() {
  for (const { id } of w.query("SELECT id FROM plugins WHERE enabled = 1")) {
    assert.equal((await call("PUT", `/api/v1/plugins/${id}`, { enabled: false, ...CF })).status, 204);
  }
}

/** Installs and switches on package plugin `doc`. */
async function switchOn(doc) {
  assert.equal((await call("POST", "/api/v1/packages/zip", packageZip(Buffer.from(JSON.stringify(doc)), [], KEY))).status, 201);
  assert.equal((await call("PUT", "/api/v1/packages/plugins/active", { id: doc.id, version: "1.0.0", ...CF })).status, 200);
  assert.equal((await call("PUT", `/api/v1/plugins/${doc.name}`, { enabled: true, ...CF })).status, 204);
}

const BOARD = '{% if plugin.results.site %}<p class="board">{{ plugin.results.site.n }}{% if plugin.results.post %}|{{ plugin.results.post.m }}{% endif %}</p>{% endif %}';
const html = (path) => fetch(`${w.url}${path}`).then(async (r) => ({ status: r.status, text: await r.text() }));
const board = (text) => text.match(/<p class="board">([^<]*(?:<[^/][^<]*)*)<\/p>/)?.[1] ?? null;

test("results reach pages: site on every page, post on its own page, escaped; still there with the plugin Worker gone", async () => {
  await configure();
  await allOff();
  await switchOn(serverPlugin("board", { events: ["hourly"], permissions: [], footer: BOARD }));
  const made = await call("POST", "/api/v1/posts", { lang: "en", slug: "on-the-board", title: "Board", markdown: "B.", status: "published" });
  assert.equal(made.status, 201, made.text);
  const id = made.json.id;
  await hourRun(); // board's install
  await configure({ calls: [{ op: "results.put", key: "site", value: { n: "<b>7</b>" } }, { op: "results.put", key: `post:${id}`, value: { m: "two" } }] });
  await hourRun();
  await events(1);
  const home = await html("/");
  assert.equal(home.status, 200);
  assert.equal(board(home.text), "&lt;b&gt;7&lt;/b&gt;", "site results, escaped; no post results off its page");
  assert.equal(board((await html("/on-the-board")).text), "&lt;b&gt;7&lt;/b&gt;|two");
  await jobs("unbind?on=1");
  assert.equal(board((await html("/on-the-board")).text), "&lt;b&gt;7&lt;/b&gt;|two", "results stay while the plugin Worker is gone");
  await jobs("unbind?on=0");
  // Switched off: hidden at once; its results and its dispatch row stay through the crons.
  assert.equal((await call("PUT", "/api/v1/plugins/board", { enabled: false, ...CF })).status, 204);
  assert.equal(board((await html("/")).text), null);
  await configure();
  for (let i = 0; i < 3; i++) await hourRun();
  assert.deepEqual((await events(99, 1_500)).events, [], "nothing goes to a switched-off part");
  assert.equal(w.query("SELECT count(*) n FROM plugin_results WHERE plugin = 'board'")[0].n, 2);
  assert.equal(w.query("SELECT count(*) n FROM plugin_dispatch WHERE plugin = 'board'")[0].n, 1, "the row is kept");
  // On again: shown again, no second install, and one catch-up hourly for the missed hours.
  assert.equal((await call("PUT", "/api/v1/plugins/board", { enabled: true, ...CF })).status, 204);
  assert.equal(board((await html("/on-the-board")).text), "&lt;b&gt;7&lt;/b&gt;|two");
  await hourRun();
  assert.deepEqual((await events(99, 2_000)).events.map((e) => e.kind), ["hourly"]);
  // Off with a failed redeploy (no Cloudflare token): off stands, and the blog sends it nothing,
  // though the plugin Worker still carries its code (decision 2026-12-14-plugin-off-always-works).
  const r = await call("PUT", "/api/v1/plugins/board", { enabled: false });
  assert.equal(r.status, 200, r.text);
  assert.deepEqual(r.json, { redeploy: { error: "update.token_missing" } });
  assert.equal(w.query("SELECT enabled FROM plugins WHERE id = 'board'")[0].enabled, 0);
  for (let i = 0; i < 2; i++) await hourRun();
  assert.deepEqual((await events(99, 1_500)).events, [], "nothing goes to a part switched off while its redeploy failed");
});

/** `method path` refused with 403 for a writer and every token in NOT_OWNERS. */
async function ownerOnly(method, path) {
  for (const [who, token] of Object.entries({ writer: WRITER, ...NOT_OWNERS })) {
    assert.equal((await call(method, path, undefined, token)).status, 403, `${who}: ${method} ${path}`);
  }
}
const rows = (table, plugin) => w.query(`SELECT count(*) n FROM ${table} WHERE plugin = ${sq(plugin)}`)[0].n;

// version-moves: PluginUninstall
test("uninstall by name: refused for a plugin still here (installed or bundled), data kept; for one gone, sends uninstall and forgets", async () => {
  await configure();
  const version = () => w.query("SELECT content_version v FROM site")[0].v;
  await ownerOnly("POST", "/api/v1/plugins/board/uninstall");
  const anon = await fetch(`${w.url}/api/v1/plugins/board/uninstall`, { method: "POST" });
  assert.ok([401, 403].includes(anon.status), `${anon.status}: no token, no uninstall`);
  assert.equal((await call("POST", "/api/v1/plugins/nope/uninstall")).status, 404, "nothing left by that name");
  // Switched off but installed: switching off keeps the data, so this route must not drop it.
  const present = await call("POST", "/api/v1/plugins/board/uninstall");
  assert.equal(present.status, 409, present.text);
  assert.equal(present.json.error, "store.conflict");
  // Bundled: part of the build, whatever is stored under its name stays.
  w.exec("INSERT INTO plugin_results (plugin, key, value_json, updated_at) VALUES ('back-to-top', 'site', '{}', 0);");
  const bundled = await call("POST", "/api/v1/plugins/back-to-top/uninstall");
  assert.equal(bundled.status, 409, bundled.text);
  assert.equal(rows("plugin_results", "back-to-top"), 1, "a bundled plugin's data is kept");
  w.exec("DELETE FROM plugin_results WHERE plugin = 'back-to-top';");
  assert.deepEqual((await seen()).events, [], "nothing sent for a plugin still here");
  assert.equal(rows("plugin_results", "board"), 2, "the refused calls kept board's results");
  assert.equal(rows("plugin_dispatch", "board"), 1);
  // Gone, as after a deploy that dropped it: no package row, its data and install left.
  w.exec("DELETE FROM packages WHERE kind = 'plugin' AND id = 'test/board';");
  await configure({ mode: "throw" });
  const silent = await call("POST", "/api/v1/plugins/board/uninstall");
  assert.equal(silent.status, 503, "no answer: nothing forgotten");
  assert.equal(silent.json.error, "plugin.uninstall_unanswered");
  assert.equal(rows("plugin_results", "board"), 2);
  await seen();
  // As after deploy_jobs dropped its code: the plugin Worker lists it as stale, not carried.
  await configure({ stale: ["board"] });
  const before = version();
  assert.equal((await call("POST", "/api/v1/plugins/board/uninstall")).status, 204);
  assert.deepEqual((await events(1)).events.map((e) => [e.kind, e.plugin]), [["uninstall", "board"]]);
  assert.equal(rows("plugin_results", "board"), 0);
  assert.equal(rows("plugin_dispatch", "board"), 0);
  assert.ok(version() > before, "dropping results moves the content version");
  assert.match(logs("plugin.changed").at(-1), /uninstalled/);
  assert.equal((await call("POST", "/api/v1/plugins/board/uninstall")).status, 404, "done: nothing left");
  // Gone with data left and no plugin Worker bound: only forgets.
  w.exec("INSERT INTO plugin_results (plugin, key, value_json, updated_at) VALUES ('ghost', 'site', '{}', 0);");
  await jobs("unbind?on=1");
  assert.equal((await call("POST", "/api/v1/plugins/ghost/uninstall")).status, 204);
  await jobs("unbind?on=0");
  assert.equal(rows("plugin_results", "ghost"), 0);
  assert.match(logs("plugin.changed").at(-1), /forgotten/);
});

// version-moves: PackagePluginRemove
test("a plugin's old version goes any time; the active last goes only by the one-call removal, after uninstall; no answer deletes nothing", async () => {
  await configure();
  await allOff();
  await switchOn(serverPlugin("gone", { events: ["hourly"], permissions: [] }));
  await hourRun();
  await events(99, 1_500);
  w.exec("INSERT INTO plugin_results (plugin, key, value_json, updated_at) VALUES ('gone', 'site', '{}', 0);");
  const gonePath = "/api/v1/packages/plugins/test/gone/1.0.0";
  await ownerOnly("DELETE", gonePath);
  // An older version left from before: the previous one, not in use.
  const cols = w.query("SELECT name FROM pragma_table_info('packages')").map((c) => c.name);
  const pick = cols.map((c) => (c === "version" ? "'0.9.0'" : c === "stopped" ? "0" : c === "status" ? "'previous'" : c)).join(", ");
  w.exec(`INSERT INTO packages (${cols.join(", ")}) SELECT ${pick} FROM packages WHERE id = 'test/gone';`);
  const active = await call("DELETE", gonePath);
  assert.equal(active.status, 409, "the active version of a switched-on plugin is refused");
  assert.match(active.text, /package\.in_use/);
  assert.equal((await call("PUT", "/api/v1/plugins/gone", { enabled: false, ...CF })).status, 204);
  const last = await call("DELETE", gonePath);
  assert.equal(last.status, 409, "switched off, but not the last version yet");
  assert.match(last.text, /package\.in_use/);
  const older = await call("DELETE", "/api/v1/packages/plugins/test/gone/0.9.0");
  assert.equal(older.status, 200, older.text);
  const rows = () => w.query("SELECT (SELECT count(*) FROM plugin_dispatch WHERE plugin = 'gone') + (SELECT count(*) FROM plugin_results WHERE plugin = 'gone') n")[0].n;
  assert.equal(rows(), 2, "an older version going keeps the plugin's data");
  // The last version, active, of a switched-off plugin: never by this route (an activation just before is never undone).
  const lone = await call("DELETE", gonePath);
  assert.deepEqual([lone.status, lone.json.error], [409, "package.in_use"], lone.text);
  assert.equal(rows(), 2, "a refused delete keeps the plugin's data");
  assert.deepEqual((await events(1, 1_000)).events, [], "no uninstall for an older version or a refused delete");
  const wholePath = "/api/v1/packages/plugins/test/gone";
  await configure({ mode: "throw" });
  const silent = await call("DELETE", wholePath);
  assert.equal(silent.status, 503, "no answer");
  assert.equal(silent.json.error, "plugin.uninstall_unanswered");
  assert.equal(w.query("SELECT count(*) n FROM packages WHERE id = 'test/gone'")[0].n, 1, "nothing deleted");
  await seen();
  // Switched on again in another tab while uninstall runs: data gone, the version stays, said so.
  await configure({ onUninstall: "UPDATE plugins SET enabled = 1 WHERE id = 'gone'" });
  const raced = await call("DELETE", wholePath);
  assert.equal(raced.status, 409, raced.text);
  assert.equal(raced.json.error, "plugin.removal_interrupted");
  assert.equal(w.query("SELECT count(*) n FROM packages WHERE id = 'test/gone'")[0].n, 1, "the version stays while on");
  assert.equal(rows(), 0, "its data went with the uninstall");
  assert.equal((await call("PUT", "/api/v1/plugins/gone", { enabled: false, ...CF })).status, 204);
  await seen();
  await configure();
  const del = await call("DELETE", wholePath);
  assert.equal(del.status, 200, del.text);
  assert.deepEqual((await events(1)).events.map((e) => [e.kind, e.plugin]), [["uninstall", "gone"]]);
  assert.equal(rows(), 0, "forgotten with its package");
  assert.equal(w.query("SELECT count(*) n FROM packages WHERE id = 'test/gone'")[0].n, 0);
  assert.doesNotMatch(w.query("SELECT coalesce(plugin_packages, '') p FROM site")[0].p, /test\/gone/, "gone from the active set");
});

// version-moves: PackagePluginRemoveAll
test("removing a plugin in one call: owner only, refused while on; older versions, then uninstall, then the last; a retry finishes", async () => {
  await configure();
  await allOff();
  await switchOn(serverPlugin("whole", { events: ["hourly"], permissions: [] }));
  await hourRun();
  await events(99, 1_500);
  w.exec("INSERT INTO plugin_results (plugin, key, value_json, updated_at) VALUES ('whole', 'site', '{}', 0);");
  const cols = w.query("SELECT name FROM pragma_table_info('packages')").map((c) => c.name);
  const older = (v, status) => cols.map((c) => (c === "version" ? `'${v}'` : c === "stopped" ? "0" : c === "status" ? `'${status}'` : c)).join(", ");
  w.exec(`INSERT INTO packages (${cols.join(", ")}) SELECT ${older("0.9.0", "previous")} FROM packages WHERE id = 'test/whole';`);
  const path = "/api/v1/packages/plugins/test/whole";
  const count = () => w.query("SELECT count(*) n FROM packages WHERE id = 'test/whole'")[0].n;
  await ownerOnly("DELETE", path);
  const on = await call("DELETE", path);
  assert.equal(on.status, 409, "switched on");
  assert.match(on.text, /package\.in_use/);
  assert.equal(count(), 2, "nothing deleted while on");
  assert.equal((await call("PUT", "/api/v1/plugins/whole", { enabled: false, ...CF })).status, 204);
  await configure({ mode: "throw" });
  const silent = await call("DELETE", path);
  assert.equal(silent.status, 503, "no answer to uninstall");
  assert.equal(silent.json.error, "plugin.uninstall_unanswered", "not in_use: the same call again retries");
  assert.equal(count(), 1, "the older version went, the last one stays");
  await seen();
  // Switched on again in another tab while uninstall runs: the data is gone, the last version
  // stays, and the answer says so instead of a bare in_use.
  await configure({ onUninstall: "UPDATE plugins SET enabled = 1 WHERE id = 'whole'" });
  const raced = await call("DELETE", path);
  assert.equal(raced.status, 409, raced.text);
  assert.equal(raced.json.error, "plugin.removal_interrupted");
  assert.equal(count(), 1, "the last version stays while on");
  assert.equal(rows("plugin_results", "whole") + rows("plugin_dispatch", "whole"), 0, "its data went with the uninstall");
  assert.equal((await call("PUT", "/api/v1/plugins/whole", { enabled: false, ...CF })).status, 204);
  await seen();
  await configure();
  const done = await call("DELETE", path);
  assert.equal(done.status, 200, done.text);
  assert.ok((await events(1)).events.some((e) => e.kind === "uninstall" && e.plugin === "whole"), "the final delete sends uninstall");
  assert.equal(count(), 0);
  assert.equal(rows("plugin_results", "whole") + rows("plugin_dispatch", "whole"), 0, "results and install state forgotten");
  assert.doesNotMatch(w.query("SELECT coalesce(plugin_packages, '') p FROM site")[0].p, /test\/whole/);
  assert.equal((await call("DELETE", path)).status, 404, "gone: nothing left to remove");
});
