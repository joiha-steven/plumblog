
import { INDEX, moduleList, partsProblem } from "./plugin-modules.mjs";
import { scrub, tokenShaped } from "./update-cf-token.mjs";
import { api, CfError, site } from "./update-cloudflare.mjs";
import { TIMEOUT_MS } from "./update-fetch.mjs";
import { blogPatch, JOBS_BINDING, jobsApi, jobsNames } from "./update-jobs-cf.mjs";
import { busy, dropLease, holdsLease, holdsRestore, loadRun, takeLease } from "./update-state.mjs";

export const RPC_TIMEOUT_MS = 15_000;
export const UNINSTALL_BUDGET_MS = 60_000;
const LIMITS = { rpcMs: RPC_TIMEOUT_MS, uninstallMs: UNINSTALL_BUDGET_MS };
const MAX_LOGS = 10;
const DATE = /^\d{4}-\d{2}-\d{2}$/;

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

function within(promise, ms, what) {
  let timer;
  const late = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`${what}: no answer in ${ms} ms`)), ms);
  });
  return Promise.race([promise, late]).finally(() => clearTimeout(timer));
}

export const LOGS_OFF = { logpush: false, observability: { enabled: false, logs: { enabled: false, invocation_logs: false }, traces: { enabled: false } } };
const LEVELS = ["info", "warn", "error"];

export function logOnly(c, name) {
  let lines = 0;
  return {
    async call(request) {
      if (request?.op !== "log") return { result: "error", code: "plugin.unavailable" };
      if (++lines > MAX_LOGS) return { result: "error", code: "plugin.over_budget" };
      const code = String(request?.code ?? "").slice(0, 64);
      const level = String(request?.level ?? "").slice(0, 8);
      console.log(`${c.log} plugin.log plugin=${name} level=${level} entry=${code}`);
      if (LEVELS.includes(level)) c.logs?.push({ plugin: name, level, entry: code });
      return { result: "done" };
    },
  };
}

function withInstallState(info) {
  const carried = (Array.isArray(info?.plugins) ? info.plugins : []).filter((p) => typeof p?.installed === "string");
  const stale = Array.isArray(info?.stale) ? info.stale : [];
  return [...carried, ...stale].map((p) => p?.name).filter((n) => typeof n === "string");
}

export async function uninstallLeaving(c, known, done) {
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

export async function leaseFor(c) {
  let lease;
  try {
    lease = await takeLease(c.env.MEDIA, c.requestId, c.now);
  } catch (e) {
    return { error: "update.cloudflare_error", detail: scrub(`lease: ${e}`, c.token) };
  }
  return lease ? { body: { lease: lease.etag } } : { error: "update.run_busy", detail: "a run step holds the lease" };
}

export async function giveBack(c) {
  if (c.lease) await dropLease(c.env.MEDIA, c.lease);
  return { body: {} };
}

async function stillLeased(c, before, margin = TIMEOUT_MS) {
  let held;
  try {
    held = await holdsLease(c.env.MEDIA, c.lease, (c.clock ?? Date.now)(), margin);
  } catch (e) {
    throw new CfError("cloudflare_error", `lease: ${e}`);
  }
  if (!held) throw new CfError("run_busy", `the lease was lost before ${before}`);
}

export async function deployJobs(c) {
  const refuse = (code, detail) => ({ error: `update.${code}`, detail: scrub(detail, c.token) });
  if (!c.lease) return refuse("cloudflare_error", "no lease handed over");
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

async function checked(c, refuse, done) {
  const s = site(c.env);
  if (!s) return refuse("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME");
  if (!c.token) return refuse("token_missing", "no token passed");
  if (!tokenShaped(c.token)) return refuse("token_invalid", "not a token's shape");
  if (!Array.isArray(c.known)) return refuse("cloudflare_error", "no list of plugins still present");
  await stillLeased(c, "the deploy");
  return underLease(c, s, refuse, done);
}

function partial(c, done, e) {
  const detail = scrub(`done=${done.join(",")} failed=${e?.code ?? "internal"}: ${e?.message ?? e}`, c.token);
  console.error(`${c.log} plugin.jobs_partial ${detail}`);
  return { error: "update.partial", detail, extra: { done: [...done] } };
}

async function underLease(c, s, refuse, done) {
  let stored;
  try {
    stored = await loadRun(c.env.MEDIA);
  } catch (e) {
    return refuse("cloudflare_error", `run state: ${e}`);
  }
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
  const known = new Set([...c.known, ...ok.map((p) => p.name), ...skipped.map((p) => p.name)]);
  if (c.env[JOBS_BINDING]) {
    await stillLeased(c, "the uninstalls", (c.limits ?? LIMITS).uninstallMs + TIMEOUT_MS);
    await uninstallLeaving(c, known, done);
  }
  await stillLeased(c, "the upload");
  const metadata = { main_module: INDEX, compatibility_date: date, bindings: [{ type: "d1", name: "DB", id: db }], tags: [names.tag] };
  if (c.anonymous) Object.assign(metadata, LOGS_OFF);
  await cf.upload(names.worker, metadata, moduleList(c.runtime, ok));
  done.push("worker_uploaded");
  if (!bound) {
    await cf.noAddress(names.worker);
    done.push("address_off");
  }
  if (c.anonymous) {
    await cf.logsOff(names.worker, LOGS_OFF);
    done.push("logs_off");
  }
  if (!bound) {
    const fresh = await cf.blogSettings();
    await stillLeased(c, "the binding write");
    await cf.patchBlog(blogPatch(fresh, names));
  }
  const parts = ok.map((p) => ({ name: p.name, version: p.version }));
  console.log(`${c.log} jobs: deployed ${names.worker} parts=${parts.map((p) => p.name).join(",")} created=${!bound}`);
  return { body: { parts, skipped, created: !bound } };
}
