// The run's steps that change the site (decision 2026-12-07-admin-update): a Time Travel
// bookmark of D1, the pack's migrations one file per request (one D1 batch each, so a file
// applies whole or not at all), the new version uploaded with the running version's bindings,
// then deployed at 0% next to the old one at 100%. From `migrate` on, a run is not cancelled.

import { authorization, scrub } from "./update-cf-token.mjs";
import { classify, CfError } from "./update-cloudflare.mjs";
import { bytes, send } from "./update-fetch.mjs";
import {
  bodyLength, canaryBody, checkBuckets, manifest, metadata, nextMigration, OVERRIDE_HEADER, overrideValue, pending, RECORD_SQL,
  UPLOAD_QUERY, versionBody,
} from "./update-plan.mjs";
import { splitSql } from "./update-sql.mjs";
import { advance, BLOB_FILE, Fail, freshNonce, Halt, loadIndex, stagedKey } from "./update-step-kit.mjs";
import { cloudflare, writeBody } from "./update-steps-assets.mjs";

/** The route the admin calls through the override header (crates/model api.rs `UpdateProbe`). */
export const PROBE_PATH = "/api/v1/update/probe";
// An upload answer is a few KB.
const MAX_ANSWER = 256 * 1024;
// Ids Cloudflare hands out: safe in a URL and inside the override header's quotes.
const ID = /^[A-Za-z0-9-]{1,64}$/;

/** `bookmark`: D1's Time Travel bookmark now, before any migration; kept on the run for a restore (`blog rollback --db`). */
export async function bookmark(c, run) {
  const { s, cf } = cloudflare(c);
  const db = (run.bindings ?? []).find((b) => b?.type === "d1" && b?.name === "DB");
  const id = db?.id ?? db?.database_id;
  if (typeof id !== "string" || !ID.test(id)) throw new Fail("cloudflare_error", "running version has no D1 id for DB");
  const out = await cf.call("GET", `${c.bases.cloudflare}/accounts/${s.account}/d1/database/${id}/time_travel/bookmark`);
  const mark = out?.bookmark;
  if (typeof mark !== "string" || !mark || mark.length > 200) throw new Fail("cloudflare_error", "time travel answered without a bookmark");
  return advance({ ...run, bookmark: mark, migrations_applied: [] }, "migrate");
}

/**
 * `migrate`, repeated: the first pack migration missing from `d1_migrations`, as ONE batch of
 * its statements and its `d1_migrations` row. D1 runs a batch as one transaction, so a failing
 * file leaves nothing of itself, and a resent request finds the row and skips the file.
 */
export async function migrate(c, run) {
  const index = await loadIndex(c.env.MEDIA, run);
  const db = c.env.DB;
  let applied;
  try {
    applied = (await db.prepare("SELECT name FROM d1_migrations").all()).results.map((r) => r.name);
  } catch (e) {
    throw new Halt("state_unreadable", `d1_migrations: ${e?.message ?? e}`);
  }
  const done = run.migrations_applied ?? [];
  const m = nextMigration(index, applied);
  if (!m) return advance(run, "upload_version");
  const obj = await c.env.MEDIA.get(stagedKey(run, BLOB_FILE), { range: { offset: m.offset, length: m.length } });
  if (!obj) throw new Halt("state_unreadable", "staged blob missing");
  const split = splitSql(await obj.text());
  if (split.error) throw new Fail("migration_failed", `${m.name}: a quote opened on line ${split.line} never closes`, { migration: m.name });
  try {
    await db.batch([...split.ok.map((q) => db.prepare(q)), db.prepare(RECORD_SQL).bind(m.name)]);
  } catch (e) {
    // Another request (a lease that expired mid-step) may have applied this file whole: its row says so.
    if (!(await isApplied(db, m.name))) throw new Fail("migration_failed", `${m.name}: ${e?.message ?? e}`, { migration: m.name });
    console.log(`${c.log} update: ${m.name} was applied by another request`);
  }
  const moved = { ...run, migrations_applied: [...done, m.name] };
  const left = pending(index, [...applied, m.name]).length;
  if (!left) return advance(moved, "upload_version");
  return { ...moved, detail: { migration: m.name, files_done: done.length + 1, files_total: done.length + 1 + left } };
}

async function isApplied(db, name) {
  try {
    return (await db.prepare("SELECT 1 AS hit FROM d1_migrations WHERE name = ?1").bind(name).first()) !== null;
  } catch {
    return false;
  }
}

// `blog deploy`'s plan probe (crates/cli plan.rs): only Workers Paid takes a CPU limit, and
// this one is the paid plan's own default.
const PROBE_LIMITS = { cpu_ms: 30_000 };
const FREE_REFUSAL = 100_328;
const limitRefused = (e) =>
  e instanceof CfError && e.status >= 400 && e.status < 500 && e.status !== 429 &&
  (e.cfCodes.includes(FREE_REFUSAL) || /cpu limit/i.test(e.message));

/**
 * Stores what the upload said, as `blog deploy` does: free is what the account says; paid is
 * taken on the first sighting or when the account just moved up, after that the owner's lower
 * choice stays. A failed write is logged, never a failed update.
 */
async function recordPlan(c, detected) {
  if (!detected) return;
  const db = c.env.DB;
  try {
    const { results } = await db.prepare("SELECT key, value_json FROM settings WHERE key IN ('cloudflare_plan', 'cloudflare_plan_detected')").all();
    const stored = (key) => results.find((r) => r.key === key)?.value_json;
    const [old, seen, now] = [stored("cloudflare_plan"), stored("cloudflare_plan_detected"), JSON.stringify(detected)];
    const plan = detected === "free" || old === undefined || seen !== '"paid"' ? now : old;
    const writes = [["cloudflare_plan_detected", now, seen], ["cloudflare_plan", plan, old]].filter(([, value, was]) => value !== was);
    if (!writes.length) return;
    const put = db.prepare(
      "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
    );
    await db.batch([
      db.prepare("UPDATE site SET content_version = content_version + 1 WHERE id = 1"),
      ...writes.map(([key, value]) => put.bind(key, value, c.now)),
    ]);
  } catch (e) {
    console.error(`${c.log} update: plan not stored: ${e?.message ?? e}`);
  }
}

/**
 * `upload_version`: the pack's modules as a new version of this Worker, with the running
 * version's bindings (secrets inherited, `bindings_inherit=strict`) and the assets' completion
 * JWT, streamed from the staged blob. A completion JWT works once: a request that sent it drops
 * it from the run whatever happened, and the retry opens a fresh session for the same manifest
 * (Cloudflare has every file now, so its JWT completes; if not, the run goes back to
 * `upload_assets`).
 */
export async function uploadVersion(c, run) {
  const index = await loadIndex(c.env.MEDIA, run);
  const { s, cf } = cloudflare(c);
  let jwt = run.completion_jwt;
  if (!jwt) {
    const session = await cf.call("POST", cf.scriptUrl("/assets-upload-session"), manifest(index));
    const buckets = Array.isArray(session?.buckets) ? session.buckets.filter((b) => Array.isArray(b) && b.length) : null;
    if (typeof session?.jwt !== "string" || !session.jwt || !buckets) throw new Fail("cloudflare_error", "assets session: no jwt or malformed buckets");
    const checked = checkBuckets(index, buckets);
    if (checked.error) throw new Fail("cloudflare_error", `assets session: unknown hash ${checked.hash}`);
    if (checked.ok) return advance({ ...run, assets_jwt: session.jwt, buckets }, "upload_assets", { files_done: 0, files_total: checked.ok });
    jwt = session.jwt;
  }
  const meta = metadata(index, run.bindings ?? [], s.account, s.script, jwt);
  if (meta.error) throw new Fail("cloudflare_error", `running version: ${meta.error} ${meta.type ?? ""} ${meta.name ?? ""}`.trim());
  const url = cf.scriptUrl(`/versions?${UPLOAD_QUERY.join("=")}`);
  const send = (metadata) =>
    streamJson(c, url, versionBody(index, metadata, crypto.randomUUID().replaceAll("-", "")), stagedKey(run, BLOB_FILE));
  const sent = { ...run, completion_jwt: null };
  let out;
  // The answer to the CPU limit says the plan; null: refused in words we do not know.
  let detected = "paid";
  try {
    try {
      out = await send({ ...meta.ok, limits: PROBE_LIMITS });
    } catch (e) {
      if (!limitRefused(e)) throw e;
      detected = e.cfCodes.includes(FREE_REFUSAL) ? "free" : null;
      if (!detected) console.log(`${c.log} update: plan not detected: ${e.message}`);
      out = await send(meta.ok);
    }
  } catch (e) {
    if (!(e instanceof CfError || e instanceof Halt)) throw e;
    if (refusedForGood(e)) throw new Fail("cloudflare_error", `version upload: ${e.message}`);
    // update-run.mjs saves `keep` before refusing: the JWT may be consumed.
    const h = new Halt(e.code, e.message);
    h.keep = sent;
    throw h;
  }
  const id = out?.id;
  if (typeof id !== "string" || !ID.test(id)) throw new Fail("cloudflare_error", "version upload answered without an id");
  await recordPlan(c, detected);
  return advance({ ...sent, new_version_id: id }, "deploy_canary");
}

// Statuses a retry may fix: a request timeout and a rate limit.
const TRANSIENT_4XX = [408, 429];
// A completion JWT already spent or unknown (a request that sent it died before saving the run):
// the retry opens a fresh assets session, so it is not a final refusal. 100312 is what Cloudflare
// answers for a spent one (measured 2026-12-14); the other two are kept.
const SPENT_JWT = [10200, 10201, 100312];

/**
 * A 4xx Cloudflare will answer again to the same upload (a bundle over the plan's size limit,
 * metadata it refuses): retrying only stalls the run past its bookmark, so it fails instead.
 * Token answers (401, 403, a token code, 10215) stay refusals the owner can fix and retry.
 */
const refusedForGood = (e) =>
  e instanceof CfError && e.status >= 400 && e.status < 500 && ![401, 403, ...TRANSIENT_4XX].includes(e.status) &&
  !["token_rejected", "newest_not_live"].includes(e.code) && !e.cfCodes.some((c) => SPENT_JWT.includes(c));

/** One multipart POST with the owner's token, the body streamed at its exact length; the answer's `result`. Throws CfError. */
async function streamJson(c, url, plan, blobKey) {
  const { readable, writable } = new FixedLengthStream(bodyLength(plan));
  const headers = { ...authorization(c.token), "content-type": plan.content_type };
  let res, raw;
  try {
    [res] = await Promise.all([send("POST", url, headers, readable), writeBody(c.env.MEDIA, blobKey, plan, writable)]);
    raw = await bytes(res, MAX_ANSWER);
  } catch (e) {
    // `send` failing early leaves the writer pending: end it so the R2 read stops.
    writable.abort(e).catch(() => {});
    if (e instanceof Halt) throw e;
    throw new CfError("cloudflare_error", scrub(`version upload: ${e?.message ?? e}`, c.token));
  }
  let doc = null;
  try {
    doc = JSON.parse(new TextDecoder().decode(raw));
  } catch {
    // Not JSON: judged by status alone.
  }
  if (res.status >= 200 && res.status < 300 && doc?.success !== false) return doc?.result ?? null;
  throw classify(res.status, doc, c.token);
}

/**
 * `deploy_canary`: the new version at 0% next to the old at 100% (sending it again is the same
 * deployment). Only requests with the override header reach the new version; the run then
 * waits at `health` with the probe the admin must make and a fresh nonce; `canary_at` starts the
 * health window.
 */
export async function deployCanary(c, run) {
  const { s, cf } = cloudflare(c);
  await cf.call("POST", cf.scriptUrl("/deployments"), canaryBody(run.previous_version_id, run.new_version_id));
  const probe = { path: PROBE_PATH, header: OVERRIDE_HEADER, value: overrideValue(s.script, run.new_version_id), nonce: freshNonce() };
  return advance({ ...run, probe, health_tries: 0, health_passes: 0, canary_at: c.now }, "health", { health_tries: 0, health_ms: 0 });
}
