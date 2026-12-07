// The run once the new version is deployed at 0% (decision 2026-12-07-admin-update): the
// health check, promotion, cleanup and the rollback deployment. The Worker cannot fetch itself,
// so the admin's browser probes the new version (PROBE_PATH with the override header); the
// probe route, running on that version, writes a proof to D1, and `next` promotes only on a
// proof naming the run's new version and nonce. The browser's own word is never taken.

import { health, HEALTH_WINDOW_MS, promoteBody, rollbackBody } from "./update-plan.mjs";
import { loadRun } from "./update-state.mjs";
import { advance, dropStaged, freshNonce } from "./update-step-kit.mjs";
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

/** What the admin's probe got back (`seen` field), or nulls: trusted only to fail the run. */
function seenOf(f) {
  const status = Number.isInteger(f?.status) && f.status >= 100 && f.status <= 599 ? f.status : null;
  const version = typeof f?.version === "string" && f.version.length <= 100 ? f.version : null;
  return { status, version };
}

/**
 * `health`, after each browser probe (update-plan.mjs `health`): HEALTH_PASSES proofs in a row
 * promote; each check hands out a fresh nonce, so every pass is a new request that reached the
 * new version. A 5xx from the new version fails at once (`health_failed`); no streak by the end
 * of the window (`canary_at` + `c.healthWindowMs`) is `health_timeout`. Both put the previous
 * version back at once and end the run `rolled_back` (the bookmark stays): a release that never
 * answered is never promoted, and nobody but the probe ever reached it.
 */
export async function healthCheck(c, run) {
  const db = c.env.DB;
  const proof = await readProof(db);
  const seen = seenOf(c.fields.seen);
  const tries = run.health_tries ?? 0;
  const passes = run.health_passes ?? 0;
  // A run without `canary_at` (stored before it existed) is held by the try cap alone.
  const elapsedMs = Math.max(0, c.now - (run.canary_at ?? c.now));
  // The window is a constant in release builds; a test build may shorten it (update-api.mjs).
  const windowLeft = HEALTH_WINDOW_MS - c.healthWindowMs;
  const verdict = health({
    proof: Boolean(run.probe?.nonce) && proof?.nonce === run.probe.nonce && proof?.version_id === run.new_version_id,
    status: seen.status,
    seen: seen.version,
    newId: run.new_version_id,
    passes,
    elapsedMs: elapsedMs + windowLeft,
    tries,
  });
  const detail = { health_tries: tries + 1, health_passes: passes, health_ms: elapsedMs };
  if (verdict === "healthy") {
    await clearProof(db);
    return advance({ ...run, probe: null }, "promote");
  }
  if (verdict === "unhealthy" || verdict === "timeout") {
    const code = verdict === "unhealthy" ? "health_failed" : "health_timeout";
    const why = verdict === "unhealthy" ? `version ${run.new_version_id} answered the probe with ${seen.status}` : `no proof from version ${run.new_version_id} in ${Math.round(elapsedMs / 1000)} s (${tries + 1} checks)`;
    await redeployPrevious(c, run);
    return { ...run, detail, status: "rolled_back", error: { code, step: "health", detail: `${why}; rolled back to ${run.previous_version_id}` } };
  }
  const next = verdict === "pass" ? passes + 1 : 0;
  return { ...run, probe: { ...run.probe, nonce: freshNonce() }, health_tries: tries + 1, health_passes: next, detail: { ...detail, health_passes: next } };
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
