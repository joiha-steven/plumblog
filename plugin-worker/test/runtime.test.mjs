import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as rt from "../runtime.mjs";
import { fakeD1, tableNames } from "./fake-d1.mjs";

const { createRuntime, entrypoint, tablePrefix, INSTALLED_TABLE } = rt;

/** A stand-in for the real fetch the runtime keeps; `answer` gives each response. */
function scope(answer = () => new Response("ok")) {
  const seen = [];
  return { seen, fetch: async (input, init) => (seen.push(String(input)), answer(input, init)) };
}

const ev = (plugin, kind, data) => ({ v: 1, id: "e1", plugin, at: 0, site: { url: "https://b.example", lang: "en" }, kind, ...(data ? { data } : {}) });
const api = (answers = []) => {
  const got = [];
  return { got, call: async (r) => (got.push(r), answers.shift() ?? { result: "done" }) };
};
const part = (name, handle, hosts = ["api.example.com"]) => ({ name, version: "1.0.0", hosts, handle });

test("the constants match plumblog_model::plugin_server", () => {
  const rust = readFileSync(new URL("../../crates/model/src/plugin_server.rs", import.meta.url), "utf8");
  for (const name of ["SERVER_API", "MAX_FETCHES_PER_EVENT", "MAX_CALLS_PER_EVENT", "EVENT_TIMEOUT_MS"]) {
    const m = rust.match(new RegExp(`pub const ${name}: \\w+ = ([0-9_]+);`));
    assert.ok(m, `${name} in the Rust file`);
    assert.equal(Number(m[1].replaceAll("_", "")), rt[name], name);
  }
});

test("table prefixes are the Rust ones and never start one another", () => {
  assert.equal(tablePrefix("a"), "p1_a_");
  assert.equal(tablePrefix("a-b"), "p3_a_b_");
  assert.equal(tablePrefix("social-responses"), "p16_social_responses_");
  const names = ["a", "a-b", "a--b", "ab", "a-bc", "b"];
  for (const x of names) for (const y of names) if (x !== y) assert.ok(!tablePrefix(y).startsWith(tablePrefix(x)), `${x} ${y}`);
});

test("an event for a part this Worker does not carry is not_bundled", async () => {
  const r = createRuntime([], { fetch: scope().fetch });
  assert.deepEqual(await r.dispatch(fakeD1(), ev("x", "daily"), api()), {
    outcome: "not_bundled", fetches: 0, calls: 0, code: "plugin.not_bundled",
  });
});

test("install records the version only when it worked; info shows it", async () => {
  const db = fakeD1();
  let fail = true;
  const r = createRuntime([part("a", async () => { if (fail) throw Object.assign(new Error("x"), { code: "a.boom" }); })], { fetch: scope().fetch, now: () => 7 });
  assert.deepEqual(await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api()), { outcome: "failed", fetches: 0, calls: 0, code: "a.boom" });
  assert.deepEqual(await r.info(db), { api: 1, plugins: [{ name: "a", version: "1.0.0" }] });
  fail = false;
  assert.equal((await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api())).outcome, "ok");
  assert.deepEqual(await r.info(db), { api: 1, plugins: [{ name: "a", version: "1.0.0", installed: "1.0.0" }] });
});

test("a thrown error with no stable code is plugin.threw", async () => {
  const r = createRuntime([part("a", () => { throw new Error("Some text with spaces"); })], { fetch: scope().fetch });
  assert.equal((await r.dispatch(fakeD1(), ev("a", "daily"), api())).code, "plugin.threw");
});

test("ctx.call goes to the handle, counted, and stops at the allowance", async () => {
  const handle = api();
  const answers = [];
  const r = createRuntime([part("a", async (_e, ctx) => {
    for (let i = 0; i < rt.MAX_CALLS_PER_EVENT + 2; i++) answers.push(await ctx.call({ op: "log", level: "info", code: "c" }));
  })], { fetch: scope().fetch });
  const rep = await r.dispatch(fakeD1(), ev("a", "daily"), handle);
  assert.equal(handle.got.length, rt.MAX_CALLS_PER_EVENT);
  assert.deepEqual(answers.at(-1), { result: "error", code: "plugin.over_budget" });
  assert.deepEqual(rep, { outcome: "over_budget", fetches: 0, calls: 20, code: "plugin.over_budget.calls" });
});

test("ctx.fetch: https to a declared host only, counted; the global fetch refuses", async () => {
  const s = scope();
  const errs = [];
  const r = createRuntime([part("a", async (_e, ctx) => {
    await ctx.fetch("https://api.example.com/x");
    for (const u of ["http://api.example.com/", "https://api.example.com:8443/", "https://other.example.com/", "https://a.api.example.com/", "not a url"]) {
      await ctx.fetch(u).catch((e) => errs.push(e.code));
    }
    await globalThis.fetch("https://api.example.com/").catch((e) => errs.push(e.code));
  })], { fetch: s.fetch });
  const rep = await r.dispatch(fakeD1(), ev("a", "daily"), api());
  assert.deepEqual(s.seen, ["https://api.example.com/x"]);
  assert.deepEqual(errs, [
    "plugin.fetch_not_https", "plugin.fetch_not_https", "plugin.fetch_undeclared_host",
    "plugin.fetch_undeclared_host", "plugin.fetch_bad_url", "plugin.global_fetch",
  ]);
  assert.deepEqual(rep, { outcome: "ok", fetches: 1, calls: 0 });
});

test("fetches past the allowance are refused and the event is over_budget", async () => {
  const s = scope();
  const r = createRuntime([part("a", async (_e, ctx) => {
    for (let i = 0; i < rt.MAX_FETCHES_PER_EVENT + 1; i++) await ctx.fetch("https://api.example.com/");
  })], { fetch: s.fetch });
  const rep = await r.dispatch(fakeD1(), ev("a", "daily"), api());
  assert.equal(s.seen.length, rt.MAX_FETCHES_PER_EVENT);
  assert.deepEqual(rep, { outcome: "over_budget", fetches: 20, calls: 0, code: "plugin.over_budget.fetches" });
});

test("an event past its time is over_budget plugin.time", async () => {
  const r = createRuntime([part("a", () => new Promise(() => {}))], { fetch: scope().fetch, timeoutMs: 20 });
  assert.deepEqual(await r.dispatch(fakeD1(), ev("a", "daily"), api()), { outcome: "over_budget", fetches: 0, calls: 0, code: "plugin.time" });
});

test("uninstalling a leaves every table of a-b, forgets a, and answers only log", async () => {
  const db = fakeD1();
  const seen = [];
  const make = (name) => part(name, async (e, ctx) => {
    if (e.kind === "install") {
      await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}items (id INTEGER)`).run();
      await ctx.db.prepare(`CREATE VIEW ${ctx.prefix}v AS SELECT id FROM ${ctx.prefix}items`).run();
    }
    if (e.kind === "uninstall") {
      seen.push(await ctx.call({ op: "posts.list" }), await ctx.call({ op: "log", level: "info", code: "bye" }));
    }
  });
  const r = createRuntime([make("a"), make("a-b")], { fetch: scope().fetch });
  for (const n of ["a", "a-b"]) await r.dispatch(db, ev(n, "install", { version: "1.0.0" }), api());
  const rep = await r.dispatch(db, ev("a", "uninstall"), api());
  assert.equal(rep.outcome, "ok");
  assert.deepEqual(seen, [{ result: "error", code: "plugin.permission_denied" }, { result: "done" }]);
  assert.deepEqual(tableNames(db), [INSTALLED_TABLE, "p3_a_b_items", "p3_a_b_v"]);
  assert.deepEqual((await r.info(db)).plugins, [
    { name: "a", version: "1.0.0" },
    { name: "a-b", version: "1.0.0", installed: "1.0.0" },
  ]);
  await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api());
  assert.ok(tableNames(db).includes("p1_a_items"), "switching on again makes the tables anew");
});

test("a failed uninstall, or one for a part no longer carried, still drops and forgets", async () => {
  const db = fakeD1();
  const withTables = part("a", async (e, ctx) => {
    if (e.kind === "install") await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}t (x)`).run();
    else throw new Error("no");
  });
  const r = createRuntime([withTables], { fetch: scope().fetch });
  await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api());
  assert.equal((await r.dispatch(db, ev("a", "uninstall"), api())).outcome, "failed");
  assert.deepEqual(tableNames(db), [INSTALLED_TABLE]);
  assert.deepEqual((await r.info(db)).plugins, [{ name: "a", version: "1.0.0" }]);

  await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api());
  const gone = createRuntime([], { fetch: scope().fetch });
  assert.equal((await gone.dispatch(db, ev("a", "uninstall"), api())).outcome, "not_bundled");
  assert.deepEqual(tableNames(db), [INSTALLED_TABLE]);
  assert.equal(db.sql.prepare(`SELECT count(*) AS n FROM ${INSTALLED_TABLE}`).get().n, 0);
});

test("dump returns schema and rows of this D1's own tables", async () => {
  const db = fakeD1();
  const r = createRuntime([part("a", async (_e, ctx) => {
    await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}t (x)`).run();
    await ctx.db.prepare(`INSERT INTO ${ctx.prefix}t VALUES (1)`).run();
  })], { fetch: scope().fetch, now: () => 5 });
  await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api());
  const d = await r.dump(db);
  assert.deepEqual(d.tables.map((t) => t.name), [INSTALLED_TABLE, "p1_a_t"]);
  assert.deepEqual(d.tables[1].rows, [{ x: 1 }]);
  assert.ok(d.schema.every((s) => s.sql.startsWith("CREATE")));
});

test("the entrypoint class calls the runtime with its own D1", async () => {
  class Base {
    constructor(_ctx, env) {
      this.env = env;
    }
  }
  const db = fakeD1();
  const Cls = entrypoint(Base, [part("a", async () => {})], { fetch: scope().fetch });
  const w = new Cls({}, { DB: db });
  assert.equal((await w.dispatch(ev("a", "install", { version: "1.0.0" }), api())).outcome, "ok");
  assert.equal((await w.info()).plugins[0].installed, "1.0.0");
  assert.equal((await w.uninstall(ev("a", "daily"), api())).outcome, "ok");
  assert.equal((await w.info()).plugins[0].installed, undefined);
  assert.ok(Array.isArray((await w.dump()).tables));
});

test("info names parts installed here whose code is gone as stale", async () => {
  const db = fakeD1();
  const both = createRuntime([part("a", async () => {}), part("b", async () => {})], { fetch: scope().fetch });
  for (const n of ["b", "a"]) await both.dispatch(db, ev(n, "install", { version: "1.0.0" }), api());
  const onlyA = createRuntime([part("a", async () => {})], { fetch: scope().fetch });
  assert.deepEqual(await onlyA.info(db), {
    api: 1,
    plugins: [{ name: "a", version: "1.0.0", installed: "1.0.0" }],
    stale: [{ name: "b", installed: "1.0.0" }],
  });
  await onlyA.dispatch(db, ev("b", "uninstall"), api());
  assert.equal((await onlyA.info(db)).stale, undefined);
});

test("importing the runtime replaces the global fetch before any plugin module runs", async () => {
  await assert.rejects(globalThis.fetch("https://api.example.com/"), { code: "plugin.global_fetch" });
});

test("install records the version of the code that ran, not the one the event names", async () => {
  const db = fakeD1();
  const r = createRuntime([part("a", async () => {})], { fetch: scope().fetch });
  await r.dispatch(db, ev("a", "install", { version: "2.0.0" }), api());
  assert.equal((await r.info(db)).plugins[0].installed, "1.0.0");
});

test("uninstall drops tables that reference each other, with foreign keys on", async () => {
  const db = fakeD1();
  const r = createRuntime([part("a", async (e, ctx) => {
    if (e.kind !== "install") return;
    await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}parent (id INTEGER PRIMARY KEY)`).run();
    await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}child (id INTEGER PRIMARY KEY, p INTEGER REFERENCES ${ctx.prefix}parent(id))`).run();
    await ctx.db.prepare(`INSERT INTO ${ctx.prefix}parent VALUES (1)`).run();
    await ctx.db.prepare(`INSERT INTO ${ctx.prefix}child VALUES (1, 1)`).run();
  })], { fetch: scope().fetch });
  await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api());
  assert.deepEqual(await r.dispatch(db, ev("a", "uninstall"), api()), { outcome: "ok", fetches: 0, calls: 0 });
  assert.deepEqual(tableNames(db), [INSTALLED_TABLE]);
  assert.equal((await r.info(db)).plugins[0].installed, undefined);
});

test("a table that cannot be dropped fails the report, and the part is still forgotten", async () => {
  const db = fakeD1();
  const r = createRuntime([part("a", async (e, ctx) => {
    if (e.kind !== "install") return;
    // Two tables that need each other gone first: no drop order works with foreign keys on.
    await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}x (id INTEGER PRIMARY KEY, y INTEGER REFERENCES ${ctx.prefix}y(id))`).run();
    await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}y (id INTEGER PRIMARY KEY, x INTEGER REFERENCES ${ctx.prefix}x(id))`).run();
    await ctx.db.prepare(`INSERT INTO ${ctx.prefix}x VALUES (1, NULL)`).run();
    await ctx.db.prepare(`INSERT INTO ${ctx.prefix}y VALUES (1, 1)`).run();
    await ctx.db.prepare(`UPDATE ${ctx.prefix}x SET y = 1`).run();
  })], { fetch: scope().fetch });
  await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api());
  const rep = await r.dispatch(db, ev("a", "uninstall"), api());
  assert.deepEqual(rep, { outcome: "failed", fetches: 0, calls: 0, code: "plugin.uninstall_drop:p1_a_x,p1_a_y" });
  assert.equal((await r.info(db)).plugins[0].installed, undefined);
});

test("redirects are followed only to https on a declared host, each hop counted", async () => {
  const hops = {
    "https://api.example.com/a": [302, "https://api.example.com/b"],
    "https://api.example.com/b": [301, "/c"],
    "https://api.example.com/to-other": [302, "https://evil.example.net/"],
    "https://api.example.com/to-http": [307, "http://api.example.com/"],
  };
  const s = scope((input, init) => {
    assert.equal(init?.redirect, "manual");
    const hop = hops[String(input)];
    return hop ? new Response(null, { status: hop[0], headers: { location: hop[1] } }) : new Response("end");
  });
  const got = [];
  const r = createRuntime([part("a", async (_e, ctx) => {
    got.push(await (await ctx.fetch("https://api.example.com/a")).text());
    for (const u of ["https://api.example.com/to-other", "https://api.example.com/to-http"]) {
      await ctx.fetch(u).catch((e) => got.push(e.code));
    }
  })], { fetch: s.fetch });
  const rep = await r.dispatch(fakeD1(), ev("a", "daily"), api());
  assert.deepEqual(got, ["end", "plugin.fetch_undeclared_host", "plugin.fetch_not_https"]);
  assert.deepEqual(s.seen, ["https://api.example.com/a", "https://api.example.com/b", "https://api.example.com/c", "https://api.example.com/to-other", "https://api.example.com/to-http"]);
  assert.equal(rep.fetches, 5);
});

test("a failed uninstall and tables left behind are both reported, the tables by name", async () => {
  const db = fakeD1();
  const r = createRuntime([part("a", async (e, ctx) => {
    if (e.kind === "uninstall") throw Object.assign(new Error("no"), { name: "social.cleanup" });
    await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}x (id INTEGER PRIMARY KEY, y INTEGER REFERENCES ${ctx.prefix}y(id))`).run();
    await ctx.db.prepare(`CREATE TABLE ${ctx.prefix}y (id INTEGER PRIMARY KEY, x INTEGER REFERENCES ${ctx.prefix}x(id))`).run();
    await ctx.db.prepare(`INSERT INTO ${ctx.prefix}x VALUES (1, NULL)`).run();
    await ctx.db.prepare(`INSERT INTO ${ctx.prefix}y VALUES (1, 1)`).run();
    await ctx.db.prepare(`UPDATE ${ctx.prefix}x SET y = 1`).run();
  })], { fetch: scope().fetch });
  await r.dispatch(db, ev("a", "install", { version: "1.0.0" }), api());
  const rep = await r.dispatch(db, ev("a", "uninstall"), api());
  assert.equal(rep.outcome, "failed");
  assert.equal(rep.code, "plugin.threw plugin.uninstall_drop:p1_a_x,p1_a_y");
});
