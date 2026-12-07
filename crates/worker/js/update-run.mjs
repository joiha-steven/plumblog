// POST /api/v1/update/run (decision 2026-12-07-update-js): the browser drives an update one
// step per request. `start` checks the token against this Worker and the release through the
// whole gate, then stores a run at `verify_sums`; `next` runs the stored run's step; `cancel`
// drops a run that has not reached the canary. One request at a time holds the lease, and
// run.json is written only over the copy read (R2 conditional put), so two tabs or a resent
// request never both move the run. The token is never stored, answered or logged.

import { api, CfError, scrub, site, tokenShaped } from "./update-cloudflare.mjs";
import { releaseFiles, Unreachable } from "./update-github.mjs";
import { compareVersions, parseVersion, versionString } from "./update-pack.mjs";
import { STEPS } from "./update-plan.mjs";
import { busy, dropLease, loadRun, publicRun, saveRun, takeLease } from "./update-state.mjs";
import { check } from "./update-status.mjs";
import { dropStaged, Fail, Halt } from "./update-step-kit.mjs";
import { assetsSession, uploadAssets } from "./update-steps-assets.mjs";
import { fetchBlob, fetchIndex, verifySums } from "./update-steps-fetch.mjs";

/**
 * Step name to `(c, run) => run` (the run moved on, or with its progress). A step throws Fail
 * to end the run, Halt or CfError to refuse only this request. A step not listed answers
 * `update.not_ready`: the later steps (bookmark onwards) add themselves here.
 */
export const STEP_RUNNERS = {
  verify_sums: verifySums,
  fetch_index: fetchIndex,
  fetch_blob: fetchBlob,
  assets_session: assetsSession,
  upload_assets: uploadAssets,
};
/** Until the new version is deployed (even at 0%), dropping the run leaves the site as it was. */
export const CANCEL_BEFORE = STEPS.indexOf("deploy_canary");
// Working secrets a finished run no longer needs.
const SECRET_FIELDS = ["assets_jwt", "completion_jwt"];

/** The run route: `{ body: Run, logs? }` or `{ error: "update.<code>", detail }`. */
export async function run(c) {
  const action = c.fields.action;
  const act = { start, next, cancel }[action];
  if (!act) {
    if (action === "rollback") return refuse(c, "not_ready", "rollback is not in this build");
    return { error: "input.invalid", detail: `action ${String(action).slice(0, 20)}` };
  }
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
  let out = String(text);
  for (const t of [c.token, String(c.env.UPDATE_TOKEN ?? "").trim()]) if (t) out = scrub(out, t);
  return out;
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
  fields: [["action", action], ["from", r.from_version], ["to", r.version], ["step", r.step], ...(r.error ? [["error", r.error.code]] : [])],
});

async function start(c) {
  const version = typeof c.fields.version === "string" ? parseVersion(c.fields.version) : null;
  if (!version) return { error: "input.invalid", detail: "start without a version X.Y.Z" };
  const stored = await load(c);
  if (busy(stored?.run)) throw new Halt("run_busy", "a run is going");
  const s = site(c.env);
  if (!s || !c.running.version_id) throw new Halt("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME or running version id");
  // Not newer than what runs (a replayed older release, signed or not): refused before any call.
  if (compareVersions(version, parseVersion(c.running.version)) <= 0) throw new Halt("older_release", `${versionString(version)} <= ${c.running.version}`);
  needToken(c);
  await api(c.bases.cloudflare, s, c.token).check();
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
  };
  await save(c, r, stored?.etag ?? null);
  return { body: publicRun(r), logs: [record("update.start", r)] };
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
    if (!(e instanceof Fail)) throw e;
    moved = { ...withoutSecrets(r), status: "failed", error: { code: e.code, step: r.step, detail: clean(c, e.message) } };
    logs.push(record("update.failed", moved));
    console.error(`${c.log} update: run ${r.id} failed at ${r.step}: ${moved.error.code}: ${moved.error.detail}`);
  }
  await save(c, moved, stored.etag);
  return { body: publicRun(moved), logs };
}

async function cancel(c) {
  const stored = await load(c);
  if (!busy(stored?.run)) throw new Halt("run_missing", "no running update");
  const r = stored.run;
  if (STEPS.indexOf(r.step) >= CANCEL_BEFORE) throw new Halt("run_busy", `at ${r.step}: roll back instead`);
  const dropped = await dropStaged(c.env.MEDIA);
  const out = { ...withoutSecrets(r), status: "cancelled" };
  await save(c, out, stored.etag);
  console.log(`${c.log} update: run ${r.id} cancelled at ${r.step}, ${dropped} staged files deleted`);
  return { body: publicRun(out), logs: [record("update.cancelled", out)] };
}

const withoutSecrets = (r) => Object.fromEntries(Object.entries(r).filter(([k]) => !SECRET_FIELDS.includes(k)));
