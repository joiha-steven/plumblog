// deploy_jobs, the one assembler of the plugin Worker `<name>-jobs` (decision
// 2026-12-13-plugin-worker, part A; docs/architecture/plugin-server.md). The wasm hands over the
// switched-on server parts with their files; this uploads them with the runtime, under the
// updater's lease, with the updater's token. A blog without `JOBS` gets the D1, the Worker
// (no workers.dev address) and the binding, in that order; a failure midway leaves what was
// made, which the next deploy finds and reuses.

import { INDEX, moduleList, partsProblem } from "./plugin-modules.mjs";
import { api, CfError, scrub, site, tokenShaped } from "./update-cloudflare.mjs";
import { blogPatch, JOBS_BINDING, jobsApi, jobsNames } from "./update-jobs-cf.mjs";
import { busy, dropLease, holdsRestore, loadRun, takeLease } from "./update-state.mjs";

/** How long the running plugin Worker gets for `info()` and each `uninstall` (its own event limit). */
export const RPC_TIMEOUT_MS = 15_000;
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

/** The handle a leaving part's `uninstall` gets: it answers `log` only (plugin-server.md, API v1). */
export function logOnly(c, name) {
  let lines = 0;
  return {
    async call(request) {
      if (request?.op !== "log") return { result: "error", code: "plugin.unavailable" };
      if (++lines > MAX_LOGS) return { result: "error", code: "plugin.over_budget" };
      const code = String(request?.code ?? "").slice(0, 64);
      console.log(`${c.log} plugin.log plugin=${name} level=${String(request?.level ?? "").slice(0, 8)} entry=${code}`);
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
 * only: a failed `uninstall` never blocks the removal.
 */
export async function uninstallLeaving(c, known, done) {
  let info;
  try {
    info = await within(c.env[JOBS_BINDING].info(), RPC_TIMEOUT_MS, "info");
  } catch (e) {
    console.error(`${c.log} plugin.jobs_info_failed: ${scrub(e?.message ?? e, c.token)}`);
    return [];
  }
  const leaving = [...new Set(withInstallState(info).filter((n) => !known.has(n)))].sort();
  for (const name of leaving) {
    const event = { v: 1, id: `uninstall:${name}:${c.now}`, plugin: name, at: c.now, site: c.site, kind: "uninstall" };
    done.push(`uninstalled:${name}`);
    try {
      const report = await within(c.env[JOBS_BINDING].uninstall(event, logOnly(c, name)), RPC_TIMEOUT_MS, `uninstall ${name}`);
      if (report?.outcome !== "ok") console.error(`${c.log} plugin.uninstall_failed plugin=${name} reason=${String(report?.code ?? report?.outcome)}`);
    } catch (e) {
      console.error(`${c.log} plugin.uninstall_failed plugin=${name} reason=${scrub(e?.message ?? e, c.token)}`);
    }
  }
  return leaving;
}

/** `{ body: {parts, skipped, created} }`, or `{ error, detail }` (an `update.*` code; detail token-free). Never throws for a refusal. */
export async function deployJobs(c) {
  const refuse = (code, detail) => ({ error: `update.${code}`, detail: scrub(detail, c.token) });
  const s = site(c.env);
  if (!s) return refuse("cloudflare_error", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME");
  if (!c.token) return refuse("token_missing", "no pasted or remembered token");
  if (!tokenShaped(c.token)) return refuse("token_invalid", "not a token's shape");
  if (!Array.isArray(c.known)) return refuse("cloudflare_error", "no list of plugins still present");
  const bucket = c.env.MEDIA;
  let lease;
  try {
    lease = await takeLease(bucket, c.requestId, c.now);
  } catch (e) {
    return refuse("cloudflare_error", `lease: ${e}`);
  }
  if (!lease) return refuse("run_busy", "a run step holds the lease");
  // The Cloudflare writes that ran, in order: after the first, a failure is `partial`, never
  // "nothing changed", and the list goes to the log for the System log.
  const done = [];
  try {
    return await underLease(c, s, refuse, done);
  } catch (e) {
    if (done.length) return partial(c, done, e);
    if (!(e instanceof CfError)) throw e;
    return refuse(e.code, e.message);
  } finally {
    await dropLease(bucket, lease).catch((e) => console.error(`${c.log} jobs: lease not dropped: ${e}`));
  }
}

/** `update.partial`: what was done (`done`, in order) and what failed after it; logged, token-free. */
function partial(c, done, e) {
  const detail = scrub(`done=${done.join(",")} failed=${e?.code ?? "internal"}: ${e?.message ?? e}`, c.token);
  console.error(`${c.log} plugin.jobs_partial ${detail}`);
  return { error: "update.partial", detail };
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
  if (c.env[JOBS_BINDING]) await uninstallLeaving(c, known, done);
  const metadata = { main_module: INDEX, compatibility_date: date, bindings: [{ type: "d1", name: "DB", id: db }], tags: [names.tag] };
  await cf.upload(names.worker, metadata, moduleList(c.runtime, ok));
  done.push("worker_uploaded");
  if (!bound) {
    await cf.noAddress(names.worker);
    done.push("address_off");
    // The binding list is read again right before the write: one read earlier could be stale,
    // and a failed read throws, so the blog's bindings are never written from a guess.
    await cf.patchBlog(blogPatch(await cf.blogSettings(), names));
  }
  const parts = ok.map((p) => ({ name: p.name, version: p.version }));
  console.log(`${c.log} jobs: deployed ${names.worker} parts=${parts.map((p) => p.name).join(",")} created=${!bound}`);
  return { body: { parts, skipped, created: !bound } };
}
