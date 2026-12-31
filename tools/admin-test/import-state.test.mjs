// What an import remembers in the browser (web/admin/src/import/state.ts), on a stand-in for IndexedDB.
import assert from "node:assert/strict";
import { test } from "node:test";
import { DB_NAME, DB_VERSION, openState } from "../../web/admin/src/import/state.ts";
import { fakeIdb } from "./import-idb.mjs";

const item = (index) => ({ index, range: { start: index, end: index + 1 }, hash: "h", id: index, kind: "post", slug: `s${index}`, tags: [], pinned: false, commentsEnabled: true, redirects: [{ from: "/a", to: "/b" }], already: null, planned: "draft", outcome: null, led: 0, issues: [], refs: [], pictures: null });
const head = (total) => ({ file: { size: 1, hash: "h" }, site: "x", user: 1, lang: "en", onTaken: "suffix", webhooks: 0, perDay: 9, floor: 0, total });
const saved = (n = 2) => ({ head: head(n), tags: [{ key: "a", slug: "a", name: "A" }], rest: { redirects: [], led: 0, issues: [], skipped: [] }, items: Array.from({ length: n }, (_, i) => item(i)) });
const idle = () => new Promise((r) => setTimeout(r, 5));

function browser(t) {
  const idb = (globalThis.indexedDB = fakeIdb());
  const said = [];
  for (const how of ["error", "warn"]) t.mock.method(console, how, (...a) => said.push(a.join(" ")));
  t.after(() => delete globalThis.indexedDB);
  return { idb, said };
}
async function opened() {
  const got = await openState();
  assert.ok(got.ok, got.code);
  return got.store;
}

test("a browser that keeps nothing, or not now, gives a plain code", async (t) => {
  const { idb } = browser(t);
  for (const [broken, code] of [["throw", "state_unavailable"], ["blocked", "state_blocked"], ["InvalidStateError", "state_unavailable"], ["QuotaExceededError", "state_full"], ["UnknownError", "state_failed"]]) {
    idb.broken = broken;
    assert.deepEqual(await openState(), { ok: false, code });
  }
  idb.broken = null;
  idb.dbs.set(DB_NAME, { version: DB_VERSION + 1, stores: new Map() });
  assert.deepEqual(await openState(), { ok: false, code: "state_newer" });
  delete globalThis.indexedDB;
  assert.deepEqual(await openState(), { ok: false, code: "state_unavailable" });
});

test("an older version's import is dropped, and its own database is the only one touched", async (t) => {
  const { idb } = browser(t);
  idb.dbs.set(DB_NAME, { version: 0, stores: new Map([["old", new Map([["x", 1]])], ["items", new Map([[0, "odd"]])]]) });
  const drafts = { version: 3, stores: new Map([["drafts", new Map([[1, "mine"]])]]) };
  idb.dbs.set("plumblog", drafts);
  const store = await opened();
  assert.deepEqual(await store.load(), { ok: true, value: null });
  assert.deepEqual([...idb.dbs.get(DB_NAME).stores.keys()].sort(), ["items", "run"]);
  assert.deepEqual([[...idb.dbs.keys()].sort(), drafts.stores.get("drafts").get(1)], [["plumblog", DB_NAME].sort(), "mine"]);
});

test("what is saved comes back; a new import replaces it; forgotten, only the day's rows stay", async (t) => {
  const { idb } = browser(t);
  const store = await opened();
  assert.deepEqual(await store.begin(saved(3)), { ok: true, value: null });
  assert.deepEqual((await store.load()).value, saved(3));
  await store.begin(saved(2));
  const now = saved(2);
  now.items[1].led = 4;
  now.rest.led = 1;
  await store.saveItem(now.items[1]);
  await store.saveRest(now.rest);
  await store.saveRows({ days: [{ day: 7, used: 9 }] });
  assert.deepEqual((await (await opened()).load()).value, now);
  assert.deepEqual(await store.clear(), { ok: true, value: null });
  assert.deepEqual([(await store.load()).value, (await store.rows()).value], [null, { days: [{ day: 7, used: 9 }] }]);
  assert.deepEqual([...idb.dbs.get(DB_NAME).stores].map(([n, m]) => [n, [...m.keys()]]), [["run", ["rows"]], ["items", []]]);
});

test("a full storage is told; a half-lost one is as none, never half believed", async (t) => {
  const { idb, said } = browser(t);
  const store = await opened();
  await store.begin(saved(2));
  // The last write of three is refused: none of them stays.
  idb.refuse = (_op, key, _v, name) => (name === "items" && key === 2 ? "QuotaExceededError" : undefined);
  assert.deepEqual(await store.begin(saved(3)), { ok: false, code: "state_full" });
  assert.deepEqual((await store.load()).value, saved(2));
  assert.deepEqual(said, ["import: saving the import failed: state_full QuotaExceededError"]);
  idb.refuse = null;
  const stores = idb.dbs.get(DB_NAME).stores;
  stores.get("items").delete(1);
  assert.deepEqual(await store.load(), { ok: true, value: null });
  await store.begin(saved(2));
  stores.get("run").delete("head");
  assert.deepEqual(await store.load(), { ok: true, value: null });
  assert.equal(said.filter((x) => /left out/.test(x)).length, 2);
  await idle();
});
