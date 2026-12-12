
export const FREE_BATCH_FILES = 5;
export const STATE_PREFIX = "_plumblog/update/";
export const RECORD_SQL = 'INSERT INTO "d1_migrations" (name) values (?)';
export const ASSETS_QUERY = ["base64", "true"];
export const UPLOAD_QUERY = ["bindings_inherit", "strict"];
export const ACCOUNT_BINDING = "CF_ACCOUNT_ID";
export const SCRIPT_BINDING = "CF_SCRIPT_NAME";
export const KEEP_BINDINGS = ["secret_text", "secret_key"];
export const REQUIRED = [
  ["d1", "DB"],
  ["r2_bucket", "MEDIA"],
  ["assets", "ASSETS"],
  ["version_metadata", "CF_VERSION_METADATA"],
];
export const VERSION_HEADER = "x-plumblog-version";
export const OVERRIDE_HEADER = "Cloudflare-Workers-Version-Overrides";
export const HEALTH_PATH = "/healthz";
export const HEALTH_WINDOW_MS = 180_000;
export const HEALTH_PASSES = 3;
export const MAX_HEALTH_TRIES = 120;
export const PART_END = "\r\n";

export const STEPS = [
  "verify_sums", "fetch_index", "fetch_blob", "assets_session", "upload_assets", "bookmark",
  "migrate", "upload_version", "deploy_canary", "health", "promote", "cleanup",
];
export const STATUSES = ["running", "done", "failed", "rolled_back", "cancelled"];
export const CODES = [
  "token_missing", "token_rejected", "account_mismatch", "signature_invalid", "hash_mismatch",
  "older_release", "min_from", "pack_invalid", "cloudflare_error", "migration_failed",
  "health_failed", "health_timeout", "run_busy", "run_missing", "stalled",
];
export const BLOCKED = ["older", "same", "min_from", "no_pack", "format", "github_unreachable"];
export const nextStep = (step) => STEPS[STEPS.indexOf(step) + 1] ?? null;

export function manifest(index) {
  return { manifest: Object.fromEntries(index.assets.files.map((a) => [a.path, { hash: a.hash, size: a.size }])) };
}

export function checkBuckets(index, buckets) {
  const known = new Set(index.assets.files.map((a) => a.hash));
  let n = 0;
  for (const h of buckets.flat()) {
    if (!known.has(h)) return { error: "unknown_hash", hash: h };
    n++;
  }
  return { ok: n };
}

export function planBatch(index, buckets, maxFiles) {
  const rest = buckets.filter((b) => b.length).map((b) => [...b]);
  if (!rest.length) return { ok: { files: [], rest, finishes: true } };
  const first = rest[0];
  const take = Math.min(maxFiles === null ? first.length : Math.max(maxFiles, 1), first.length);
  const hashes = first.splice(0, take);
  if (!first.length) rest.shift();
  const files = [];
  for (const h of hashes) {
    const a = index.assets.files.find((f) => f.hash === h);
    if (!a) return { error: "unknown_hash", hash: h };
    files.push(a);
  }
  return { ok: { files, rest, finishes: !rest.length } };
}

export const pending = (index, applied) => index.migrations.filter((m) => !applied.includes(m.name));
export const nextMigration = (index, applied) => pending(index, applied)[0] ?? null;

const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const field = (b, k) => (isObject(b) && Object.hasOwn(b, k) && typeof b[k] === "string" ? b[k] : null);

export function metadata(index, running, account, script, completionJwt) {
  const bindings = [];
  for (const b of running) {
    const [type, name] = [field(b, "type"), field(b, "name")];
    if (type === null || name === null) return { error: "malformed" };
    if (name === ACCOUNT_BINDING || name === SCRIPT_BINDING) continue;
    bindings.push(KEEP_BINDINGS.includes(type) ? { name, type: "inherit" } : b);
  }
  for (const [type, name] of REQUIRED) {
    if (!running.some((b) => field(b, "type") === type && field(b, "name") === name)) {
      return { error: "missing", type, name };
    }
  }
  bindings.push({ name: ACCOUNT_BINDING, text: account, type: "plain_text" });
  bindings.push({ name: SCRIPT_BINDING, text: script, type: "plain_text" });
  const h = index.assets.headers;
  const assets = h === null ? { jwt: completionJwt } : { config: { _headers: h }, jwt: completionJwt };
  return {
    ok: {
      assets,
      bindings,
      compatibility_date: index.worker.compatibility_date,
      keep_bindings: KEEP_BINDINGS,
      main_module: index.worker.main_module,
    },
  };
}

const byCodePoint = (a, b) => {
  const x = [...a];
  const y = [...b];
  for (let k = 0; k < Math.min(x.length, y.length); k++) {
    const d = x[k].codePointAt(0) - y[k].codePointAt(0);
    if (d) return d;
  }
  return x.length - y.length;
};
export function canonicalJson(v) {
  if (Array.isArray(v)) return `[${v.map(canonicalJson).join(",")}]`;
  if (isObject(v)) {
    const keys = Object.keys(v).sort(byCodePoint);
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonicalJson(v[k])}`).join(",")}}`;
  }
  return JSON.stringify(v);
}

export const isBoundary = (b) => /^[A-Za-z0-9]{1,70}$/.test(b);

const head = (boundary, name, filename, type) =>
  `--${boundary}\r\nContent-Disposition: form-data; name="${name}"` +
  `${filename === null ? "" : `; filename="${filename}"`}\r\nContent-Type: ${type}\r\n\r\n`;
const body = (boundary, parts) => ({
  content_type: `multipart/form-data; boundary=${boundary}`,
  parts,
  tail: `--${boundary}--\r\n`,
});
const blobPart = (boundary, name, type, e) => ({
  head: head(boundary, name, name, type),
  source: { offset: e.offset, length: e.length },
});

export function versionBody(index, meta, boundary) {
  const parts = [{ head: head(boundary, "metadata", null, "application/json"), source: { inline: canonicalJson(meta) } }];
  for (const m of index.worker.modules) parts.push(blobPart(boundary, m.name, m.content_type, m));
  return body(boundary, parts);
}

export const assetsBody = (files, boundary) => body(boundary, files.map((a) => blobPart(boundary, a.hash, a.content_type, a)));

const enc = new TextEncoder();
export function bodyLength(b) {
  let n = enc.encode(b.tail).length;
  for (const p of b.parts) {
    n += enc.encode(p.head).length + PART_END.length;
    n += p.source.inline === undefined ? p.source.length : enc.encode(p.source.inline).length;
  }
  return n;
}

export function bodyBytes(b, blob) {
  const chunks = [];
  for (const p of b.parts) {
    chunks.push(enc.encode(p.head));
    chunks.push(p.source.inline === undefined ? blob.subarray(p.source.offset, p.source.offset + p.source.length) : enc.encode(p.source.inline));
    chunks.push(enc.encode(PART_END));
  }
  chunks.push(enc.encode(b.tail));
  const out = new Uint8Array(chunks.reduce((n, c) => n + c.length, 0));
  chunks.reduce((at, c) => (out.set(c, at), at + c.length), 0);
  return out;
}

const deployment = (versions) => ({
  strategy: "percentage",
  versions: versions.map(([id, p]) => ({ percentage: p, version_id: id })),
});
export const canaryBody = (oldId, newId) => deployment([[oldId, 100], [newId, 0]]);
export const promoteBody = (newId) => deployment([[newId, 100]]);
export const rollbackBody = (oldId) => deployment([[oldId, 100]]);
export const overrideValue = (script, version) => `${script}="${version}"`;

export function health({ proof, status, seen, newId, passes, elapsedMs, tries }) {
  if (seen === newId && status !== null && status >= 500) return "unhealthy";
  if (elapsedMs >= HEALTH_WINDOW_MS || tries + 1 >= MAX_HEALTH_TRIES) return "timeout";
  if (proof && passes + 1 >= HEALTH_PASSES) return "healthy";
  return proof ? "pass" : "retry";
}
