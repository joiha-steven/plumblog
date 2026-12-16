
import { authorization, scrub } from "./update-cf-token.mjs";
import { api, classify, CfError, site } from "./update-cloudflare.mjs";
import { bytes, send } from "./update-fetch.mjs";
import {
  ASSETS_QUERY, assetsBody, bodyLength, checkBuckets, FREE_BATCH_FILES, manifest, metadata, PART_END, planBatch,
} from "./update-plan.mjs";
import { advance, BLOB_FILE, Fail, Halt, loadIndex, stagedKey } from "./update-step-kit.mjs";

const enc = new TextEncoder();
const MAX_ANSWER = 64 * 1024;

export function cloudflare(c) {
  const s = site(c.env);
  if (!s) throw new Fail("cloudflare_error", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME");
  return { s, cf: api(c.bases.cloudflare, s, c.token) };
}

export async function assetsSession(c, run) {
  const index = await loadIndex(c.env.MEDIA, run);
  const { s, cf } = cloudflare(c);
  const version = await cf.call("GET", cf.scriptUrl(`/versions/${encodeURIComponent(run.previous_version_id)}`));
  const bindings = version?.resources?.bindings;
  if (!Array.isArray(bindings)) throw new Fail("cloudflare_error", "running version without resources.bindings");
  const meta = metadata(index, bindings, s.account, s.script, "");
  if (meta.error) throw new Fail("cloudflare_error", `running version: ${meta.error} ${meta.type ?? ""} ${meta.name ?? ""}`.trim());
  const session = await cf.call("POST", cf.scriptUrl("/assets-upload-session"), manifest(index));
  const jwt = session?.jwt;
  const raw = session?.buckets ?? [];
  const shaped = Array.isArray(raw) && raw.every((b) => Array.isArray(b) && b.every((h) => typeof h === "string"));
  if (typeof jwt !== "string" || !jwt || !shaped) throw new Fail("cloudflare_error", "assets session: no jwt or malformed buckets");
  const checked = checkBuckets(index, raw);
  if (checked.error) throw new Fail("cloudflare_error", `assets session: unknown hash ${checked.hash}`);
  const buckets = raw.filter((b) => b.length);
  const kept = { ...run, bindings, assets_jwt: jwt, buckets };
  if (!checked.ok) return advance({ ...kept, completion_jwt: jwt }, "bookmark");
  return advance(kept, "upload_assets", { files_done: 0, files_total: checked.ok });
}

export async function uploadAssets(c, run) {
  const index = await loadIndex(c.env.MEDIA, run);
  const plan = planBatch(index, run.buckets ?? [], c.plan === "free" ? FREE_BATCH_FILES : null);
  if (plan.error) throw new Fail("cloudflare_error", `unknown hash ${plan.hash}`);
  const { files, rest, finishes } = plan.ok;
  let jwt = null;
  if (files.length) jwt = await sendBatch(c, run, files);
  const done = (run.detail?.files_done ?? 0) + files.length;
  const next = { ...run, buckets: rest, detail: { ...run.detail, files_done: done } };
  if (!finishes) return next;
  if (typeof jwt !== "string" || !jwt) throw new Fail("cloudflare_error", "last asset batch answered without a completion jwt");
  return advance({ ...next, completion_jwt: jwt }, run.bookmark ? "upload_version" : "bookmark");
}

async function sendBatch(c, run, files) {
  const { s } = cloudflare(c);
  const boundary = crypto.randomUUID().replaceAll("-", "");
  const plan = assetsBody(files, boundary);
  const { readable, writable } = new FixedLengthStream(bodyLength(plan));
  const url = `${c.bases.cloudflare}/accounts/${s.account}/workers/assets/upload?${ASSETS_QUERY.join("=")}`;
  const headers = { ...authorization(run.assets_jwt), "content-type": plan.content_type };
  let res, raw;
  try {
    [res] = await Promise.all([send("POST", url, headers, readable), writeBody(c.env.MEDIA, stagedKey(run, BLOB_FILE), plan, writable)]);
    raw = await bytes(res, MAX_ANSWER);
  } catch (e) {
    writable.abort(e).catch(() => {});
    if (e instanceof Halt) throw e;
    throw new CfError("cloudflare_error", scrub(`assets upload: ${e?.message ?? e}`, run.assets_jwt));
  }
  let doc = null;
  try {
    doc = JSON.parse(new TextDecoder().decode(raw));
  } catch {
  }
  if (res.status >= 200 && res.status < 300 && doc?.success !== false) return doc?.result?.jwt ?? null;
  throw new CfError("cloudflare_error", classify(res.status, doc, run.assets_jwt).message, res.status);
}

export async function writeBody(bucket, key, plan, writable) {
  const w = writable.getWriter();
  try {
    for (const p of plan.parts) {
      await w.write(enc.encode(p.head));
      if (p.source.inline !== undefined) {
        await w.write(enc.encode(p.source.inline));
      } else {
        const obj = await bucket.get(key, { range: { offset: p.source.offset, length: p.source.length } });
        if (!obj) throw new Halt("state_unreadable", "staged blob missing");
        for await (const chunk of obj.body) await w.write(chunk);
      }
      await w.write(enc.encode(PART_END));
    }
    await w.write(enc.encode(plan.tail));
    await w.close();
  } catch (e) {
    await w.abort(e).catch(() => {});
    throw e;
  }
}
