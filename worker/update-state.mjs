
import { STATE_PREFIX, STEPS } from "./update-plan.mjs";

export const RUN_KEY = `${STATE_PREFIX}run.json`;
export const LEASE_KEY = `${STATE_PREFIX}lease.json`;
export const LEASE_MS = 180_000;
const ifEtag = (etag) => (etag === null ? new Headers({ "if-none-match": "*" }) : { etagMatches: etag });

export async function loadRun(bucket) {
  const obj = await bucket.get(RUN_KEY);
  if (!obj) return null;
  const run = JSON.parse(await obj.text());
  if (typeof run?.id !== "string" || !STEPS.includes(run.step) || typeof run.status !== "string") {
    throw new Error("run.json: not a run");
  }
  return { run, etag: obj.etag };
}

export async function saveRun(bucket, run, etag) {
  const put = await bucket.put(RUN_KEY, JSON.stringify(run), { onlyIf: ifEtag(etag) });
  return put?.etag ?? null;
}

export const busy = (run) => run?.status === "running";

const CANARY = STEPS.indexOf("deploy_canary");
const rank = (r) => STEPS.indexOf(r.step);

export const canCancel = (r) => r.status === "running" && !r.bookmark && (r.migrations_applied ?? []).length === 0;
export const canRollBack = (r) => (r.status === "running" || r.status === "failed") && rank(r) >= CANARY;
export const holdsRestore = (r) => Boolean(r) && !r.dismissed && ((r.status === "failed" && (Boolean(r.bookmark) || rank(r) >= CANARY)) || (r.status === "rolled_back" && Boolean(r.bookmark)));
export const canDismiss = (r) => !r.dismissed && (r.status === "rolled_back" || r.status === "cancelled" || (r.status === "failed" && !canRollBack(r)));
export const STALL_MS = 600_000;
export const canAbandon = (r, now, leaseUntil) =>
  r.status === "running" && Boolean(r.bookmark) && rank(r) < CANARY && !(leaseUntil > now) && now - (r.moved_at ?? r.started_at ?? 0) > STALL_MS;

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
  migrated: (r.migrations_applied ?? []).length > 0,
  previous_version_id: r.previous_version_id,
  can_cancel: canCancel(r),
  can_roll_back: canRollBack(r),
  can_dismiss: canDismiss(r),
  can_abandon: canAbandon(r, now, leaseUntil),
  probe: r.status === "running" && r.step === "health" ? (r.probe ?? null) : null,
});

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

export async function leaseUntil(bucket) {
  const obj = await bucket.get(LEASE_KEY);
  const lease = obj ? JSON.parse(await obj.text()) : null;
  return Number.isFinite(lease?.expires_at) ? lease.expires_at : null;
}

export async function holdsLease(bucket, lease, now, margin) {
  const obj = await bucket.get(LEASE_KEY);
  if (!obj || obj.etag !== lease?.etag) return false;
  const held = JSON.parse(await obj.text());
  return Number.isFinite(held?.expires_at) && held.expires_at > now + margin;
}

export async function dropLease(bucket, lease) {
  await bucket.put(LEASE_KEY, JSON.stringify({ holder: null, expires_at: 0 }), { onlyIf: ifEtag(lease.etag) });
}
