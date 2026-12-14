// The plugin Worker's deploy (crates/worker/js/update-jobs*.mjs, jobs-api.mjs) without a Worker:
// a fake Cloudflare API, R2 bucket and JOBS binding. What it proves: the token never reaches a
// log line, the updater's lease and running update refuse it, a JOBS-less blog gets the D1, the
// Worker and the binding, an existing one only re-uploads, only parts whose package is gone get
// `uninstall` (a switched-off one keeps its data), a failure after a write is `partial` with what
// was done, the upload is plugin-worker/modules.mjs's module list, the lease is taken before the
// reads and re-checked before each write, and hung uninstalls stop at their budget.
import assert from "node:assert/strict";
import { afterEach, beforeEach, test } from "node:test";

import { context, handle } from "../../crates/worker/js/jobs-api.mjs";
import { moduleList } from "../../crates/worker/js/plugin-modules.mjs";
import { blogPatch, jobsNames } from "../../crates/worker/js/update-jobs-cf.mjs";
import { deployJobs, splitParts } from "../../crates/worker/js/update-jobs.mjs";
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
function fakeJobs(info, { failInfo = false, failUninstall = false, hang = false, during } = {}) {
  const calls = [];
  return {
    calls,
    async info() {
      if (failInfo) throw new Error("down");
      return info;
    },
    async uninstall(event, api) {
      order.push(`uninstall ${event.plugin}`);
      during?.(event);
      if (hang) return new Promise(() => {});
      calls.push({ event, log: await api.call({ op: "log", level: "info", code: "bye" }), other: await api.call({ op: "posts.list" }) });
      if (failUninstall) throw new Error(`boom ${TOKEN}`);
      return { outcome: "ok", fetches: 0, calls: 1 };
    },
  };
}

// `order`: every Cloudflare call and every `uninstall`, in one log, in the order they ran.
let requests, lines, saved, answers, order, onCall;
beforeEach(() => {
  requests = [];
  order = [];
  onCall = {};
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
    order.push(key);
    onCall[key]?.();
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

const env = (extra = {}) => ({ MEDIA: fakeBucket(), CF_ACCOUNT_ID: ACCOUNT, CF_SCRIPT_NAME: "blog", ...extra });
const input = (parts, fields = { token: TOKEN }, known = []) => ({ request_id: "r1", fields, parts, known, runtime: "<runtime.mjs>", site: { url: "https://b.test", lang: "en" }, test: { base: BASE } });
const keys = () => requests.map((r) => r.key);
/** The two calls Rust makes: the lease first (its reads of D1 run under it), then the deploy. */
async function deploy(inp, e) {
  const taken = await handle({ op: "lease", request_id: inp.request_id }, e);
  if (taken.error) return taken;
  return handle({ ...inp, op: "deploy", lease: taken.body.lease }, e);
}
/** Another holder takes the updater's lease, as one would after this deploy's lease expired. */
const steal = (e) => e.MEDIA.objs.set(LEASE_KEY, { etag: "stolen", text: JSON.stringify({ holder: "other", expires_at: Date.now() + 60_000 }) });
const noToken = () => {
  for (const l of lines) assert.ok(!l.includes(TOKEN), `a log line held the token: ${l}`);
};

test("a blog without JOBS gets the D1, the Worker without an address, then the binding", async () => {
  const e = env();
  const out = await deploy(input([part("a")]), e);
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

// What anonymity mode sends, written out here so a wrong constant in the module fails.
const LOGS_OFF = { logpush: false, observability: { enabled: false, logs: { enabled: false, invocation_logs: false }, traces: { enabled: false } } };
const D1_LISTED = [200, [{ name: "blog-jobs-old", uuid: "99999999-2222-3333-4444-555555555555" }, { name: "blog-jobs", uuid: DB_ID }]];
const at = (name, installed = "1.0.0") => ({ name, version: "1.0.0", installed });

test("a blog with JOBS only re-uploads; only parts whose package is gone get uninstall", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  // "off": switched off, its package still installed (known); "deleted": its package is gone,
  // but the delete route already sent its uninstall (no install state left).
  const plugins = [at("a"), at("old"), at("broken"), at("off"), { name: "deleted", version: "1.0.0" }];
  // "kept": switched off, so the runtime lists it in `stale`, as off-on.test.mjs models it; its
  // package is still installed (known), so it keeps its data.
  const stale = [{ name: "gone", installed: "0.9.0" }, { name: "kept", installed: "1.0.0" }];
  const jobs = fakeJobs({ api: 1, plugins, stale });
  const broken = part("broken", { entry: "server/missing.mjs" });
  const out = await deploy(input([part("a"), broken], undefined, ["off", "kept"]), env({ JOBS: jobs }));
  assert.equal(out.body.created, false);
  assert.deepEqual(out.body.skipped, [{ name: "broken", reason: "plugin.bundle_entry:broken" }]);
  assert.deepEqual(keys(), ["GET /workers/scripts/blog/secrets", "GET /workers/scripts/blog/settings", "GET /d1/database", "PUT /workers/scripts/blog-jobs"]);
  assert.equal(JSON.parse(requests[3].body[0].text).bindings[0].id, DB_ID, "the D1 named exactly");
  assert.deepEqual(jobs.calls.map((c) => c.event.plugin), ["gone", "old"], "not a, broken (on), off, kept (known) nor deleted (no install state)");
  const put = order.indexOf("PUT /workers/scripts/blog-jobs");
  const sent = ["uninstall gone", "uninstall old"].map((k) => order.indexOf(k));
  assert.ok(put >= 0 && sent.every((i) => i >= 0 && i < put), `uninstall runs before the upload: ${order.join(" | ")}`);
  const c = jobs.calls[0];
  assert.deepEqual([c.event.kind, c.event.v, c.event.site], ["uninstall", 1, { url: "https://b.test", lang: "en" }]);
  assert.deepEqual([c.log, c.other], [{ result: "done" }, { result: "error", code: "plugin.unavailable" }], "uninstall's handle answers log only");
  noToken();
});

test("a failed info or uninstall is logged and the upload goes on", async () => {
  for (const opts of [{ failInfo: true }, { failUninstall: true }]) {
    requests.length = 0;
    const jobs = fakeJobs({ plugins: [at("old")] }, opts);
    const out = await deploy(input([part("a")]), env({ JOBS: jobs }));
    assert.ok(out.body, JSON.stringify(out));
    assert.ok(keys().includes("PUT /workers/scripts/blog-jobs"));
    assert.ok(lines.some((l) => /plugin\.(jobs_info|uninstall)_failed/.test(l)), lines.join("\n"));
  }
  noToken();
});

test("a held lease or a running update refuses with run_busy and calls nothing", async () => {
  const e = env();
  await e.MEDIA.put(LEASE_KEY, JSON.stringify({ holder: "other", expires_at: Date.now() + 60_000 }));
  assert.equal((await deploy(input([part("a")]), e)).error, "update.run_busy");
  const e2 = env();
  await e2.MEDIA.put(RUN_KEY, JSON.stringify({ id: "x", step: "migrate", status: "running" }));
  assert.equal((await deploy(input([part("a")]), e2)).error, "update.run_busy");
  assert.deepEqual(requests, []);
});

test("token refusals: missing, malformed, rejected; none of them in the detail or a log", async () => {
  assert.equal((await deploy(input([], {}), env())).error, "update.token_missing");
  // The remembered secret is Rust's to hand over (an admin session only): the module is never
  // given it, and refuses an env that carries it.
  for (const name of ["CLOUDFLARE_TOKEN", "UPDATE_TOKEN"]) {
    assert.equal((await handle({ ...input([], {}), op: "deploy" }, env({ [name]: TOKEN }))).error, "internal", name);
  }
  assert.equal((await deploy(input([], { token: "short" }), env())).error, "update.token_invalid");
  answers["GET /workers/scripts/blog/secrets"] = [401, null];
  const out = await deploy(input([part("a")]), env());
  assert.equal(out.error, "update.token_rejected");
  assert.ok(!out.detail.includes(TOKEN), out.detail);
  assert.deepEqual(keys(), ["GET /workers/scripts/blog/secrets"]);
  noToken();
});

test("a pasted token is used over the remembered one", async () => {
  const pasted = "cfut_pasted_token_value_0987654321";
  await deploy(input([part("a")], { token: ` ${pasted} ` }), env({ JOBS: fakeJobs({ plugins: [] }) }));
  assert.ok(requests.length && requests.every((r) => r.auth === `Bearer ${pasted}`));
});

test("a failed upload on a JOBS-less blog never binds JOBS", async () => {
  answers["PUT /workers/scripts/blog-jobs"] = [500, null];
  const out = await deploy(input([part("a")]), env());
  assert.equal(out.error, "update.partial", "the D1 was made first");
  assert.ok(!out.detail.includes(TOKEN), out.detail);
  assert.ok(!keys().some((k) => k.startsWith("PATCH")), keys().join("\n"));
  noToken();
});

test("the binding write uses the list read right before it, and a failed read writes nothing", async () => {
  const fresh = { compatibility_date: "2026-11-01", bindings: [{ type: "r2_bucket", name: "MEDIA", bucket_name: "blog-media" }], tags: [] };
  answers["GET /workers/scripts/blog/settings"] = [defaults("GET /workers/scripts/blog/settings"), [200, fresh]];
  assert.equal((await deploy(input([part("a")]), env())).body?.created, true);
  assert.deepEqual(JSON.parse(requests.at(-1).body[0].text).bindings, [...fresh.bindings, { type: "service", name: "JOBS", service: "blog-jobs" }]);
  requests.length = 0;
  answers["GET /workers/scripts/blog/settings"] = [defaults("GET /workers/scripts/blog/settings"), [500, null], [500, null], [500, null]];
  const out = await deploy(input([part("a")]), env());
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
  // The client gets the same steps, as data: `extra.done`.
  assert.deepEqual(out.extra?.done, list.split(","), JSON.stringify(out));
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
  assert.deepEqual(doneList(await deploy(input([part("a")]), env())), ["d1_created"]);
  fail("POST /workers/scripts/blog-jobs/subdomain");
  assert.deepEqual(doneList(await deploy(input([part("a")]), env())), ["d1_created", "worker_uploaded"]);
  fail("GET /workers/scripts/blog/settings");
  answers["GET /workers/scripts/blog/settings"] = [defaults("GET /workers/scripts/blog/settings"), [500, null]];
  assert.deepEqual(doneList(await deploy(input([part("a")]), env())), ["d1_created", "worker_uploaded", "address_off"]);
  fail("PATCH /workers/scripts/blog/settings", 403);
  assert.deepEqual(doneList(await deploy(input([part("a")]), env())), ["d1_created", "worker_uploaded", "address_off"]);
  // An uninstall that ran counts as done, even a failed one.
  fail("PUT /workers/scripts/blog-jobs");
  answers["GET /d1/database"] = D1_LISTED;
  const jobs = fakeJobs({ plugins: [at("old")] }, { failUninstall: true });
  assert.deepEqual(doneList(await deploy(input([part("a")]), env({ JOBS: jobs }))), ["uninstalled:old"]);
  noToken();
});

test("a Deploy-button blog without the account bindings is told to run blog deploy, with no call", async () => {
  // Seen on real Cloudflare: the button's wrangler.jsonc sets neither var; `blog deploy` adds both.
  const r = await deploy(input([part("a")]), { MEDIA: fakeBucket() });
  assert.equal(r.error, "update.needs_deploy", JSON.stringify(r));
  assert.deepEqual(keys(), []);
  noToken();
});

test("a failure at the first write, or before any, is cloudflare_error as before", async () => {
  answers["POST /d1/database"] = [500, null];
  const first = await deploy(input([part("a")]), env());
  assert.equal(first.error, "update.cloudflare_error", JSON.stringify(first));
  assert.deepEqual(keys().at(-1), "POST /d1/database");
  answers["GET /d1/database"] = D1_LISTED;
  answers["PUT /workers/scripts/blog-jobs"] = [500, null];
  const none = await deploy(input([part("a")]), env({ JOBS: fakeJobs({ plugins: [at("a")] }) }));
  assert.equal(none.error, "update.cloudflare_error", JSON.stringify(none));
  assert.ok(!lines.some((l) => l.includes("plugin.jobs_partial")), lines.join("\n"));
  noToken();
});

test("without the list of plugins still present, nothing is called or uninstalled", async () => {
  const jobs = fakeJobs({ plugins: [at("old")] });
  const { known, ...rest } = input([part("a")]);
  assert.deepEqual(known, []);
  assert.equal((await deploy(rest, env({ JOBS: jobs }))).error, "update.cloudflare_error");
  assert.deepEqual([requests, jobs.calls], [[], []]);
});

test("the module refuses input and bindings it does not list", async () => {
  assert.equal((await handle({ ...input([]), cookie: "x" }, env())).error, "internal");
  assert.equal((await deploy(input([]), env({ DB: {} }))).error, "internal");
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

test("the deploy runs only under the lease taken before its reads: a lost or missing lease uninstalls nothing", async () => {
  const e = env({ JOBS: fakeJobs({ plugins: [at("p")] }) });
  const taken = await handle({ op: "lease", request_id: "A" }, e);
  assert.equal(typeof taken.body?.lease, "string", JSON.stringify(taken));
  // While A reads which plugins are present, B (installing "p") cannot deploy, so "p" gets no install state.
  assert.equal((await deploy(input([part("p")], undefined, ["p"]), e)).error, "update.run_busy");
  // A's lease lost between its reads and its deploy: what it read may be stale, so it stops.
  steal(e);
  const late = await handle({ ...input([], undefined, []), op: "deploy", lease: taken.body.lease }, e);
  assert.equal(late.error, "update.run_busy", JSON.stringify(late));
  assert.equal(JSON.parse(e.MEDIA.objs.get(LEASE_KEY).text).holder, "other", "another's lease is left alone");
  const none = await handle({ ...input([], undefined, []), op: "deploy" }, env({ JOBS: e.JOBS }));
  assert.equal(none.error, "update.cloudflare_error", "a deploy without a lease is refused");
  assert.deepEqual([requests, e.JOBS.calls], [[], []]);
  const dropped = env();
  const held = await handle({ op: "lease", request_id: "A" }, dropped);
  assert.deepEqual(await handle({ op: "drop", lease: held.body.lease }, dropped), { body: {} });
  assert.equal(JSON.parse(dropped.MEDIA.objs.get(LEASE_KEY).text).expires_at, 0, "Rust gives it back when its reads fail");
});

test("hung uninstalls stop at the budget, well inside the lease; the rest wait for the next deploy, logged", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  const names = Array.from({ length: 11 }, (_, i) => `old${String(i).padStart(2, "0")}`);
  const jobs = fakeJobs({ plugins: names.map((n) => at(n)) }, { hang: true });
  const e = env({ JOBS: jobs });
  const inp = input([part("a")]);
  const taken = await handle({ op: "lease", request_id: inp.request_id }, e);
  // A fake clock: each uninstall takes 50 ms of it, so the count never depends on the machine.
  let t = Date.now();
  jobs.uninstall = ((sent) => (event, api) => ((t += 50), sent(event, api)))(jobs.uninstall);
  const c = { ...context({ ...inp, lease: taken.body.lease }, e), limits: { rpcMs: 50, uninstallMs: 120 }, clock: () => t };
  const out = await deployJobs(c);
  const sent = order.filter((k) => k.startsWith("uninstall "));
  assert.deepEqual(sent, ["uninstall old00", "uninstall old01"], "only what fits the budget is sent");
  assert.ok(lines.some((l) => l.includes(`plugin.uninstall_deferred plugins=${names.slice(2).join(",")}`)), lines.join("\n"));
  assert.ok(out.body, JSON.stringify(out));
  assert.equal(order.at(-1), "PUT /workers/scripts/blog-jobs");
});

test("a lease lost before the upload stops it: run_busy before any write, partial after one", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  const e = env({ JOBS: fakeJobs({ plugins: [] }) });
  onCall["GET /d1/database"] = () => steal(e);
  assert.equal((await deploy(input([part("a")]), e)).error, "update.run_busy");
  assert.ok(!keys().some((k) => k.startsWith("PUT")), keys().join("\n"));
  requests.length = 0;
  onCall = {};
  const e2 = env({ JOBS: fakeJobs({ plugins: [at("old")] }, { during: () => steal(e2) }) });
  assert.deepEqual(doneList(await deploy(input([part("a")]), e2)), ["uninstalled:old"]);
  assert.ok(!keys().some((k) => k.startsWith("PUT")), keys().join("\n"));
  noToken();
});

test("a lease lost before the binding write stops it: partial, no PATCH", async () => {
  const e = env();
  onCall["POST /workers/scripts/blog-jobs/subdomain"] = () => steal(e);
  assert.deepEqual(doneList(await deploy(input([part("a")]), e)), ["d1_created", "worker_uploaded", "address_off"]);
  assert.ok(!keys().some((k) => k.startsWith("PATCH")), keys().join("\n"));
  noToken();
});

test("uninstalls start only with their whole budget left on the lease: near its end, none is sent", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  const e = env({ JOBS: fakeJobs({ plugins: [at("old")] }) });
  const inp = input([part("a")]);
  const taken = await handle({ op: "lease", request_id: inp.request_id }, e);
  // 70 s left: past the first check (15 s), short of the 60 s budget plus the upload's 15 s.
  const lease = e.MEDIA.objs.get(LEASE_KEY);
  lease.text = JSON.stringify({ ...JSON.parse(lease.text), expires_at: Date.now() + 70_000 });
  const out = await handle({ ...inp, op: "deploy", lease: taken.body.lease }, e);
  assert.equal(out.error, "update.run_busy", JSON.stringify(out));
  assert.match(out.detail, /before the uninstalls/);
  assert.ok(!order.some((k) => k.startsWith("uninstall ")), order.join("\n"));
  assert.ok(!keys().some((k) => k.startsWith("PUT")), keys().join("\n"));
  noToken();
});

test("a lease stolen during one uninstall sends no further one: partial with what was sent", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  const e = env({ JOBS: fakeJobs({ plugins: [at("old1"), at("old2"), at("old3")] }, { during: () => steal(e) }) });
  const out = await deploy(input([part("a")]), e);
  assert.deepEqual(doneList(out), ["uninstalled:old1"]);
  assert.deepEqual(order.filter((k) => k.startsWith("uninstall ")), ["uninstall old1"]);
  assert.ok(!keys().some((k) => k.startsWith("PUT")), keys().join("\n"));
  noToken();
});

test("a deploy answers the lines leaving parts logged during uninstall; a bad level is left out", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  const jobs = fakeJobs({ api: 1, plugins: [], stale: [{ name: "gone", installed: "1.0.0" }] });
  const out = await deploy(input([part("a")]), env({ JOBS: jobs }));
  assert.ok(out.body, JSON.stringify(out));
  assert.deepEqual(out.logs, [{ plugin: "gone", level: "info", entry: "bye" }]);
  const odd = { ...fakeJobs({ api: 1, plugins: [], stale: [{ name: "gone", installed: "1.0.0" }] }) };
  odd.uninstall = async (_event, api) => (await api.call({ op: "log", level: "loud", code: "x" }), { outcome: "ok", fetches: 0, calls: 1 });
  assert.deepEqual((await deploy(input([part("a")]), env({ JOBS: odd }))).logs, []);
});

test("anonymity mode turns the plugin Worker's logs and traces off after each upload; off sends nothing", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  const off = await deploy(input([part("a")]), env({ JOBS: fakeJobs({ api: 1, plugins: [] }) }));
  assert.ok(off.body, JSON.stringify(off));
  assert.ok(!keys().some((k) => k.endsWith("/script-settings")), keys().join(" | "));
  const plain = JSON.parse(requests.find((r) => r.key === "PUT /workers/scripts/blog-jobs").body[0].text);
  assert.ok(!("logpush" in plain) && !("observability" in plain), "mode off: the upload leaves logs as they are");
  requests.length = 0;
  const on = await deploy({ ...input([part("a")]), anonymous: true }, env({ JOBS: fakeJobs({ api: 1, plugins: [] }) }));
  assert.ok(on.body, JSON.stringify(on));
  assert.deepEqual(keys().slice(-2), ["PUT /workers/scripts/blog-jobs", "PATCH /workers/scripts/blog-jobs/script-settings"]);
  assert.deepEqual(requests.at(-1).body, LOGS_OFF);
  const meta = JSON.parse(requests.at(-2).body[0].text);
  assert.deepEqual([meta.logpush, meta.observability], [LOGS_OFF.logpush, LOGS_OFF.observability], "the upload has logs off already");
  noToken();
});

test("anonymity mode, the logs PATCH refused: update.partial after the upload; a rerun finishes", async () => {
  answers["GET /d1/database"] = D1_LISTED;
  answers["PATCH /workers/scripts/blog-jobs/script-settings"] = [500, null];
  const inp = { ...input([part("a")]), anonymous: true };
  const e = env({ JOBS: fakeJobs({ api: 1, plugins: [] }) });
  const failed = await deploy(inp, e);
  assert.equal(failed.error, "update.partial", JSON.stringify(failed));
  assert.deepEqual(failed.extra.done, ["worker_uploaded"]);
  delete answers["PATCH /workers/scripts/blog-jobs/script-settings"];
  const again = await deploy(inp, e);
  assert.ok(again.body, JSON.stringify(again));
  assert.equal(keys().filter((k) => k.endsWith("/script-settings")).length, 2);
  noToken();
});
