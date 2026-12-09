// Shared by the r2cron*.test.mjs files: the cron's R2 page work, split by scenario so the files can
// run in different CI shards (one Worker per test makes each test ~24 s on CI, #602 follow-up).
import assert from "node:assert/strict";

import { seedSample, startWorker } from "./harness.mjs";
import { cron } from "./subreq.mjs";
import { contentVersion, pageKeys, r2, r2Row, versionId } from "./r2.mjs";

export const CACHE = "x-plumblog-cache";
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export async function read(w, path) {
  const res = await fetch(`${w.url}${path}`, { redirect: "manual" });
  return { res, body: await res.text() };
}
export async function withWorker({ sample = false, vars = {} }, fn) {
  const w = await startWorker({ vars });
  try {
    if (sample) await seedSample(w);
    await fn(w);
  } finally {
    await w.stop();
  }
}
export const doneKey = async (w) => `pages/${await versionId(w)}/.done-v${contentVersion(w)}`;
/** Runs the cron until this version's work is marked done; returns how many runs it took. */
export async function cronUntilDone(w, max = 3) {
  const done = await doneKey(w);
  for (let i = 1; i <= max; i++) {
    await cron(w);
    if (r2Row(w, done)) return i;
  }
  assert.fail(`${done} not written after ${max} runs; pages in R2: ${pageKeys(w).join(", ")}`);
}
/** Every page object with its version, so any put (new or overwrite) shows. */
export const snapshot = (w) =>
  r2(w, (db) => db.prepare("SELECT key, version FROM _mf_objects WHERE key LIKE 'pages/%' ORDER BY key").all().map((r) => `${r.key} ${r.version}`), []);
export const deleteKeys = (w, keys) =>
  r2(w, (db) => {
    for (const k of keys) db.prepare("DELETE FROM _mf_objects WHERE key = ?").run(k);
  });
export const bump = (w) => w.exec("UPDATE site SET content_version = content_version + 1 WHERE id = 1");
/** The default language's newest published posts, as the feed lists them. */
export const newest = (w, n) =>
  w.query(`SELECT slug FROM posts WHERE status = 'published' AND kind = 'post' AND lang = 'en' ORDER BY published_at DESC, id DESC LIMIT ${n}`).map((r) => `/${r.slug}`);
export async function storedRow(w, key) {
  for (let i = 0; i < 50; i++) {
    const row = r2Row(w, key);
    if (row) return row;
    await sleep(100);
  }
  assert.fail(`${key} never reached R2; pages in R2: ${pageKeys(w).join(", ")}`);
}
/** A reader miss on `/`, which stores it and the version's `.seen` marker. */
export async function storeHome(w) {
  assert.equal((await read(w, "/")).res.headers.get(CACHE), "miss");
  const id = await versionId(w);
  await storedRow(w, `pages/${id}/v${contentVersion(w)}/`);
  await storedRow(w, `pages/${id}/.seen`);
}
