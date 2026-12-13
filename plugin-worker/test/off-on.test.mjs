// Switching a server part off keeps its data; only removing its package uninstalls it (the
// owner's decision; deploy_jobs, crates/worker/js/update-jobs.mjs). A switch-off is a redeploy
// of `<name>-jobs` without the part, over the same D1: this proves the real runtime keeps the
// part's tables and install state across that, so switching it on again at the same version
// needs no `install`, and that only `uninstall` drops them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRuntime, INSTALLED_TABLE } from "../runtime.mjs";
import { fakeD1, tableNames } from "./fake-d1.mjs";

const ev = (kind, data) => ({ v: 1, id: `e-${kind}`, plugin: "notes", at: 0, site: { url: "https://b.example", lang: "en" }, kind, ...(data ? { data } : {}) });
const api = () => ({ call: async () => ({ result: "done" }) });
const fetch = async () => new Response("ok");

/** The part `notes` 1.0.0: `install` makes its table, `daily` writes a row; `seen` gets each kind. */
function notes(seen) {
  const handle = async (e, ctx) => {
    seen.push(e.kind);
    if (e.kind === "install") await ctx.db.prepare(`CREATE TABLE IF NOT EXISTS ${ctx.prefix}rows (body TEXT)`).run();
    if (e.kind === "daily") await ctx.db.prepare(`INSERT INTO ${ctx.prefix}rows (body) VALUES ('kept')`).run();
  };
  return { name: "notes", version: "1.0.0", hosts: [], handle };
}

/** What the blog's reconcile reads: `install` is due only when `installed` is not the carried version. */
const installDue = (info) => info.plugins.filter((p) => p.installed !== p.version).map((p) => p.name);
const rows = (db) => db.sql.prepare("SELECT body FROM p5_notes_rows").all().map((r) => r.body);

async function installedAndWritten(db, seen) {
  const on = createRuntime([notes(seen)], { fetch });
  assert.deepEqual(installDue(await on.info(db)), ["notes"]);
  assert.equal((await on.dispatch(db, ev("install", { version: "1.0.0" }), api())).outcome, "ok");
  assert.equal((await on.dispatch(db, ev("daily"), api())).outcome, "ok");
  assert.deepEqual(rows(db), ["kept"]);
}

test("off then on at the same version: no second install, the row is still there", async () => {
  const db = fakeD1();
  const seen = [];
  await installedAndWritten(db, seen);
  // Switched off: the Worker rebuilt without the part, the same D1 under it.
  const off = createRuntime([], { fetch });
  assert.deepEqual(await off.info(db), { api: 1, plugins: [], stale: [{ name: "notes", installed: "1.0.0" }] });
  assert.ok(tableNames(db).includes("p5_notes_rows"));
  // Switched on again: install state is there, so the reconcile sends no install.
  const on = createRuntime([notes(seen)], { fetch });
  assert.deepEqual((await on.info(db)).plugins, [{ name: "notes", version: "1.0.0", installed: "1.0.0" }]);
  assert.deepEqual(installDue(await on.info(db)), []);
  assert.equal((await on.dispatch(db, ev("daily"), api())).outcome, "ok");
  assert.deepEqual(rows(db), ["kept", "kept"]);
  assert.deepEqual(seen, ["install", "daily", "daily"]);
});

test("removed (uninstall before the rebuild): its tables are gone and on again needs install", async () => {
  const db = fakeD1();
  const seen = [];
  await installedAndWritten(db, seen);
  // deploy_jobs sends uninstall to the running Worker, which still carries the part, then rebuilds.
  const running = createRuntime([notes(seen)], { fetch });
  assert.equal((await running.dispatch(db, ev("uninstall"), api())).outcome, "ok");
  assert.deepEqual(tableNames(db), [INSTALLED_TABLE]);
  const off = createRuntime([], { fetch });
  assert.deepEqual(await off.info(db), { api: 1, plugins: [] });
  const on = createRuntime([notes(seen)], { fetch });
  assert.deepEqual(installDue(await on.info(db)), ["notes"]);
  assert.deepEqual(seen, ["install", "daily", "uninstall"]);
});
