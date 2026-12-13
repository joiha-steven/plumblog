// The updater's state in R2 under STATE_PREFIX (decision 2026-12-07-update-js): the run
// (run.json) and the lease that lets one request at a time move it. Both are written with R2
// conditional puts, so two tabs or a resent request can never both win: a put whose etag
// condition fails stores nothing and returns null. The token is never written here.

import { STATE_PREFIX, STEPS } from "./update-plan.mjs";

export const RUN_KEY = `${STATE_PREFIX}run.json`;
export const LEASE_KEY = `${STATE_PREFIX}lease.json`;
/**
 * A lease left by a request that died (timeout, lost isolate) frees itself after this. Long
 * enough for the slowest step (one blob download or version upload, streamed, plus Cloudflare's
 * own latency): a lease that expired mid-step would let a second request run the same step.
 */
export const LEASE_MS = 180_000;
// R2 conditions: replace exactly the object read, or create one only where none is.
const ifEtag = (etag) => (etag === null ? new Headers({ "if-none-match": "*" }) : { etagMatches: etag });

/** The stored run and its etag, `{ run, etag }`, or null when there is none. Throws (R2, or a file this build cannot read). */
export async function loadRun(bucket) {
  const obj = await bucket.get(RUN_KEY);
  if (!obj) return null;
  const run = JSON.parse(await obj.text());
  if (typeof run?.id !== "string" || !STEPS.includes(run.step) || typeof run.status !== "string") {
    throw new Error("run.json: not a run");
  }
  return { run, etag: obj.etag };
}

/** Writes `run` if run.json is still the one read (`etag`; null: there was none). The new etag, or null when another request wrote first. */
export async function saveRun(bucket, run, etag) {
  const put = await bucket.put(RUN_KEY, JSON.stringify(run), { onlyIf: ifEtag(etag) });
  return put?.etag ?? null;
}

/** An update is running: tokens are not changed and no second run starts. */
export const busy = (run) => run?.status === "running";

const CANARY = STEPS.indexOf("deploy_canary");
const rank = (r) => STEPS.indexOf(r.step);

/** Cancel only while D1 is untouched: no restore point and no migration applied (never by step position: `upload_version` can fall back to `upload_assets` after migrations). */
export const canCancel = (r) => r.status === "running" && !r.bookmark && (r.migrations_applied ?? []).length === 0;
/** A deployed canary exists to take back (running or failed). */
export const canRollBack = (r) => (r.status === "running" || r.status === "failed") && rank(r) >= CANARY;
/**
 * A finished run whose restore point or rollback the owner has not acknowledged: a new start or a
 * token change would overwrite it or redeploy the broken canary. `dismiss` ends it.
 */
export const holdsRestore = (r) => Boolean(r) && !r.dismissed && ((r.status === "failed" && (Boolean(r.bookmark) || rank(r) >= CANARY)) || (r.status === "rolled_back" && Boolean(r.bookmark)));
/** The owner may acknowledge a failed, rolled back or cancelled run, a failed one only once it is not rollbackable. */
export const canDismiss = (r) => !r.dismissed && (r.status === "rolled_back" || r.status === "cancelled" || (r.status === "failed" && !canRollBack(r)));
/**
 * A run with no progress this long may be abandoned (release run.rs `STALL_MS`). Ten minutes is
 * over three lease lifetimes (LEASE_MS) plus the browser's retries: a step that is merely slow,
 * or a Continue that died with its isolate, has had its chances by then.
 */
export const STALL_MS = 600_000;
/**
 * Stuck between the bookmark and the canary (a step Cloudflare keeps refusing, an isolate killed
 * mid-step): cancel is refused (D1 may have changed) and there is no canary to roll back, so
 * without this the owner could only press Continue. `leaseUntil`: the lease's expiry, or null.
 * Runs stored before `moved_at` count from `started_at`.
 */
export const canAbandon = (r, now, leaseUntil) =>
  r.status === "running" && Boolean(r.bookmark) && rank(r) < CANARY && !(leaseUntil > now) && now - (r.moved_at ?? r.started_at ?? 0) > STALL_MS;

/** The contract's Run as the API answers it: secrets and working fields left out. `now` and `leaseUntil` as for canAbandon. */
export const publicRun = (r, now, leaseUntil = null) => ({
  id: r.id,
  version: r.version,
  from_version: r.from_version,
  step: r.step,
  index: STEPS.indexOf(r.step),
  total: STEPS.length,
  status: r.status,
  detail: r.detail ?? {},
  error: r.error ?? null,
  bookmark: r.bookmark ?? null,
  // Whether this run changed the database: the restore point only matters then (a bookmark is taken even when the pack has no migration).
  migrated: (r.migrations_applied ?? []).length > 0,
  previous_version_id: r.previous_version_id,
  // Computed here, so the admin never guesses from step positions.
  can_cancel: canCancel(r),
  can_roll_back: canRollBack(r),
  can_dismiss: canDismiss(r),
  can_abandon: canAbandon(r, now, leaseUntil),
  // At `health`: the call the admin makes through the override header (update-steps-deploy.mjs).
  probe: r.status === "running" && r.step === "health" ? (r.probe ?? null) : null,
});

/**
 * Takes the lease for `holder` (a request id) until `now + LEASE_MS`: `{ etag }`, or null when
 * another holder has a live one or won the race. Throws on R2 failure.
 */
export async function takeLease(bucket, holder, now) {
  const obj = await bucket.get(LEASE_KEY);
  let etag = null;
  if (obj) {
    const lease = JSON.parse(await obj.text());
    if (lease?.holder !== holder && Number.isFinite(lease?.expires_at) && lease.expires_at > now) return null;
    etag = obj.etag;
  }
  const put = await bucket.put(LEASE_KEY, JSON.stringify({ holder, expires_at: now + LEASE_MS }), { onlyIf: ifEtag(etag) });
  return put ? { etag: put.etag } : null;
}

/** When the lease ends (ms), or null when there is none. Throws on R2 failure. */
export async function leaseUntil(bucket) {
  const obj = await bucket.get(LEASE_KEY);
  const lease = obj ? JSON.parse(await obj.text()) : null;
  return Number.isFinite(lease?.expires_at) ? lease.expires_at : null;
}

/**
 * Whether `lease` (from takeLease) is still this request's, with at least `margin` ms left at
 * `now`: a long step re-checks before a write, so an expired lease never lets two writers in.
 * Throws on R2 failure.
 */
export async function holdsLease(bucket, lease, now, margin) {
  const obj = await bucket.get(LEASE_KEY);
  if (!obj || obj.etag !== lease?.etag) return false;
  const held = JSON.parse(await obj.text());
  return Number.isFinite(held?.expires_at) && held.expires_at > now + margin;
}

/** Gives the lease back (expired at once) if it is still the one taken; a lost one is left to expire. */
export async function dropLease(bucket, lease) {
  await bucket.put(LEASE_KEY, JSON.stringify({ holder: null, expires_at: 0 }), { onlyIf: ifEtag(lease.etag) });
}
