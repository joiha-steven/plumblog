// crates/release `Index::validate`, the JS twin (decision 2026-12-07-update-js): everything
// about a pack index that can be checked without the blob, with the same `at` labels and
// problems, plus the constants and version rules both sides share.

export const FORMAT = 1;
export const MIN_FROM = "0.1.2";
export const MAX_INDEX_BYTES = 4 * 1024 * 1024;
export const MAX_ASSET_BYTES = 25 * 1024 * 1024;
export const MAX_MODULE_BYTES = 64 * 1024 * 1024;
export const MAX_MIGRATION_BYTES = 4 * 1024 * 1024;
export const MAX_HEADERS_BYTES = 256 * 1024;
export const MAX_ASSETS = 100_000;
export const MAX_BLOB_BYTES = 1024 * 1024 * 1024;
export const SUMS_MAX_BYTES = 64 * 1024;
export const JS_MODULE = "application/javascript+module";
export const WASM_MODULE = "application/wasm";

const enc = new TextEncoder();

/** `X.Y.Z` or `vX.Y.Z`, numbers only: `[x, y, z]` or null. */
export function parseVersion(s) {
  const p = (s.startsWith("v") ? s.slice(1) : s).split(".");
  if (p.length !== 3 || !p.every((x) => /^[0-9]{1,9}$/.test(x))) return null;
  return p.map(Number);
}
export const versionString = (v) => v.join(".");
export const compareVersions = (a, b) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2];
export const blobName = (v) => `plumblog-update-v${versionString(v)}.blob`;
export const indexName = (v) => `plumblog-update-v${versionString(v)}.json`;

export const isLowerHex = (s, len) => s.length === len && /^[0-9a-f]*$/.test(s);
/** A release file name: ASCII letters, digits, `.`, `_`, `-`; not starting with `.`. */
export const isSafeName = (name) => name.length <= 255 && !name.startsWith(".") && /^[A-Za-z0-9._-]+$/.test(name);

/** `NNNN_name.sql`, as in `migrations/`. */
const isMigrationName = (n) => n.length > 9 && /^[0-9]{4}_[a-z0-9_]*\.sql$/.test(n);

// `/a/b.css`: absolute, no empty, `.` or `..` segment, only the characters package-release
// allows, so no `%`, `?`, `#`, space or non-ASCII can change its meaning in a URL.
const isAssetPath = (p) =>
  p.length <= 1024 &&
  /^[A-Za-z0-9._/@+-]*$/.test(p) &&
  p.startsWith("/") &&
  p
    .slice(1)
    .split("/")
    .every((s) => s && s !== "." && s !== "..");

const TOKEN = /^[A-Za-z0-9!#$&^_.+-]+$/;
const isContentType = (ct) => {
  const cut = ct.indexOf("/");
  return ct.length <= 128 && cut >= 0 && TOKEN.test(ct.slice(0, cut)) && TOKEN.test(ct.slice(cut + 1));
};

const isDate = (d) => {
  const m = /^([0-9]{4})-([0-9]{2})-([0-9]{2})$/.exec(d);
  return !!m && +m[2] >= 1 && +m[2] <= 12 && +m[3] >= 1 && +m[3] <= 31;
};

const encodedLen = (n) => ((n + 2n) / 3n) * 4n;
const problem = (at, p) => ({ at, problem: p });

// Names in strictly increasing order (all ASCII here, so UTF-16 order is byte order).
function checkOrder(what, names) {
  for (let k = 1; k < names.length; k++) {
    if (names[k - 1] === names[k]) return problem(`${what} ${names[k]}`, "duplicate");
    if (names[k - 1] > names[k]) return problem(`${what} ${names[k]}`, "order");
  }
  return null;
}

function validateWorker(w) {
  if (!isDate(w.compatibility_date)) return problem("worker", "date");
  if (!w.modules.length) return problem("worker", "empty");
  for (const m of w.modules) {
    const at = `module ${m.name}`;
    const dot = m.name.lastIndexOf(".");
    const ext = dot < 0 ? null : m.name.slice(dot + 1);
    const want = ext === "js" || ext === "mjs" ? JS_MODULE : ext === "wasm" ? WASM_MODULE : null;
    if (!want || !isSafeName(m.name)) return problem(at, "name");
    if (m.content_type !== want) return problem(at, "content_type");
    if (m.length > BigInt(MAX_MODULE_BYTES)) return problem(at, "too_large");
  }
  const order = checkOrder("module", w.modules.map((m) => m.name));
  if (order) return order;
  const main = w.modules.find((m) => m.name === w.main_module);
  if (!main || main.content_type !== JS_MODULE) return problem(`module ${w.main_module}`, "main_module");
  if (!w.modules.some((m) => m.content_type === WASM_MODULE)) return problem("worker", "no_wasm");
  return null;
}

function validateMigrations(list) {
  if (!list.length) return problem("migrations", "empty");
  for (const m of list) {
    if (!isMigrationName(m.name)) return problem(`migration ${m.name}`, "name");
    if (m.length > BigInt(MAX_MIGRATION_BYTES)) return problem(`migration ${m.name}`, "too_large");
  }
  return checkOrder("migration", list.map((m) => m.name));
}

function validateAssets(a) {
  if (a.headers !== null && enc.encode(a.headers).length > MAX_HEADERS_BYTES) return problem("assets.headers", "too_large");
  if (a.files.length > MAX_ASSETS) return problem("assets", "too_large");
  for (const f of a.files) {
    const at = `asset ${f.path}`;
    if (!isAssetPath(f.path)) return problem(at, "name");
    if (!isLowerHex(f.hash, 32)) return problem(at, "hash");
    if (!isContentType(f.content_type)) return problem(at, "content_type");
    if (f.size > BigInt(MAX_ASSET_BYTES)) return problem(at, "too_large");
    if (f.length !== encodedLen(f.size)) return problem(at, "length");
  }
  return checkOrder("asset", a.files.map((f) => f.path));
}

// The entries tile the blob: each starts where the previous ended, the last ends at its size.
function validateTiling(index) {
  const entries = [
    ...index.worker.modules.map((m) => [`module ${m.name}`, m]),
    ...index.migrations.map((m) => [`migration ${m.name}`, m]),
    ...index.assets.files.map((f) => [`asset ${f.path}`, f]),
  ];
  let end = 0n;
  for (const [at, { offset, length }] of entries) {
    if (offset > end) return problem(at, "gap");
    if (offset < end) return problem(at, "overlap");
    end = offset + length;
    if (end > index.blob.size) return problem(at, "end");
  }
  return end === index.blob.size ? null : problem("blob", "end");
}

/**
 * crates/release `Index::validate` on a freshly read index (u64 fields as BigInt): the first
 * problem as `{ at, problem }`, or null.
 */
export function validate(index) {
  if (index.format !== BigInt(FORMAT)) return { ...problem("format", "format"), format: Number(index.format) };
  // Bare `X.Y.Z`: `vX.Y.Z` would be a second spelling of one version.
  const parse = (s) => (s.startsWith("v") ? null : parseVersion(s));
  const version = parse(index.version);
  if (!version) return problem("version", "version");
  const minFrom = parse(index.min_from);
  if (!minFrom) return problem("min_from", "version");
  if (compareVersions(minFrom, version) > 0) return problem("min_from", "min_from");
  if (!isLowerHex(index.commit, 40)) return problem("commit", "commit");
  if (index.blob.name !== blobName(version)) return problem("blob", "blob_name");
  if (!isLowerHex(index.blob.sha256, 64)) return problem("blob", "hash");
  if (index.blob.size > BigInt(MAX_BLOB_BYTES)) return problem("blob", "too_large");
  return (
    validateWorker(index.worker) ??
    validateMigrations(index.migrations) ??
    validateAssets(index.assets) ??
    validateTiling(index)
  );
}
