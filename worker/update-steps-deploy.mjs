
import { classify, CfError, scrub } from "./update-cloudflare.mjs";
import { bytes, send } from "./update-fetch.mjs";
import {
  bodyLength, canaryBody, checkBuckets, manifest, metadata, nextMigration, OVERRIDE_HEADER, overrideValue, pending, RECORD_SQL,
  UPLOAD_QUERY, versionBody,
} from "./update-plan.mjs";
import { splitSql } from "./update-sql.mjs";
import { advance, BLOB_FILE, Fail, freshNonce, Halt, loadIndex, stagedKey } from "./update-step-kit.mjs";
import { cloudflare, writeBody } from "./update-steps-assets.mjs";

export const PROBE_PATH = "/api/v1/update/probe";
const MAX_ANSWER = 256 * 1024;
const ID = /^[A-Za-z0-9-]{1,64}$/;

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
  const plan = versionBody(index, meta.ok, crypto.randomUUID().replaceAll("-", ""));
  const sent = { ...run, completion_jwt: null };
  let out;
  try {
    out = await streamJson(c, cf.scriptUrl(`/versions?${UPLOAD_QUERY.join("=")}`), plan, stagedKey(run, BLOB_FILE));
  } catch (e) {
    if (!(e instanceof CfError || e instanceof Halt)) throw e;
    if (refusedForGood(e)) throw new Fail("cloudflare_error", `version upload: ${e.message}`);
    const h = new Halt(e.code, e.message);
    h.keep = sent;
    throw h;
  }
  const id = out?.id;
  if (typeof id !== "string" || !ID.test(id)) throw new Fail("cloudflare_error", "version upload answered without an id");
  return advance({ ...sent, new_version_id: id }, "deploy_canary");
}

const TRANSIENT_4XX = [408, 429];
const SPENT_JWT = [10200, 10201];

const refusedForGood = (e) =>
  e instanceof CfError && e.status >= 400 && e.status < 500 && ![401, 403, ...TRANSIENT_4XX].includes(e.status) &&
  !["token_rejected", "rollback_first"].includes(e.code) && !e.cfCodes.some((c) => SPENT_JWT.includes(c));

async function streamJson(c, url, plan, blobKey) {
  const { readable, writable } = new FixedLengthStream(bodyLength(plan));
  const headers = { authorization: `Bearer ${c.token}`, "content-type": plan.content_type };
  let res, raw;
  try {
    [res] = await Promise.all([send("POST", url, headers, readable), writeBody(c.env.MEDIA, blobKey, plan, writable)]);
    raw = await bytes(res, MAX_ANSWER);
  } catch (e) {
    writable.abort(e).catch(() => {});
    if (e instanceof Halt) throw e;
    throw new CfError("cloudflare_error", scrub(`version upload: ${e?.message ?? e}`, c.token));
  }
  let doc = null;
  try {
    doc = JSON.parse(new TextDecoder().decode(raw));
  } catch {
  }
  if (res.status >= 200 && res.status < 300 && doc?.success !== false) return doc?.result ?? null;
  throw classify(res.status, doc, c.token);
}

export async function deployCanary(c, run) {
  const { s, cf } = cloudflare(c);
  await cf.call("POST", cf.scriptUrl("/deployments"), canaryBody(run.previous_version_id, run.new_version_id));
  const probe = { path: PROBE_PATH, header: OVERRIDE_HEADER, value: overrideValue(s.script, run.new_version_id), nonce: freshNonce() };
  return advance({ ...run, probe, health_tries: 0, health_passes: 0, canary_at: c.now }, "health", { health_tries: 0, health_ms: 0 });
}
