// The run once the new version is deployed at 0% (decision 2026-12-07-admin-update): the
// health check, promotion, cleanup and the rollback deployment. The Worker cannot fetch itself,
// so the admin's browser probes the new version (PROBE_PATH with the override header); the
// probe route, running on that version, writes a proof to D1, and `next` promotes only on a
// proof naming the run's new version and nonce. The browser's own word is never taken.

import { health, promoteBody, rollbackBody } from "./update-plan.mjs";
import { loadRun } from "./update-state.mjs";
import { advance, dropStaged, Fail } from "./update-step-kit.mjs";
import { cloudflare } from "./update-steps-assets.mjs";

/** The internal setting holding the proof (crates/store `UPDATE_PROBE_KEY`; a test pins the two). */
export const PROBE_KEY = "update_probe";
const NONCE = /^[0-9a-f]{32}$/;

/** The stored proof `{ version_id, nonce, at }`, or null. */
async function readProof(db) {
  const row = await db.prepare("SELECT value_json FROM settings WHERE key = ?1").bind(PROBE_KEY).first();
  try {
    return row ? JSON.parse(row.value_json) : null;
  } catch {
    return null;
  }
}
export const clearProof = (db) => db.prepare("DELETE FROM settings WHERE key = ?1").bind(PROBE_KEY).run();

/**
 * `POST /api/v1/update/probe` (route `probe`), answered by whichever version the override
 * header reached: a proof only when this version is the run's new one and the nonce is the
 * run's. `{ body: { ok: true } }` or `update.probe_refused` (an old version still answering
 * right after the deployment is the common case: probe again).
 */
export async function probe(c) {
  const nonce = c.fields.nonce;
  if (typeof nonce !== "string" || !NONCE.test(nonce)) return { error: "input.invalid", field: "nonce", detail: "probe: nonce not 32 hex" };
  let stored;
  try {
    stored = await loadRun(c.env.MEDIA);
  } catch (e) {
    return { error: "update.state_unreadable", detail: `probe: ${e}` };
  }
  const r = stored?.run;
  const mine = c.running.version_id;
  let why = null;
  if (r?.status !== "running" || r.step !== "health") why = "no run waits at health";
  else if (!mine || r.new_version_id !== mine) why = `this is version ${mine}, the run waits for ${r.new_version_id}`;
  else if (r.probe?.nonce !== nonce) why = "nonce is not the run's";
  if (why) return { error: "update.probe_refused", detail: `probe: ${why}` };
  const proof = JSON.stringify({ version_id: mine, nonce, at: c.now });
  await c.env.DB.prepare(
    "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
  ).bind(PROBE_KEY, proof, c.now).run();
  return { body: { ok: true } };
}

/**
 * `health`, repeated: promote on a proof for this run's version and nonce; otherwise one more
 * try, and `health_failed` after MAX_HEALTH_TRIES (the owner then rolls back).
 */
export async function healthCheck(c, run) {
  const db = c.env.DB;
  const proof = await readProof(db);
  const ok = proof?.nonce === run.probe?.nonce && typeof proof?.version_id === "string";
  const tries = run.health_tries ?? 0;
  const verdict = health(ok ? 200 : null, ok ? proof.version_id : null, run.new_version_id, tries);
  if (verdict === "healthy") {
    await clearProof(db);
    return advance({ ...run, probe: null }, "promote");
  }
  if (verdict === "failed") throw new Fail("health_failed", `no proof from version ${run.new_version_id} after ${tries + 1} checks`);
  return { ...run, health_tries: tries + 1, detail: { health_tries: tries + 1 } };
}

/** `promote`: the new version at 100% (sending it again is the same deployment). */
export async function promote(c, run) {
  const { cf } = cloudflare(c);
  await cf.call("POST", cf.scriptUrl("/deployments"), promoteBody(run.new_version_id));
  return advance(run, "cleanup");
}

/** `cleanup`: the staged files and the proof go; the run is done (update-run.mjs drops its secrets). */
export async function cleanup(c, run) {
  const n = await dropStaged(c.env.MEDIA);
  await clearProof(c.env.DB);
  console.log(`${c.log} update: run ${run.id} done, ${n} staged files deleted`);
  return { ...run, status: "done", probe: null };
}

/** The rollback deployment: the version that ran before, alone at 100%. D1 is never restored here. */
export async function redeployPrevious(c, run) {
  const { cf } = cloudflare(c);
  await cf.call("POST", cf.scriptUrl("/deployments"), rollbackBody(run.previous_version_id));
  await dropStaged(c.env.MEDIA);
  await clearProof(c.env.DB);
}
