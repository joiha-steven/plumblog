// The plugin Worker's deploy (crates/worker/js/update-jobs*.mjs, jobs-api.mjs) without a Worker:
// a fake Cloudflare API, R2 bucket and JOBS binding. What it proves: the token never reaches a
// log line, the updater's lease and running update refuse it, a JOBS-less blog gets the D1, the
// Worker and the binding, an existing one only re-uploads, only parts whose package is gone get
// `uninstall` (a switched-off one keeps its data), a failure after a write is `partial` with what
// was done, and the upload is plugin-worker/modules.mjs's module list.
import assert from "node:assert/strict";
import { afterEach, beforeEach, test } from "node:test";

import { handle } from "../../crates/worker/js/jobs-api.mjs";
import { moduleList } from "../../crates/worker/js/plugin-modules.mjs";
import { blogPatch, jobsNames } from "../../crates/worker/js/update-jobs-cf.mjs";
import { splitParts } from "../../crates/worker/js/update-jobs.mjs";
import { LEASE_KEY, RUN_KEY } from "../../crates/worker/js/update-state.mjs";

const TOKEN = "cfut_secret_token_value_1234567890";
const ACCOUNT = "0123456789abcdef0123456789abcdef";
const BASE = "http://127.0.0.1:9";
const CF = `${BASE}/client/v4/accounts/${ACCOUNT}`;
const DB_ID = "11111111-2222-3333-4444-555555555555";
const part = (name, extra = {}) => ({
  name,
  version: "1.0.0",
  entry: "server/index.mjs",
  hosts: [],
  files: [{ path: "server/index.mjs", content: `export default async () => "${name}";\n` }],
  ...extra,
});

/** An R2 bucket with etags and `onlyIf`, as io.test.mjs's. */
function fakeBucket() {
  const objs = new Map();
  let n = 0;
  return {
    objs,
    async get(key) {
      const o = objs.get(key);
      return o ? { etag: o.etag, text: async () => o.text } : null;
    },
    async put(key, text, { onlyIf } = {}) {
      const cur = objs.get(key);
      if (onlyIf instanceof Headers ? cur !== undefined : onlyIf && cur?.etag !== onlyIf.etagMatches) return null;
      const o = { etag: `e${++n}`, text };
      objs.set(key, o);
      return { etag: o.etag };
    },
  };
}

/** The plugin Worker over RPC: `info()` as the runtime answers it; each `uninstall` recorded. */
function fakeJobs(info, { failInfo = false, failUninstall = false } = {}) {
  const calls = [];
  return {
    calls,
    async info() {
      if (failInfo) throw new Error("down");
      return info;
    },
    async uninstall(event, api) {
      calls.push({ event, log: await api.call({ op: "log", level: "info", code: "bye" }), other: await api.call({ op: "posts.list" }) });
      if (failUninstall) throw new Error(`boom ${TOKEN}`);
      return { outcome: "ok", fetches: 0, calls: 1 };
    },
  };
}

let requests, lines, saved, answers;
beforeEach(() => {
  requests = [];
  lines = [];
  answers = {};
  saved = { fetch: globalThis.fetch, log: console.log, error: console.error };
  console.log = (...a) => lines.push(a.join(" "));
  console.error = (...a) => lines.push(a.join(" "));
  globalThis.fetch = async (url, init) => {
    const u = new URL(url);
    const key = `${init.method} ${u.pathname.replace(`/client/v4/accounts/${ACCOUNT}`, "")}`;
    const body = init.body instanceof FormData ? await formParts(init.body) : init.body ? JSON.parse(init.body) : null;
    requests.push({ key, search: u.search, auth: init.headers.authorization, body });
    // An answer list is used once per call, in order, then the default.
    const a = answers[key];
    const [status, result] = (Array.isArray(a?.[0]) ? a.shift() : a) ?? defaults(key);
    return new Response(JSON.stringify({ success: status < 300, result, errors: status < 300 ? [] : [{ code: 7000, message: `no ${TOKEN}` }] }), { status });
  };
});
afterEach(() => {
  globalThis.fetch = saved.fetch;
  console.log = saved.log;
  console.error = saved.error;
});

async function formParts(form) {
  const out = [];
  for (const [name, v] of form.entries()) out.push({ name, type: v.type, text: await v.text() });
  return out;
}

function defaults(key) {
  if (key === "GET /workers/scripts/blog/settings") {
    const bindings = [
      { type: "d1", name: "DB", id: "blog-db" },
      { type: "secret_text", name: "UPDATE_TOKEN" },
      { type: "plain_text", name: "CF_SCRIPT_NAME", text: "blog" },
    ];
    return [200, { compatibility_date: "2026-11-01", bindings, tags: ["mine"] }];
  }
  if (key === "GET /d1/database") return [200, [{ name: "blog-jobs-old", uuid: "99999999-2222-3333-4444-555555555555" }]];
  if (key === "POST /d1/database") return [200, { uuid: DB_ID, name: "blog-jobs" }];
  return [200, {}];
}

const env = (extra = {}) => ({ MEDIA: fakeBucket(), CF_ACCOUNT_ID: ACCOUNT, CF_SCRIPT_NAME: "blog", UPDATE_TOKEN: TOKEN, ...extra });
const input = (parts, fields = {}, known = []) => ({ request_id: "r1", fields, parts, known, runtime: "<runtime.mjs>", site: { url: "https://b.test", lang: "en" }, test: { base: BASE } });
const keys = () => requests.map((r) => r.key);
const noToken = () => {
  for (const l of lines) assert.ok(!l.includes(TOKEN), `a log line held the token: ${l}`);
};

test("a blog without JOBS gets the D1, the Worker without an address, then the binding", async () => {
  const e = env();
  const out = await handle(input([part("a")]), e);
  assert.deepEqual(out.body, { parts: [{ name: "a", version: "1.0.0" }], skipped: [], created: true }, JSON.stringify(out));
  assert.deepEqual(keys(), [
    "GET /workers/scripts/blog/secrets",
    "GET /workers/scripts/blog/settings",
    "GET /d1/database",
    "POST /d1/database",
    "PUT /workers/scripts/blog-jobs",
    "POST /workers/scripts/blog-jobs/subdomain",
    "GET /workers/scripts/blog/settings",
    "PATCH /workers/scripts/blog/settings",
  ]);
  assert.ok(requests.every((r) => r.auth === `Bearer ${TOKEN}`));
  assert.deepEqual(requests[3].body, { name: "blog-jobs" }, "a substring match is not the D1");
  const [meta, ...modules] = requests[4].body;
  assert.deepEqual(JSON.parse(meta.text), { main_module: "index.mjs", compatibility_date: "2026-11-01", bindings: [{ type: "d1", name: "DB", id: DB_ID }], tags: ["plumblog:blog"] });
  const want = moduleList("<runtime.mjs>", [part("a")]);
  assert.deepEqual(modules.map((m) => [m.name, m.text, m.type]), want.map((m) => [m.name, m.content, "application/javascript+module"]));
  assert.deepEqual(requests[5].body, { enabled: false });
  const patch = JSON.parse(requests[7].body[0].text);
  assert.deepEqual(patch.keep_bindings, ["secret_text", "secret_key"]);
  assert.deepEqual(patch.tags, ["mine", "plumblog:blog"]);
  assert.ok(!patch.bindings.some((b) => b.type === "secret_text"), "secrets are kept by type, never re-sent");
  assert.deepEqual(patch.bindings.at(-1), { type: "service", name: "JOBS", service: "blog-jobs" });
  assert.equal(JSON.parse(e.MEDIA.objs.get(LEASE_KEY).text).expires_at, 0, "the lease is given back");
  noToken();
});

const D1_LISTED = [200, [{ name: "blog-jobs-old", uuid: "99999999-2222-3333-4444-555555555555" }, { name: "blog-jobs", uuid: DB_ID }]];
const at = (name, installed = "1.0.0") => ({ name, version: "1.0.0", installed });

test("a blog with JOBS only re-uploads; only parts whose package is gone get uninstall", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  // "off": switched off, its package still installed (known); "deleted": its package is gone,
  // but the delete route already sent its uninstall (no install state left).
  const plugins = [at("a"), at("old"), at("broken"), at("off"), { name: "deleted", version: "1.0.0" }];
  const jobs = fakeJobs({ api: 1, plugins, stale: [{ name: "gone", installed: "0.9.0" }] });
  const broken = part("broken", { entry: "server/missing.mjs" });
  const out = await handle(input([part("a"), broken], {}, ["off"]), env({ JOBS: jobs }));
  assert.equal(out.body.created, false);
  assert.deepEqual(out.body.skipped, [{ name: "broken", reason: "plugin.bundle_entry:broken" }]);
  assert.deepEqual(keys(), ["GET /workers/scripts/blog/secrets", "GET /workers/scripts/blog/settings", "GET /d1/database", "PUT /workers/scripts/blog-jobs"]);
  assert.equal(JSON.parse(requests[3].body[0].text).bindings[0].id, DB_ID, "the D1 named exactly");
  assert.deepEqual(jobs.calls.map((c) => c.event.plugin), ["gone", "old"], "not a, broken (on), off (known) nor deleted (no install state)");
  const c = jobs.calls[0];
  assert.deepEqual([c.event.kind, c.event.v, c.event.site], ["uninstall", 1, { url: "https://b.test", lang: "en" }]);
  assert.deepEqual([c.log, c.other], [{ result: "done" }, { result: "error", code: "plugin.unavailable" }], "uninstall's handle answers log only");
  noToken();
});

test("a failed info or uninstall is logged and the upload goes on", async () => {
  for (const opts of [{ failInfo: true }, { failUninstall: true }]) {
    requests.length = 0;
    const jobs = fakeJobs({ plugins: [at("old")] }, opts);
    const out = await handle(input([part("a")]), env({ JOBS: jobs }));
    assert.ok(out.body, JSON.stringify(out));
    assert.ok(keys().includes("PUT /workers/scripts/blog-jobs"));
    assert.ok(lines.some((l) => /plugin\.(jobs_info|uninstall)_failed/.test(l)), lines.join("\n"));
  }
  noToken();
});

test("a held lease or a running update refuses with run_busy and calls nothing", async () => {
  const e = env();
  await e.MEDIA.put(LEASE_KEY, JSON.stringify({ holder: "other", expires_at: Date.now() + 60_000 }));
  assert.equal((await handle(input([part("a")]), e)).error, "update.run_busy");
  const e2 = env();
  await e2.MEDIA.put(RUN_KEY, JSON.stringify({ id: "x", step: "migrate", status: "running" }));
  assert.equal((await handle(input([part("a")]), e2)).error, "update.run_busy");
  assert.deepEqual(requests, []);
});

test("token refusals: missing, malformed, rejected; none of them in the detail or a log", async () => {
  assert.equal((await handle(input([]), env({ UPDATE_TOKEN: "" }))).error, "update.token_missing");
  assert.equal((await handle(input([], { token: "short" }), env())).error, "update.token_invalid");
  answers["GET /workers/scripts/blog/secrets"] = [401, null];
  const out = await handle(input([part("a")]), env());
  assert.equal(out.error, "update.token_rejected");
  assert.ok(!out.detail.includes(TOKEN), out.detail);
  assert.deepEqual(keys(), ["GET /workers/scripts/blog/secrets"]);
  noToken();
});

test("a pasted token is used over the remembered one", async () => {
  const pasted = "cfut_pasted_token_value_0987654321";
  await handle(input([part("a")], { token: ` ${pasted} ` }), env({ JOBS: fakeJobs({ plugins: [] }) }));
  assert.ok(requests.length && requests.every((r) => r.auth === `Bearer ${pasted}`));
});

test("a failed upload on a JOBS-less blog never binds JOBS", async () => {
  answers["PUT /workers/scripts/blog-jobs"] = [500, null];
  const out = await handle(input([part("a")]), env());
  assert.equal(out.error, "update.partial", "the D1 was made first");
  assert.ok(!out.detail.includes(TOKEN), out.detail);
  assert.ok(!keys().some((k) => k.startsWith("PATCH")), keys().join("\n"));
  noToken();
});

test("the binding write uses the list read right before it, and a failed read writes nothing", async () => {
  const fresh = { compatibility_date: "2026-11-01", bindings: [{ type: "r2_bucket", name: "MEDIA", bucket_name: "blog-media" }], tags: [] };
  answers["GET /workers/scripts/blog/settings"] = [defaults("GET /workers/scripts/blog/settings"), [200, fresh]];
  assert.equal((await handle(input([part("a")]), env())).body?.created, true);
  assert.deepEqual(JSON.parse(requests.at(-1).body[0].text).bindings, [...fresh.bindings, { type: "service", name: "JOBS", service: "blog-jobs" }]);
  requests.length = 0;
  answers["GET /workers/scripts/blog/settings"] = [defaults("GET /workers/scripts/blog/settings"), [500, null], [500, null], [500, null]];
  const out = await handle(input([part("a")]), env());
  assert.equal(out.error, "update.partial");
  assert.ok(!keys().some((k) => k.startsWith("PATCH")), keys().join("\n"));
  noToken();
});

/** The `done=` list of a partial answer, checked against the log line that carries it. */
function doneList(out) {
  assert.equal(out.error, "update.partial", JSON.stringify(out));
  assert.ok(!out.detail.includes(TOKEN), out.detail);
  const list = /^done=(\S*) /.exec(out.detail)?.[1];
  assert.ok(lines.some((l) => l.includes(`plugin.jobs_partial done=${list} `)), lines.join("\n"));
  return list.split(",");
}

test("a failure after a write is partial and lists what was done, in order", async () => {
  const fail = (key, status = 500) => {
    requests.length = 0;
    lines.length = 0;
    for (const k of Object.keys(answers)) delete answers[k];
    answers[key] = [status, null];
  };
  fail("PUT /workers/scripts/blog-jobs");
  assert.deepEqual(doneList(await handle(input([part("a")]), env())), ["d1_created"]);
  fail("POST /workers/scripts/blog-jobs/subdomain");
  assert.deepEqual(doneList(await handle(input([part("a")]), env())), ["d1_created", "worker_uploaded"]);
  fail("GET /workers/scripts/blog/settings");
  answers["GET /workers/scripts/blog/settings"] = [defaults("GET /workers/scripts/blog/settings"), [500, null]];
  assert.deepEqual(doneList(await handle(input([part("a")]), env())), ["d1_created", "worker_uploaded", "address_off"]);
  fail("PATCH /workers/scripts/blog/settings", 403);
  assert.deepEqual(doneList(await handle(input([part("a")]), env())), ["d1_created", "worker_uploaded", "address_off"]);
  // An uninstall that ran counts as done, even a failed one.
  fail("PUT /workers/scripts/blog-jobs");
  answers["GET /d1/database"] = D1_LISTED;
  const jobs = fakeJobs({ plugins: [at("old")] }, { failUninstall: true });
  assert.deepEqual(doneList(await handle(input([part("a")]), env({ JOBS: jobs }))), ["uninstalled:old"]);
  noToken();
});

test("a failure at the first write, or before any, is cloudflare_error as before", async () => {
  answers["POST /d1/database"] = [500, null];
  const first = await handle(input([part("a")]), env());
  assert.equal(first.error, "update.cloudflare_error", JSON.stringify(first));
  assert.deepEqual(keys().at(-1), "POST /d1/database");
  answers["GET /d1/database"] = D1_LISTED;
  answers["PUT /workers/scripts/blog-jobs"] = [500, null];
  const none = await handle(input([part("a")]), env({ JOBS: fakeJobs({ plugins: [at("a")] }) }));
  assert.equal(none.error, "update.cloudflare_error", JSON.stringify(none));
  assert.ok(!lines.some((l) => l.includes("plugin.jobs_partial")), lines.join("\n"));
  noToken();
});

test("without the list of plugins still present, nothing is called or uninstalled", async () => {
  const jobs = fakeJobs({ plugins: [at("old")] });
  const { known, ...rest } = input([part("a")]);
  assert.deepEqual(known, []);
  assert.equal((await handle(rest, env({ JOBS: jobs }))).error, "update.cloudflare_error");
  assert.deepEqual([requests, jobs.calls], [[], []]);
});

test("the module refuses input and bindings it does not list", async () => {
  assert.equal((await handle({ ...input([]), cookie: "x" }, env())).error, "internal");
  assert.equal((await handle(input([]), env({ DB: {} }))).error, "internal");
  assert.deepEqual(requests, []);
});

test("parts split one by one: a bad or repeated part is left out, the rest stays", () => {
  const { ok, skipped } = splitParts([part("a"), part("a"), part("B"), part("c", { files: [{ path: "x.mjs", content: "" }] }), part("d")]);
  assert.deepEqual(ok.map((p) => p.name), ["a", "d"]);
  assert.deepEqual(skipped.map((s) => s.reason), ["plugin.bundle_name:a", "plugin.bundle_name:B", "plugin.bundle_path:c"]);
  assert.deepEqual(jobsNames("blog"), { worker: "blog-jobs", d1: "blog-jobs", tag: "plumblog:blog" });
  const p = blogPatch({ bindings: [{ type: "service", name: "JOBS", service: "x" }], tags: ["plumblog:blog"] }, jobsNames("blog"));
  assert.deepEqual(p.bindings, [{ type: "service", name: "JOBS", service: "blog-jobs" }]);
  assert.deepEqual(p.tags, ["plumblog:blog"]);
});
