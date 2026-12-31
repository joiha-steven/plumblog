// The module behind "Turn on the bot check" (issue #954), in-process against the fake Cloudflare:
// how a Worker without its account and script finds itself (update-site.mjs), and which widget,
// host and secret update-turnstile.mjs writes, in which order, with a stop after each write and
// a second press. The route itself, with a comment accepted at the end, is turnstile-admin.test.mjs.

import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import { after, before, beforeEach, test } from "node:test";

import { handle } from "../../crates/worker/js/update-api.mjs";
import { LEASE_KEY, RUN_KEY } from "../../crates/worker/js/update-state.mjs";
import { startFake } from "./fake-update.mjs";

const ACCOUNT = "0".repeat(32);
const OTHER = "a".repeat(32);
const VERSION = "0ba5e000-0000-4000-8000-000000000001";
const ELSE = "0e15e000-0000-4000-8000-00000000000e";
// Test values, accepted only by the fake.
const TOKEN = `cfut_${randomBytes(24).toString("hex")}`;
const HOST = "myblog.someone.workers.dev";
const SCRIPT = "myblog";
const NAME = `plumblog-${SCRIPT}`;
const A = `/client/v4/accounts/${ACCOUNT}`;
const W = `${A}/challenges/widgets`;

let fake, cf, bucket;
/** What the wasm keeps: the stored site key, and the secret the running version holds. */
let blog;
const said = [];

/** An R2 bucket in memory, with the etag conditions the lease uses. */
function memoryBucket() {
  const m = new Map();
  let n = 0;
  return {
    m,
    get: async (k) => (m.has(k) ? { etag: m.get(k).etag, text: async () => m.get(k).text } : null),
    head: async (k) => (m.has(k) ? {} : null),
    async put(k, text, { onlyIf } = {}) {
      const now = m.get(k)?.etag ?? null;
      if (onlyIf instanceof Headers ? now !== null : onlyIf && onlyIf.etagMatches !== now) return null;
      m.set(k, { text, etag: `e${++n}` });
      return { etag: `e${n}` };
    },
  };
}

before(async () => {
  fake = await startFake();
  cf = fake.state.cf;
});
after(async () => fake?.close());
beforeEach(() => {
  bucket = memoryBucket();
  blog = { siteKey: "", heldSecret: "" };
  Object.assign(cf, { token: TOKEN, account: ACCOUNT, script: SCRIPT, secrets: { CLOUDFLARE_TOKEN: TOKEN }, tokens: {}, widgets: [], scripts: { [`${ACCOUNT}/${SCRIPT}`]: [VERSION, ELSE] }, versions: [], deployments: [] });
  for (const k of ["accounts", "noAccounts", "scriptsDown", "noTurnstile", "failWidget", "failSecretPut"]) delete cf[k];
  fake.calls.length = 0;
  order.length = 0;
});

/** The one statement the module may run: the stored site key goes before another widget's secret comes. */
const DB = {
  prepare: (sql) => ({
    run: async () => {
      assert.equal(sql, "DELETE FROM settings WHERE key = 'turnstile_site_key'");
      order.push("DELETE site key");
      blog.siteKey = "";
    },
  }),
};
const order = [];

/** Runs `work` with every call `match(method, path)` picks answered by `reply()` instead. */
async function answering(match, reply, work) {
  const real = globalThis.fetch;
  globalThis.fetch = async (url, init) => (match(init?.method ?? "GET", new URL(url).pathname) ? reply(url, init) : real(url, init));
  try {
    return await work();
  } finally {
    globalThis.fetch = real;
  }
}

/** One call of the module as the wasm makes it; `env` names nothing unless a test does. */
async function run(route, { fields = {}, env = {}, host = HOST, version = VERSION, token = TOKEN } = {}) {
  const input = { route, request_id: randomBytes(4).toString("hex"), fields, running: { version: "0.1.5", version_id: version }, host, test: { base: fake.url }, needed: [] };
  if (route === "turnstile") Object.assign(input, { site_key: blog.siteKey, held_secret: blog.heldSecret });
  const errors = [];
  const { error, log } = console;
  console.error = (...a) => errors.push(a.join(" "));
  console.log = () => {};
  try {
    const out = await handle(input, { MEDIA: bucket, DB, ...(token ? { CLOUDFLARE_TOKEN: token } : {}), ...env });
    said.push(JSON.stringify(out.site_key ? { ...out, site_key: "k" } : out), ...errors);
    return out;
  } finally {
    Object.assign(console, { error, log });
  }
}
/** A press, then what the wasm does after a success: the site key, last. `stored: false`: that write failed. */
async function press({ stored = true, live = true, ...opts } = {}) {
  const out = await run("turnstile", opts);
  if (!out.error && stored) blog.siteKey = out.site_key;
  // Cloudflare deployed the secret: the next request runs with it.
  if (live) blog.heldSecret = cf.secrets.TURNSTILE_SECRET ?? blog.heldSecret;
  return out;
}
const writes = () => fake.calls.filter((c) => c.method !== "GET").map((c) => `${c.method} ${c.path}`);
const PUT_SECRET = `PUT ${A}/workers/scripts/${SCRIPT}/secrets`;
/** The one rule that must never break: the site key and the secret are the same widget's. */
function paired() {
  const w = cf.widgets.find((x) => x.sitekey === blog.siteKey);
  assert.ok(w, "the stored site key is a widget of this account");
  assert.equal(cf.secrets.TURNSTILE_SECRET, w.secret, "the secret is that widget's");
  assert.ok(w.domains.includes(HOST), "that widget lists the blog's host");
}
const DONE = { widget_created: false, host_added: false, secret_stored: false };
const widget = (over = {}) => ({ sitekey: "0x4AAAhand", secret: `0x4AAAsecret${randomBytes(8).toString("hex")}`, name: "my own", mode: "invisible", domains: ["elsewhere.example"], clearance_level: "interactive", offlabel: true, region: "world", bot_fight_mode: false, ephemeral_id: true, ...over });

test("a first press: finds itself, makes one widget, stores its secret, and answers its key", async () => {
  const out = await press();
  assert.deepEqual(out.body, { widget_created: true, host_added: false, secret_stored: true }, out.detail);
  assert.deepEqual(writes(), [`POST ${W}`, PUT_SECRET]);
  assert.deepEqual([cf.widgets.length, cf.widgets[0].name, cf.widgets[0].mode, cf.widgets[0].domains], [1, NAME, "managed", [HOST]]);
  paired();
  assert.deepEqual(out.logs.map((l) => l.fields[0][1]), ["update.turnstile_widget", "update.turnstile_secret"]);
  console.log(`calls to Cloudflare on a first press: ${fake.calls.length}`);
});

test("a second press writes nothing; a missing host is added and the rest of the widget kept", async () => {
  await press();
  fake.calls.length = 0;
  assert.deepEqual((await press()).body, DONE);
  assert.deepEqual(writes(), []);
  console.log(`calls to Cloudflare on a press with nothing to do: ${fake.calls.length}`);
  const own = widget({ name: NAME, sitekey: blog.siteKey, secret: cf.secrets.TURNSTILE_SECRET });
  cf.widgets = [own];
  assert.deepEqual((await press()).body, { ...DONE, host_added: true });
  assert.deepEqual(cf.widgets, [{ ...own, domains: ["elsewhere.example", HOST] }]);
  paired();
});

test("the owner's own widget, by its stored key, is kept whatever its name", async () => {
  const own = widget({ domains: [HOST.toUpperCase()] });
  cf.widgets = [widget({ name: NAME, sitekey: "0x4AAAnamed" }), own];
  cf.secrets.TURNSTILE_SECRET = own.secret;
  blog = { siteKey: own.sitekey, heldSecret: own.secret };
  const out = await press();
  assert.deepEqual([out.body, out.site_key], [DONE, own.sitekey]);
  assert.deepEqual(writes(), []);
});

test("a stored key whose widget is another Worker's is not ours: only `replace` leaves it", async () => {
  const theirs = widget({ name: "plumblog-shop", domains: ["shop.example"] });
  cf.widgets = [theirs];
  cf.secrets.TURNSTILE_SECRET = theirs.secret;
  blog = { siteKey: theirs.sitekey, heldSecret: theirs.secret };
  assert.equal((await press()).error, "update.turnstile_elsewhere");
  assert.deepEqual([writes(), blog.siteKey, order], [[], theirs.sitekey, []]);
  assert.deepEqual((await press({ fields: { replace: true } })).body, { widget_created: true, host_added: false, secret_stored: true });
  assert.deepEqual(cf.widgets[0], theirs, "the other blog's widget is untouched");
  assert.equal(cf.widgets[1].name, NAME);
  paired();
});

test("leaving an old key: it goes before the new secret comes, so no stop leaves one beside the other", async () => {
  const old = { siteKey: "0x4AAAfar", heldSecret: "0x4AAAsecrethand" };
  const again = { fields: { replace: true } };
  const reset = () => {
    Object.assign(cf, { widgets: [], secrets: { TURNSTILE_SECRET: old.heldSecret } });
    blog = { ...old };
    order.length = 0;
  };
  // Before the key goes: the old pair as it was, and sign-in as it was.
  reset();
  cf.failWidget = "POST";
  assert.equal((await press(again)).error, "update.cloudflare_error");
  assert.deepEqual([blog.siteKey, cf.secrets.TURNSTILE_SECRET, order], [old.siteKey, old.heldSecret, []]);
  delete cf.failWidget;
  // After it: no key, so the check is off (comments closed, sign-in without it).
  reset();
  cf.failSecretPut = "TURNSTILE_SECRET";
  const out = await press(again);
  assert.equal(out.error, "update.cloudflare_error");
  assert.deepEqual([blog.siteKey, cf.secrets.TURNSTILE_SECRET], ["", old.heldSecret]);
  assert.deepEqual(out.logs.map((l) => l.fields[0][1]), ["update.turnstile_widget", "update.turnstile_key_cleared"], "what was done is said on a failure too");
  delete cf.failSecretPut;
  assert.equal((await press()).error, undefined, "no second word needed");
  assert.equal(cf.widgets.length, 1);
  paired();
  // The same key stays while its secret is stored again: right as soon as the secret is.
  order.length = 0;
  blog.heldSecret = "stale";
  assert.deepEqual((await press()).body, { ...DONE, secret_stored: true });
  assert.deepEqual(order, []);
  paired();
});

test("a lease lost on the way stops the press before its next write", async () => {
  const steal = () => bucket.m.set(LEASE_KEY, { etag: "stolen", text: JSON.stringify({ holder: "x", expires_at: Date.now() + 60_000 }) });
  const at = async (match, set) => {
    bucket = memoryBucket();
    Object.assign(cf, { widgets: [], secrets: { TURNSTILE_SECRET: "0x4AAAsecrethand" } });
    blog = { siteKey: "0x4AAAfar", heldSecret: "0x4AAAsecrethand" };
    order.length = 0;
    set?.();
    fake.calls.length = 0;
    const real = globalThis.fetch;
    globalThis.fetch = async (url, init) => {
      const res = await real(url, init);
      if (match(init?.method ?? "GET", new URL(url).pathname)) steal();
      return res;
    };
    try {
      const out = await press({ fields: { replace: true } });
      assert.equal(out.error, "update.run_busy", out.detail);
      return writes();
    } finally {
      globalThis.fetch = real;
    }
  };
  assert.deepEqual(await at((m, p) => m === "GET" && p === W), [], "no widget");
  assert.deepEqual(await at((m, p) => m === "POST" && p === W), [`POST ${W}`], "the old key and secret stay");
  assert.deepEqual([blog.siteKey, order], ["0x4AAAfar", []]);
  assert.deepEqual(await at((m, p) => m === "GET" && p.startsWith(`${W}/`), () => (cf.widgets = [widget({ name: NAME })])), [], "no host");
  assert.deepEqual(await at((m, p) => m === "PUT" && p.startsWith(`${W}/`), () => (cf.widgets = [widget({ name: NAME })])), [`PUT ${W}/0x4AAAhand`], "no secret");
  // Lost between the key and the secret: checked again there.
  const clear = DB.prepare;
  DB.prepare = (sql) => ({ run: async () => (await clear(sql).run(), steal()) });
  try {
    assert.deepEqual(await at(() => false), [`POST ${W}`], "no secret after the key went");
  } finally {
    DB.prepare = clear;
  }
});

test("any doubt about the secret stores the widget's own again", async () => {
  await press();
  const right = cf.secrets.TURNSTILE_SECRET;
  for (const [what, held, listed] of [["another widget's", "0x4AAAsecretother", true], ["not live yet", "", true], ["deleted", right, false]]) {
    blog.heldSecret = held;
    cf.secrets = listed ? { TURNSTILE_SECRET: held || "old" } : {};
    assert.deepEqual((await press()).body, { ...DONE, secret_stored: true }, what);
    paired();
  }
});

test("a working pair from another account is given up only on the owner's word", async () => {
  cf.secrets.TURNSTILE_SECRET = "0x4AAAsecrethand";
  blog = { siteKey: "0x4AAAfar", heldSecret: "0x4AAAsecrethand" };
  for (const fields of [{}, { replace: false }, { replace: "true" }]) {
    assert.equal((await press({ fields })).error, "update.turnstile_elsewhere");
    assert.deepEqual([writes(), blog.siteKey, cf.secrets.TURNSTILE_SECRET], [[], "0x4AAAfar", "0x4AAAsecrethand"]);
  }
  // A secret listed but not running yet, or running but no longer listed, may be half of such a pair too.
  for (const [listed, held] of [[{ TURNSTILE_SECRET: "0x4AAAsecrethand" }, ""], [{}, "0x4AAAsecrethand"]]) {
    cf.secrets = { ...listed };
    blog = { siteKey: "0x4AAAfar", heldSecret: held };
    assert.equal((await press({ live: false })).error, "update.turnstile_elsewhere", JSON.stringify([Object.keys(listed), held !== ""]));
    assert.deepEqual(writes(), []);
  }
  assert.equal((await press({ fields: { replace: true } })).error, undefined);
  paired();
  // A key with no secret beside it never worked: nothing to keep.
  delete cf.secrets.TURNSTILE_SECRET;
  blog = { siteKey: "0x4AAAfar", heldSecret: "" };
  assert.equal((await press()).error, undefined);
  paired();
});

test("a stop after each write: comments stay closed and the next press finishes with one widget", async () => {
  const stops = [
    ["the widget is refused", { failWidget: "POST" }, {}, 0],
    ["the widget is made but the answer is lost", { failWidget: "POST-LATE" }, {}, 1],
    ["the secret is refused", { failSecretPut: "TURNSTILE_SECRET" }, {}, 1],
    ["the site key is not stored", {}, { stored: false }, 1],
    ["the site key is not stored and the secret is not live yet", {}, { stored: false, live: false }, 1],
  ];
  for (const [what, knobs, opts, left] of stops) {
    Object.assign(cf, { widgets: [], secrets: { CLOUDFLARE_TOKEN: TOKEN } }, knobs);
    blog = { siteKey: "", heldSecret: "" };
    const first = await press(opts);
    if (Object.keys(knobs).length) assert.equal(first.error, "update.cloudflare_error", what);
    assert.equal(blog.siteKey, "", `${what}: no site key, so nothing looks ready`);
    assert.equal(cf.widgets.length, left, what);
    for (const k of Object.keys(knobs)) delete cf[k];
    assert.equal((await press()).error, undefined, what);
    assert.equal(cf.widgets.length, 1, `${what}: one widget`);
    paired();
  }
  // Giving up a pair from elsewhere, stopped before the site key: the next press needs no second word.
  cf.secrets.TURNSTILE_SECRET = "0x4AAAsecrethand";
  blog = { siteKey: "0x4AAAfar", heldSecret: "0x4AAAsecrethand" };
  await press({ fields: { replace: true }, stored: false });
  assert.equal(blog.siteKey, "", "never the old key beside the new secret");
  assert.equal((await press()).error, undefined);
  paired();
  // A host that could not be added leaves the secret and the key alone, and says so.
  cf.widgets[0].domains = ["elsewhere.example"];
  cf.failWidget = "PUT";
  assert.equal((await press()).error, "update.cloudflare_error");
  assert.deepEqual(cf.widgets[0].domains, ["elsewhere.example"]);
  delete cf.failWidget;
  delete cf.secrets.TURNSTILE_SECRET;
  fake.calls.length = 0;
  await press();
  paired();
  assert.deepEqual(writes(), [`PUT ${W}/${blog.siteKey}`, PUT_SECRET], "the host before the secret");
});

test("what cannot be told apart is refused before any write", async () => {
  const cases = [
    ["two widgets of this name", "turnstile_ambiguous", () => (cf.widgets = [widget({ name: NAME }), widget({ name: NAME, sitekey: "0x4AAAtwo" })])],
    ["no Turnstile permission", "token_needs_turnstile", () => (cf.noTurnstile = true)],
    ["read-only Turnstile permission", "token_needs_turnstile", () => (cf.noTurnstile = "write")],
    ["a widget without its secret", "token_needs_turnstile", () => (cf.widgets = [widget({ name: NAME, secret: undefined })])],
    ["a widget without its hosts", "cloudflare_error", () => (cf.widgets = [widget({ name: NAME, domains: undefined })])],
    ["the widget list down", "cloudflare_error", () => (cf.failWidget = "GET")],
    ["more widgets than are read", "cloudflare_error", () => (cf.widgets = Array.from({ length: 251 }, (_, i) => widget({ sitekey: `0x4AAA${i}` })))],
    ["the newest upload is not live", "newest_not_live", () => cf.versions.push({ id: "canary" })],
    ["a failed update not cleared", "rollback_first", () => bucket.m.set(RUN_KEY, { etag: "r", text: JSON.stringify({ id: "r", step: "health", status: "failed" }) })],
    ["no token", "token_missing", () => ({ token: "" })],
    ["a refused token", "token_rejected", () => ({ token: `cfut_${"0".repeat(40)}` })],
    ["an update running", "run_busy", () => bucket.m.set(RUN_KEY, { etag: "r", text: JSON.stringify({ id: "r", step: "health", status: "running" }) })],
    ["another press going", "run_busy", () => bucket.m.set(LEASE_KEY, { etag: "l", text: JSON.stringify({ holder: "x", expires_at: Date.now() + 60_000 }) })],
    ["the state unreadable", "state_unreadable", () => bucket.m.set(RUN_KEY, { etag: "r", text: "{}" })],
  ];
  for (const [what, code, set] of cases) {
    Object.assign(cf, { widgets: [], versions: [] });
    for (const k of ["noTurnstile", "failWidget"]) delete cf[k];
    bucket = memoryBucket();
    fake.calls.length = 0;
    const opts = set();
    const out = await press(opts?.token !== undefined ? opts : {});
    assert.equal(out.error, `update.${code}`, `${what}: ${out.detail}`);
    // The read-only permission is only seen by the create itself, which changes nothing.
    assert.deepEqual(writes().filter((w) => !(cf.noTurnstile === "write" && w === `POST ${W}`)), [], what);
    assert.deepEqual([cf.secrets.TURNSTILE_SECRET, blog.siteKey], [undefined, ""], what);
  }
});

test("the blog's widget is found on a later page, never made twice", async () => {
  cf.widgets = [...Array.from({ length: 60 }, (_, i) => widget({ sitekey: `0x4AAA${i}` })), widget({ name: NAME, sitekey: "0x4AAAlast" })];
  const out = await press();
  assert.deepEqual([out.body.widget_created, out.site_key, cf.widgets.length], [false, "0x4AAAlast", 61]);
  paired();
});

test("finding itself: only the Worker that holds the running version, never one by its name", async () => {
  const put = (out) => [out.error, fake.calls.filter((c) => c.method === "PUT").map((c) => c.path)];
  const save = () => ((fake.calls.length = 0), (cf.secrets = {}), run("token", { fields: { token: TOKEN, remember: true }, token: "" }));
  assert.deepEqual(put(await save()), [undefined, [`${A}/workers/scripts/${SCRIPT}/secrets`]]);
  console.log(`calls to Cloudflare on a token save: ${fake.calls.length}`);
  // The same name in an account listed first: its versions are others.
  cf.accounts = [OTHER, ACCOUNT];
  cf.scripts[`${OTHER}/${SCRIPT}`] = [ELSE];
  assert.deepEqual(put(await save()), [undefined, [`${A}/workers/scripts/${SCRIPT}/secrets`]]);
  // The Worker was renamed, or the origin is another blog's (a restored backup): the list, then the same proof.
  cf.script = "renamed";
  cf.scripts = { [`${OTHER}/${SCRIPT}`]: [ELSE], [`${ACCOUNT}/${SCRIPT}`]: [ELSE], [`${ACCOUNT}/shop`]: [], [`${ACCOUNT}/renamed`]: [VERSION] };
  assert.deepEqual(put(await save()), [undefined, [`${A}/workers/scripts/renamed/secrets`]]);
  // Named by the deploy: no search.
  await run("token", { fields: { token: TOKEN, remember: true }, token: "", env: { CF_ACCOUNT_ID: ACCOUNT, CF_SCRIPT_NAME: "renamed" } });
  assert.equal(fake.calls.filter((c) => c.path === "/client/v4/accounts").length, 1);
});

test("finding itself: no proof, no write", async () => {
  const cases = [
    ["another account's token", "account_mismatch", () => (cf.scripts = { [`${ACCOUNT}/${SCRIPT}`]: [ELSE] })],
    ["no account in reach", "account_mismatch", () => (cf.accounts = [])],
    ["a token that may not list accounts", "account_mismatch", () => (cf.noAccounts = true)],
    ["Cloudflare failing midway", "cloudflare_error", () => (cf.scriptsDown = true)],
    ["more Workers than one request may ask about", "too_many_workers", () => (cf.scripts = Object.fromEntries(Array.from({ length: 40 }, (_, i) => [`${ACCOUNT}/w${i}`, i === 39 ? [VERSION] : [ELSE]])))],
    ["no version id", "needs_deploy", () => ({ version: null })],
  ];
  for (const [what, code, set] of cases) {
    cf.scripts = { [`${ACCOUNT}/${SCRIPT}`]: [VERSION] };
    for (const k of ["accounts", "noAccounts", "scriptsDown"]) delete cf[k];
    const over = set();
    const opts = over?.version === null ? { version: null } : {};
    for (const [route, more] of [["token", { fields: { token: TOKEN, remember: true }, token: "" }], ["token", { fields: { remember: false } }], ["turnstile", {}], ["token_view", {}]]) {
      fake.calls.length = 0;
      const out = await run(route, { ...opts, ...more });
      assert.equal(out.error, `update.${code}`, `${what}, ${route}: ${out.detail}`);
      assert.deepEqual(writes(), [], `${what}, ${route}`);
      assert.ok(fake.calls.length <= 21, `${what}, ${route}: ${fake.calls.length} calls`);
    }
  }
});

test("finding itself: an answer that is not Cloudflare's yes stops the search, and the id must be this one", async () => {
  const version = (m, p) => p.includes("/versions/");
  const cases = [
    ["429 in the search", "cloudflare_error", version, () => Response.json({ success: false, errors: [{ code: 10429, message: "slow down" }] }, { status: 429 })],
    ["another version's answer", "account_mismatch", version, () => Response.json({ success: true, result: { id: ELSE } })],
    ["a proxy's page", "cloudflare_error", version, () => new Response("<html>hello</html>")],
    ["no success in it", "cloudflare_error", version, () => Response.json({ result: { id: VERSION } })],
    ["an account id fit for no URL", "account_mismatch", (m, p) => p === "/client/v4/accounts", () => Response.json({ success: true, result: [{ id: `${ACCOUNT}/x` }, null] })],
    ["a script id fit for no URL", "account_mismatch", (m, p) => p === `${A}/workers/scripts`, () => Response.json({ success: true, result: [{ id: "../../user" }, { id: "a/b" }] }), "custom.example"],
  ];
  for (const [what, code, match, reply, host] of cases) {
    fake.calls.length = 0;
    const out = await answering(match, reply, () => run("token", { fields: { token: TOKEN, remember: true }, token: "", ...(host ? { host } : {}) }));
    assert.equal(out.error, `update.${code}`, `${what}: ${out.detail}`);
    assert.deepEqual(writes(), [], what);
    assert.deepEqual(fake.calls.filter((c) => /user|%2F|a\/b|\/x\//.test(c.path)), [], what);
  }
});

test("a widget answer that is not one is an error, never an empty list or a missing secret", async () => {
  for (const [what, code, reply] of [
    ["a list that is no list", "cloudflare_error", () => Response.json({ success: true, result: {} })],
    ["not JSON", "cloudflare_error", () => new Response("ok")],
    ["401", "token_needs_turnstile", () => Response.json({ success: false, errors: [{ code: 10000, message: "Authentication error" }] }, { status: 401 })],
  ]) {
    const out = await answering((m, p) => m === "GET" && p === W, reply, () => press());
    assert.equal(out.error, `update.${code}`, `${what}: ${out.detail}`);
    assert.deepEqual([writes(), cf.widgets], [[], []], what);
  }
});

test("the view and forget work on such a blog; a revoked token is shown as inactive", async () => {
  cf.tokens = { [TOKEN]: { id: "one-id", status: "active", groups: ["D1 Write"] } };
  const seen = await run("token_view");
  assert.deepEqual([seen.body.stored, seen.body.permissions_unread], [true, null], seen.detail);
  fake.calls.length = 0;
  await run("token_view");
  assert.equal(fake.calls.length, 0, "a second view within a minute asks nothing, the search included");
  cf.token = "revoked-meanwhile";
  const gone = `cfut_${randomBytes(24).toString("hex")}`;
  assert.equal((await run("token_view", { token: gone })).body.permissions_unread, "inactive");
  cf.token = TOKEN;
  await run("token", { fields: { remember: false } });
  assert.deepEqual(cf.secrets, {});
});

test("no token or secret in any answer, log record or Worker log line", async () => {
  // Cloudflare quoting what it was sent, cut just inside the secret.
  const own = widget({ name: NAME, secret: `0x4AAA${"s".repeat(400)}` });
  cf.widgets = [own];
  const real = globalThis.fetch;
  globalThis.fetch = async (url, init) => (init?.method === "PUT" && String(url).endsWith("/secrets") ? Response.json({ success: false, errors: [{ code: 10013, message: `bad ${init.body} ${TOKEN}` }] }, { status: 500 }) : real(url, init));
  try {
    assert.equal((await press()).error, "update.cloudflare_error");
  } finally {
    globalThis.fetch = real;
  }
  const all = said.join("\n");
  assert.ok(all.includes("bad "), "the refusal is in the detail");
  assert.ok(!all.includes("ssssssss"), "no part of the secret");
  assert.ok(!all.includes(TOKEN) && !all.includes("0x4AAAsecret"), "no token, no widget secret");
});

test("a stop that is not Cloudflare's (the database): an answer with what was already made, not a lost log", async () => {
  blog = { siteKey: "0x4AAAfar", heldSecret: "0x4AAAsecrethand" };
  const down = { prepare: () => ({ run: async () => Promise.reject(new Error(`D1 is down ${cf.widgets[0].secret} ${TOKEN}`)) }) };
  const out = await press({ fields: { replace: true }, env: { DB: down } });
  assert.equal(out.error, "internal");
  assert.deepEqual(out.logs.map((l) => l.fields[0][1]), ["update.turnstile_widget"]);
  assert.match(out.detail, /D1 is down \[token\] \[token\]/);
  assert.deepEqual([blog.siteKey, cf.secrets.TURNSTILE_SECRET], ["0x4AAAfar", undefined]);
});
