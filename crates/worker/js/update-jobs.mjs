// deploy_jobs, the one assembler of the plugin Worker `<name>-jobs` (decision
// 2026-12-13-plugin-worker, part A; docs/architecture/plugin-server.md). The wasm hands over the
// switched-on server parts with their files; this uploads them with the runtime, under the
// updater's lease, with the updater's token. Rust takes the lease first (`leaseFor`), reads
// which plugins are present and on under it, then hands it to `deployJobs`, which re-checks it
// before each write: a list read before the lease could name a plugin installed since as gone. A blog without `JOBS` gets the D1, the Worker
// (no workers.dev address) and the binding, in that order; a failure midway leaves what was
// made, which the next deploy finds and reuses.

import { INDEX, moduleList, partsProblem } from "./plugin-modules.mjs";
import { scrub, tokenShaped } from "./update-cf-token.mjs";
import { api, CfError, site } from "./update-cloudflare.mjs";
import { TIMEOUT_MS } from "./update-fetch.mjs";
import { blogPatch, JOBS_BINDING, jobsApi, jobsNames } from "./update-jobs-cf.mjs";
import { busy, dropLease, holdsLease, holdsRestore, loadRun, takeLease } from "./update-state.mjs";

/** How long the running plugin Worker gets for `info()` and each `uninstall` (its own event limit). */
export const RPC_TIMEOUT_MS = 15_000;
/**
 * `info()` and every `uninstall` together. The uninstalls start only with this much of the lease
 * left plus one call's margin (TIMEOUT_MS) for the upload, and each re-checks the lease, so hung
 * calls never outlive it. The parts not reached keep their install state and get `uninstall` next deploy.
 */
export const UNINSTALL_BUDGET_MS = 60_000;
const LIMITS = { rpcMs: RPC_TIMEOUT_MS, uninstallMs: UNINSTALL_BUDGET_MS };
/** Log lines a leaving part may write during its `uninstall`, as for any event. */
const MAX_LOGS = 10;
const DATE = /^\d{4}-\d{2}-\d{2}$/;

/** `parts` split into those the upload can carry and those it cannot, with the reason code. */
export function splitParts(parts) {
  const ok = [];
  const skipped = [];
  for (const p of parts) {
    const problem = partsProblem([...ok, p]);
    if (problem) skipped.push({ name: String(p?.name ?? ""), reason: problem });
    else ok.push(p);
  }
  return { ok, skipped };
}

/** Rejects after `ms`, so a stuck plugin Worker never holds the deploy. */
function within(promise, ms, what) {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what}: no answer in ${ms} ms`)), ms);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

/** Logpush, Workers Logs and traces off: in the upload metadata and the script-settings call. */
export const LOGS_OFF = { logpush: false, observability: { enabled: false, logs: { enabled: false, invocation_logs: false }, traces: { enabled: false } } };
const LEVELS = ["info", "warn", "error"];

/** The handle a leaving part's `uninstall` gets: it answers `log` only (plugin-server.md, API v1). */
export function logOnly(c, name) {
  let lines = 0;
  return {
    async call(request) {
      if (request?.op !== "log") return { result: "error", code: "plugin.unavailable" };
      if (++lines > MAX_LOGS) return { result: "error", code: "plugin.over_budget" };
      const code = String(request?.code ?? "").slice(0, 64);
      const level = String(request?.level ?? "").slice(0, 8);
      console.log(`${c.log} plugin.log plugin=${name} level=${level} entry=${code}`);
      // The wasm writes these to the System log, as it does a dispatch's (`plugin.log`).
      if (LEVELS.includes(level)) c.logs?.push({ plugin: name, level, entry: code });
      return { result: "done" };
    },
  };
}

/** The names in `info()` that still have install state there: a carried part with an installed version, or a stale one. */
function withInstallState(info) {
  const carried = (Array.isArray(info?.plugins) ? info.plugins : []).filter((p) => typeof p?.installed === "string");
  const stale = Array.isArray(info?.stale) ? info.stale : [];
  return [...carried, ...stale].map((p) => p?.name).filter((n) => typeof n === "string");
}

/**
 * `uninstall` for each part the running plugin Worker carries or still has installed whose
 * package is gone. `known` names every plugin still here, switched on or off (switching off
 * keeps the data; only removing the package drops it). A part with no install state left
 * (the package delete route already sent `uninstall`) gets none. Each name is pushed to `done`
 * before its call: one that ran may have dropped tables, failed or not. Errors are logged
 * only: a failed `uninstall` never blocks the removal. A lease lost before a call throws
 * `run_busy` (stillLeased): no further `uninstall` is sent.
 */
export async function uninstallLeaving(c, known, done) {
  // A test shortens these (`c.limits`) and fakes the clock (`c.clock`); a deploy never does.
  const { rpcMs, uninstallMs } = c.limits ?? LIMITS;
  const now = c.clock ?? Date.now;
  const deadline = now() + uninstallMs;
  let info;
  try {
    info = await within(c.env[JOBS_BINDING].info(), rpcMs, "info");
  } catch (e) {
    console.error(`${c.log} plugin.jobs_info_failed: ${scrub(e?.message ?? e, c.token)}`);
    return [];
  }
  const leaving = [...new Set(withInstallState(info).filter((n) => !known.has(n)))].sort();
  for (const [i, name] of leaving.entries()) {
    if (now() + rpcMs > deadline) {
      console.error(`${c.log} plugin.uninstall_deferred plugins=${leaving.slice(i).join(",")} after ${uninstallMs} ms; the next deploy sends them`);
      break;
    }
    await stillLeased(c, `uninstall ${name}`, rpcMs);
    const event = { v: 1, id: `uninstall:${name}:${c.now}`, plugin: name, at: c.now, site: c.site, kind: "uninstall" };
    done.push(`uninstalled:${name}`);
    try {
      const report = await within(c.env[JOBS_BINDING].uninstall(event, logOnly(c, name)), rpcMs, `uninstall ${name}`);
      if (report?.outcome !== "ok") console.error(`${c.log} plugin.uninstall_failed plugin=${name} reason=${String(report?.code ?? report?.outcome)}`);
    } catch (e) {
      console.error(`${c.log} plugin.uninstall_failed plugin=${name} reason=${scrub(e?.message ?? e, c.token)}`);
    }
  }
  return leaving;
}

/** Rust's first call: `{ body: {lease} }` (the lease's etag) for this deploy, or `run_busy`. */
export async function leaseFor(c) {
  let lease;
  try {
    lease = await takeLease(c.env.MEDIA, c.requestId, c.now);
  } catch (e) {
    return { error: "update.cloudflare_error", detail: scrub(`lease: ${e}`, c.token) };
  }
  return lease ? { body: { lease: lease.etag } } : { error: "update.run_busy", detail: "a run step holds the lease" };
}

/** Gives back a lease Rust took and will not deploy under (its reads failed). Throws on R2 failure. */
export async function giveBack(c) {
  if (c.lease) await dropLease(c.env.MEDIA, c.lease);
  return { body: {} };
}

/** Throws `run_busy` unless this deploy still holds its lease, with `margin` ms left (one more call). */
async function stillLeased(c, before, margin = TIMEOUT_MS) {
  let held;
  try {
    held = await holdsLease(c.env.MEDIA, c.lease, (c.clock ?? Date.now)(), margin);
  } catch (e) {
    throw new CfError("cloudflare_error", `lease: ${e}`);
  }
  if (!held) throw new CfError("run_busy", `the lease was lost before ${before}`);
}

/**
 * `{ body: {parts, skipped, created} }`, or `{ error, detail }` (an `update.*` code; detail
 * token-free), under `c.lease` (from leaseFor), which it gives back. Never throws for a refusal.
 */
export async function deployJobs(c) {
  const refuse = (code, detail) => ({ error: `update.${code}`, detail: scrub(detail, c.token) });
  if (!c.lease) return refuse("cloudflare_error", "no lease handed over");
  // The Cloudflare writes that ran, in order: after the first, a failure is `partial`, never
  // "nothing changed", and the list goes to the log for the System log.
  const done = [];
  c.logs = [];
  try {
    return await checked(c, refuse, done);
  } catch (e) {
    if (done.length) return partial(c, done, e);
    if (!(e instanceof CfError)) throw e;
    return refuse(e.code, e.message);
  } finally {
    await dropLease(c.env.MEDIA, c.lease).catch((e) => console.error(`${c.log} jobs: lease not dropped: ${e}`));
  }
}

/** The refusals that need no Cloudflare call, then the deploy if the lease is still held. */
async function checked(c, refuse, done) {
  const s = site(c.env);
  // A Deploy-button blog has no account bindings until its first `blog deploy`, as the updater says.
  if (!s) return refuse("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME");
  if (!c.token) return refuse("token_missing", "no token passed");
  if (!tokenShaped(c.token)) return refuse("token_invalid", "not a token's shape");
  if (!Array.isArray(c.known)) return refuse("cloudflare_error", "no list of plugins still present");
  await stillLeased(c, "the deploy");
  return underLease(c, s, refuse, done);
}

/**
 * `update.partial`: what was done (`done`, in order) and what failed after it; logged, token-free.
 * `extra.done` (step ids only) goes to the client, so it can say what changed.
 */
function partial(c, done, e) {
  const detail = scrub(`done=${done.join(",")} failed=${e?.code ?? "internal"}: ${e?.message ?? e}`, c.token);
  console.error(`${c.log} plugin.jobs_partial ${detail}`);
  return { error: "update.partial", detail, extra: { done: [...done] } };
}

/** The deploy itself, under the lease; each write that ran goes to `done`. Throws CfError. */
async function underLease(c, s, refuse, done) {
  let stored;
  try {
    stored = await loadRun(c.env.MEDIA);
  } catch (e) {
    return refuse("cloudflare_error", `run state: ${e}`);
  }
  // A running update or one holding its rollback owns the Worker versions: wait for it.
  if (busy(stored?.run) || holdsRestore(stored?.run)) return refuse("run_busy", `update run ${stored.run.status} at ${stored.run.step}`);
  const { ok, skipped } = splitParts(c.parts);
  await api(c.bases.cloudflare, s, c.token).check();
  const cf = jobsApi(c.bases.cloudflare, s, c.token);
  const settings = await cf.blogSettings();
  const date = settings?.compatibility_date;
  if (typeof date !== "string" || !DATE.test(date)) return refuse("cloudflare_error", "blog settings: no compatibility_date");
  const bindings = Array.isArray(settings?.bindings) ? settings.bindings : [];
  const bound = Boolean(c.env[JOBS_BINDING]) || bindings.some((b) => b?.type === "service" && b?.name === JOBS_BINDING);
  const names = jobsNames(s.script);
  let db = await cf.findD1(names.d1);
  if (!db) {
    db = await cf.createD1(names.d1);
    done.push("d1_created");
  }
  // A switched-on part is known too; named again so a skipped one can never lose its tables.
  const known = new Set([...c.known, ...ok.map((p) => p.name), ...skipped.map((p) => p.name)]);
  if (c.env[JOBS_BINDING]) {
    // The checks above ran up to four calls since the first lease check: the uninstalls start
    // only with their whole budget left, plus the upload's call after them.
    await stillLeased(c, "the uninstalls", (c.limits ?? LIMITS).uninstallMs + TIMEOUT_MS);
    await uninstallLeaving(c, known, done);
  }
  await stillLeased(c, "the upload");
  const metadata = { main_module: INDEX, compatibility_date: date, bindings: [{ type: "d1", name: "DB", id: db }], tags: [names.tag] };
  // Anonymity mode: the upload itself already has logs off, so the new Worker never runs with
  // them on, even before the PATCH below or when it is refused.
  if (c.anonymous) Object.assign(metadata, LOGS_OFF);
  await cf.upload(names.worker, metadata, moduleList(c.runtime, ok));
  done.push("worker_uploaded");
  if (!bound) {
    await cf.noAddress(names.worker);
    done.push("address_off");
  }
  if (c.anonymous) {
    // Anonymity mode: Cloudflare keeps no logs or traces of the plugin Worker either, after
    // every upload (the CLI's `blog deploy` does the same, crates/cli/src/anonymity.rs).
    await cf.logsOff(names.worker, LOGS_OFF);
    done.push("logs_off");
  }
  if (!bound) {
    // The binding list is read again right before the write: one read earlier could be stale,
    // and a failed read throws, so the blog's bindings are never written from a guess.
    const fresh = await cf.blogSettings();
    await stillLeased(c, "the binding write");
    await cf.patchBlog(blogPatch(fresh, names));
  }
  const parts = ok.map((p) => ({ name: p.name, version: p.version }));
  console.log(`${c.log} jobs: deployed ${names.worker} parts=${parts.map((p) => p.name).join(",")} created=${!bound}`);
  return { body: { parts, skipped, created: !bound } };
}
