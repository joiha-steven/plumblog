// POST /api/v1/update/run (decision 2026-12-07-update-js): the browser drives an update one
// step per request. `start` checks the token against this Worker and the release through the
// whole gate, then stores a run at `verify_sums`; `next` runs the stored run's step; `cancel`
// drops a run that has not touched D1 (up to `bookmark`); `rollback` puts the previous version
// back once the new one was deployed; `abandon` fails a run stuck between the bookmark and the
// canary (`can_abandon`), keeping its restore point. One request at a time holds the lease, and
// run.json is written only over the copy read (R2 conditional put), so two tabs or a resent
// request never both move the run. The token is never stored, answered or logged.

import { remembered, scrub, tokenShaped } from "./update-cf-token.mjs";
import { api, CfError, site } from "./update-cloudflare.mjs";
import { askCounter, VIA } from "./update-counter.mjs";
import { releaseFiles, Unreachable } from "./update-github.mjs";
import { compareVersions, parseVersion, versionString } from "./update-pack.mjs";
import { STEPS } from "./update-plan.mjs";
import { busy, canAbandon, canCancel, canDismiss, canRollBack, dropLease, holdsRestore, loadRun, publicRun, saveRun, takeLease } from "./update-state.mjs";
import { check } from "./update-status.mjs";
import { dropStaged, Fail, Halt } from "./update-step-kit.mjs";
import { assetsSession, uploadAssets } from "./update-steps-assets.mjs";
import { bookmark, deployCanary, migrate, uploadVersion } from "./update-steps-deploy.mjs";
import { fetchBlob, fetchIndex, verifySums } from "./update-steps-fetch.mjs";
import { cleanup, healthCheck, promote, redeployPrevious } from "./update-steps-live.mjs";

/**
 * Step name to `(c, run) => run` (the run moved on, or with its progress). A step throws Fail
 * to end the run, Halt or CfError to refuse only this request; a Halt with `keep` stores that
 * run first (a request that spent a single-use JWT). A step not listed answers `update.not_ready`.
 */
export const STEP_RUNNERS = {
  verify_sums: verifySums,
  fetch_index: fetchIndex,
  fetch_blob: fetchBlob,
  assets_session: assetsSession,
  upload_assets: uploadAssets,
  bookmark,
  migrate,
  upload_version: uploadVersion,
  deploy_canary: deployCanary,
  health: healthCheck,
  promote,
  cleanup,
};
// Working fields a finished run no longer needs.
const SECRET_FIELDS = ["assets_jwt", "completion_jwt", "probe"];

/** The run route: `{ body: Run, logs? }` or `{ error: "update.<code>", detail }`. */
export async function run(c) {
  const action = c.fields.action;
  const act = { start, next, cancel, rollback, dismiss, abandon }[action];
  if (!act) return { error: "input.invalid", field: "action", detail: `action ${String(action).slice(0, 20)}` };
  const bucket = c.env.MEDIA;
  let lease;
  try {
    lease = await takeLease(bucket, c.requestId, c.now);
  } catch (e) {
    return refuse(c, "state_unreadable", `lease: ${e}`);
  }
  if (!lease) return refuse(c, "run_busy", "another request holds the lease");
  try {
    return await act(c);
  } catch (e) {
    if (e instanceof Halt || e instanceof CfError) return refuse(c, e.code, e.message);
    throw e;
  } finally {
    await dropLease(bucket, lease).catch((e) => console.error(`${c.log} update: lease not dropped: ${e}`));
  }
}

/** An error answer whose detail (logged by the wasm) holds no token. */
function refuse(c, code, detail) {
  return { error: `update.${code}`, detail: clean(c, detail) };
}

function clean(c, text) {
  const tokens = [c.token, remembered(c.env)];
  // Cut only a text that could have held a token.
  return tokens.some(Boolean) ? scrub(text, ...tokens) : String(text);
}

/** The pasted token, else the remembered one; the run's API calls use it. */
function needToken(c) {
  if (!c.token) throw new Halt("token_missing", "no token in the body and none remembered");
  if (!tokenShaped(c.token)) throw new Halt("token_invalid", "not a token's shape");
}

async function load(c) {
  try {
    return await loadRun(c.env.MEDIA);
  } catch (e) {
    throw new Halt("state_unreadable", String(e));
  }
}

async function save(c, r, etag) {
  if ((await saveRun(c.env.MEDIA, r, etag)) === null) throw new Halt("run_busy", "run.json changed under this request");
}

/** A system log record (`system.deploy`): what happened to which update, never a token. */
export const record = (action, r) => ({
  kind: "system.deploy",
  subject: "update",
  // The bookmark goes to the log so a restore point survives a dismissed run.
  fields: [["action", action], ["from", r.from_version], ["to", r.version], ["step", r.step], ...(r.error ? [["error", r.error.code]] : []), ...(r.bookmark ? [["bookmark", r.bookmark]] : [])],
});

async function start(c) {
  const version = typeof c.fields.version === "string" ? parseVersion(c.fields.version) : null;
  if (!version) return { error: "input.invalid", detail: "start without a version X.Y.Z" };
  const stored = await load(c);
  if (busy(stored?.run)) throw new Halt("run_busy", "a run is going");
  // A failed run holds the rollback and the restore point: a new run would overwrite them until the owner rolls back or dismisses it.
  if (holdsRestore(stored?.run)) throw new Halt("rollback_first", `${stored.run.status} run at ${stored.run.step} holds a restore point: roll back or dismiss it first`);
  const s = site(c.env);
  if (!s || !c.running.version_id) throw new Halt("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME or running version id");
  // Not newer than what runs (a replayed older release, signed or not): refused before any call.
  if (compareVersions(version, parseVersion(c.running.version)) <= 0) throw new Halt("older_release", `${versionString(version)} <= ${c.running.version}`);
  needToken(c);
  await api(c.bases.cloudflare, s, c.token).check();
  // Counts this start (via=update); the answer is not used: the version to install is the one the owner saw.
  if (!c.anonymous) await askCounter(c, VIA.run);
  let files;
  try {
    files = await releaseFiles(c.bases, version);
  } catch (e) {
    if (e instanceof Unreachable) throw new Halt("github_unreachable", e.message);
    throw e;
  }
  const verdict = await check(c, { version, ...files });
  if (verdict.ok === undefined) throw new Halt(verdict.code, verdict.detail);
  await dropStaged(c.env.MEDIA);
  const r = {
    id: crypto.randomUUID(),
    version: versionString(version),
    from_version: c.running.version,
    step: STEPS[0],
    status: "running",
    detail: {},
    error: null,
    bookmark: null,
    previous_version_id: c.running.version_id,
    started_at: c.now,
    moved_at: c.now,
  };
  await save(c, r, stored?.etag ?? null);
  return { body: publicRun(r, c.now), logs: [record("update.start", r)] };
}

async function next(c) {
  const stored = await load(c);
  if (!busy(stored?.run)) throw new Halt("run_missing", "no running update");
  needToken(c);
  const r = stored.run;
  const step = STEP_RUNNERS[r.step];
  if (!step) throw new Halt("not_ready", `step ${r.step} is not in this build`);
  let moved;
  const logs = [];
  try {
    moved = await step(c, r);
  } catch (e) {
    if (e instanceof Halt && e.keep) await save(c, e.keep, stored.etag);
    if (!(e instanceof Fail)) throw e;
    moved = { ...withoutSecrets(r), ...(e.more ? { detail: { ...r.detail, ...e.more } } : {}), status: "failed", error: { code: e.code, step: r.step, detail: clean(c, e.message) } };
    logs.push(record("update.failed", moved));
    console.error(`${c.log} update: run ${r.id} failed at ${r.step}: ${moved.error.code}: ${moved.error.detail}`);
  }
  if (moved.status === "done") {
    moved = withoutSecrets(moved);
    logs.push(record("update.done", moved));
  }
  // `health` puts the previous version back itself when the new one fails or never answers.
  if (moved.status === "rolled_back") {
    moved = { ...withoutSecrets(moved), error: { ...moved.error, detail: clean(c, moved.error.detail) } };
    logs.push(record("update.rolled_back", moved));
    console.error(`${c.log} update: run ${r.id} rolled back at ${r.step}: ${moved.error.code}: ${moved.error.detail}`);
  }
  // Only a step that ran counts as progress (a refused one threw above): `can_abandon` reads it.
  moved = { ...moved, moved_at: c.now };
  await save(c, moved, stored.etag);
  return { body: publicRun(moved, c.now), logs };
}

async function cancel(c) {
  const stored = await load(c);
  if (!busy(stored?.run)) throw new Halt("run_missing", "no running update");
  const r = stored.run;
  if (!canCancel(r)) throw new Halt("cannot_cancel", `at ${r.step}: D1 may have changed (bookmark ${r.bookmark ? "taken" : "none"}, ${(r.migrations_applied ?? []).length} migrations); continue or roll back`);
  const dropped = await dropStaged(c.env.MEDIA);
  const out = { ...withoutSecrets(r), status: "cancelled" };
  await save(c, out, stored.etag);
  console.log(`${c.log} update: run ${r.id} cancelled at ${r.step}, ${dropped} staged files deleted`);
  return { body: publicRun(out, c.now), logs: [record("update.cancelled", out)] };
}

const withoutSecrets = (r) => Object.fromEntries(Object.entries(r).filter(([k]) => !SECRET_FIELDS.includes(k)));

/**
 * Puts the previous version back at 100% for a run that reached `deploy_canary`, still running
 * or failed (a broken canary, a failed promote). The bookmark stays on the run: D1 is restored
 * only when the owner asks (`blog rollback --db`), never here.
 */
async function rollback(c) {
  const stored = await load(c);
  const r = stored?.run;
  if (r?.status !== "running" && r?.status !== "failed") throw new Halt("run_missing", "no running or failed update");
  if (!canRollBack(r)) throw new Halt("cannot_rollback", `${r.status} at ${r.step}: nothing deployed`);
  needToken(c);
  if (!site(c.env)) throw new Halt("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME");
  await redeployPrevious(c, r);
  const out = { ...withoutSecrets(r), status: "rolled_back" };
  await save(c, out, stored.etag);
  console.log(`${c.log} update: run ${r.id} rolled back at ${r.step} to ${r.previous_version_id}`);
  return { body: publicRun(out, c.now), logs: [record("update.rolled_back", out)] };
}

/**
 * Acknowledges a failed, rolled back or cancelled run so a new `start` (or a token change) may
 * go on. The owner has seen its restore point (it stays in the system log). A failed run with a
 * canary is dismissed only after its rollback.
 */
async function dismiss(c) {
  const stored = await load(c);
  const r = stored?.run;
  if (!r || r.status === "done") throw new Halt("run_missing", "no finished update to dismiss");
  if (!canDismiss(r)) throw new Halt("run_busy", `${r.status} at ${r.step}: ${r.dismissed ? "already dismissed" : "continue, or roll back first"}`);
  const out = { ...withoutSecrets(r), dismissed: true };
  await save(c, out, stored.etag);
  return { body: publicRun(out, c.now), logs: [record("update.dismissed", out)] };
}

/**
 * Fails a run that stalled between the bookmark and the canary (update-state.mjs `canAbandon`):
 * `stalled`, the bookmark kept, so the failed screen offers the restore point and "Done, start
 * over". run() holds the lease, so no other request is mid-step; the canary was never deployed,
 * so nothing is redeployed. Refused (`run_busy`) while the run still moves or has a canary.
 */
async function abandon(c) {
  const stored = await load(c);
  const r = stored?.run;
  if (!busy(r)) throw new Halt("run_missing", "no running update");
  const idle = Math.round((c.now - (r.moved_at ?? r.started_at ?? 0)) / 1000);
  if (!canAbandon(r, c.now, null)) throw new Halt("run_busy", `at ${r.step}, bookmark ${r.bookmark ? "taken" : "none"}, ${idle} s since it moved: continue it`);
  const out = { ...withoutSecrets(r), status: "failed", error: { code: "stalled", step: r.step, detail: `no progress for ${idle} s; abandoned by the owner` } };
  await save(c, out, stored.etag);
  console.error(`${c.log} update: run ${r.id} abandoned at ${r.step} after ${idle} s without progress`);
  return { body: publicRun(out, c.now), logs: [record("update.abandoned", out)] };
}
