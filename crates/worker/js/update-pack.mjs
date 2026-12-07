// SHA256SUMS, the update pack index and the release gate, the JS twin of crates/release `sums`,
// `pack` (validate, verify_blob) and `update::gate` (decision 2026-12-07-update-js). Same
// refusals, codes and `at` labels; the shared fixtures (crates/release/fixtures) hold both.
// Fallible functions return `{ ok }` or `{ error, ... }`, never throw.

import { b64decode, trustedField } from "./update-minisign.mjs";
import { JsonError, parseJson, reader } from "./update-json.mjs";
import {
  FORMAT, MAX_INDEX_BYTES, SUMS_MAX_BYTES, blobName, compareVersions, indexName, isLowerHex, isSafeName,
  parseVersion, validate,
} from "./update-validate.mjs";

export * from "./update-validate.mjs";

const enc = new TextEncoder();
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export async function sha256Hex(bytes) {
  const d = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return [...d].map((b) => b.toString(16).padStart(2, "0")).join("");
}


/**
 * `SHA256SUMS` text: `{ ok: [[name, sha256], ...] }` in file order, or `{ error: "too_large" |
 * "empty" | "bad_line" | "bad_hash" | "unsafe_name" (with `line`, 1-based) | "duplicate" (with `name`) }`.
 */
export function parseSums(text) {
  if (enc.encode(text).length > SUMS_MAX_BYTES) return { error: "too_large" };
  const lines = text.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  const entries = [];
  for (const [k, l] of lines.entries()) {
    const line = k + 1;
    const cut = l.indexOf("  ");
    if (cut < 0) return { error: "bad_line", line };
    const hash = l.slice(0, cut);
    const name = l.slice(cut + 2);
    if (!isLowerHex(hash, 64)) return { error: "bad_hash", line };
    if (!isSafeName(name)) return { error: "unsafe_name", line };
    if (entries.some(([e]) => e === name)) return { error: "duplicate", name };
    entries.push([name, hash]);
  }
  return entries.length ? { ok: entries } : { error: "empty" };
}
export const sumsGet = (entries, name) => entries.find(([n]) => n === name)?.[1] ?? null;

// Rust's `Path::extension`, for validated asset paths: none for `.name` or a name without `.`.
const extension = (path) => {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1) : "";
};

/** Cloudflare's asset hash from the base64 text (bytes): SHA-256 of text + extension, 32 hex. */
export async function assetHashBase64(b64, path) {
  const ext = enc.encode(extension(path));
  const input = new Uint8Array(b64.length + ext.length);
  input.set(b64);
  input.set(ext, b64.length);
  return (await sha256Hex(input)).slice(0, 32);
}

const S = reader;
function readIndex(bytes) {
  const r = S(bytes);
  const s = r.str;
  const n = r.u64;
  const module = r.struct([["name", s], ["content_type", s], ["offset", n], ["length", n]]);
  const migration = r.struct([["name", s], ["offset", n], ["length", n]]);
  const asset = r.struct([["path", s], ["hash", s], ["size", n], ["content_type", s], ["offset", n], ["length", n]]);
  return r.struct([
    ["format", r.u32],
    ["version", s],
    ["commit", s],
    ["min_from", s],
    ["blob", r.struct([["name", s], ["sha256", s], ["size", n]])],
    ["worker", r.struct([["main_module", s], ["compatibility_date", s], ["modules", r.vec(module)]])],
    ["migrations", r.vec(migration)],
    ["assets", r.struct([["headers", r.optStr, true], ["files", r.vec(asset)]])],
  ]);
}

// serde's first pass, `{format: u32}` alone: other fields are skipped, not read.
function readFormat(bytes, node) {
  const r = S(bytes);
  if (node.t === "arr" && node.items.length === 1) return r.u32(node.items[0]);
  if (node.t !== "obj") throw new JsonError("expected an object");
  const found = node.entries.filter(([k]) => k === "format");
  if (found.length !== 1) throw new JsonError(found.length ? "duplicate field `format`" : "missing field `format`");
  return r.u32(found[0][1]);
}

const toNumbers = (v) =>
  typeof v === "bigint"
    ? Number(v)
    : Array.isArray(v)
      ? v.map(toNumbers)
      : v && typeof v === "object"
        ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, toNumbers(x)]))
        : v;

/**
 * Parses and validates an index file (Uint8Array): `{ ok: index }` (numbers as Number), or
 * `{ error: { at, problem, format?, message? } }` with crates/release's `Problem` in snake_case.
 */
export function parseIndex(bytes) {
  if (bytes.length > MAX_INDEX_BYTES) return { error: { at: "index", problem: "too_large" } };
  let index;
  try {
    const root = parseJson(bytes);
    const format = readFormat(bytes, root);
    if (format !== BigInt(FORMAT)) return { error: { at: "format", problem: "format", format: Number(format) } };
    index = readIndex(bytes)(root);
  } catch (e) {
    if (!(e instanceof JsonError)) throw e;
    return { error: { at: "index", problem: "json", message: e.message } };
  }
  const problem = validate(index);
  return problem ? { error: problem } : { ok: toNumbers(index) };
}

/** `b64` (bytes) is canonical base64 of exactly `size` bytes. */
function isBase64Of(b64, size) {
  if (size === 0) return b64.length === 0;
  try {
    return b64decode(utf8.decode(b64))?.length === size;
  } catch {
    return false;
  }
}

/** Checks the blob (Uint8Array) against a parsed index: `{ ok: true }` or `{ error: { at, problem } }`. */
export async function verifyBlob(index, blob) {
  if (blob.length !== index.blob.size || (await sha256Hex(blob)) !== index.blob.sha256) {
    return { error: { at: "blob", problem: "blob_differs" } };
  }
  for (const f of index.assets.files) {
    const b64 = blob.subarray(f.offset, f.offset + f.length);
    if (!isBase64Of(b64, f.size) || (await assetHashBase64(b64, f.path)) !== f.hash) {
      return { error: { at: `asset ${f.path}`, problem: "hash_differs" } };
    }
  }
  return { ok: true };
}

const camel = (snake) => snake.replace(/(^|_)([a-z])/g, (_, __, c) => c.toUpperCase());
/** A pack error as crates/release prints it (`at: Problem`), for logs and run details. */
export function packErrorText(e) {
  const arg = e.problem === "format" ? `(${e.format})` : e.problem === "json" ? `(${JSON.stringify(e.message)})` : "";
  return `${e.at}: ${camel(e.problem)}${arg}`;
}

const CODES = {
  older: "older_release",
  same: "older_release",
  signature: "signature_invalid",
  index_hash: "hash_mismatch",
  blob_hash: "hash_mismatch",
  min_from: "min_from",
  no_pack: "pack_invalid",
  format: "pack_invalid",
  pack: "pack_invalid",
};
const BLOCKED = new Set(["older", "same", "min_from", "no_pack", "format"]);
const refuse = (refusal, detail) => ({
  error: refusal,
  code: CODES[refusal],
  blocked: BLOCKED.has(refusal) ? refusal : null,
  detail: detail ?? camel(refusal),
});

/**
 * The release gate (crates/release `update::gate`), in its order. `g`: `{ running, release }`
 * (`parseVersion` arrays), `sums` (`parseSums` entries), `trustedComment` (already verified),
 * `index` (Uint8Array, or null to stop before it). `{ ok: index | null }`, or
 * `{ error: refusal, code, blocked, detail }` (and `min_from` for that refusal).
 */
export async function gate(g) {
  const order = compareVersions(g.release, g.running);
  if (order < 0) return refuse("older");
  if (order === 0) return refuse("same");
  const signed = parseVersion(trustedField(g.trustedComment, "version") ?? "");
  if (!signed || compareVersions(signed, g.release) !== 0) return refuse("signature");
  const blob = blobName(g.release);
  const indexSha = sumsGet(g.sums, indexName(g.release));
  const blobSha = sumsGet(g.sums, blob);
  if (indexSha === null || blobSha === null) return refuse("no_pack");
  if (!g.index) return { ok: null };
  if ((await sha256Hex(g.index)) !== indexSha) return refuse("index_hash");
  const parsed = parseIndex(g.index);
  if (parsed.error) {
    const e = parsed.error;
    return e.problem === "format" ? refuse("format", `format ${e.format}`) : refuse("pack", packErrorText(e));
  }
  const index = parsed.ok;
  if (compareVersions(parseVersion(index.version), g.release) !== 0) {
    return refuse("pack", `index version ${index.version}`);
  }
  if (compareVersions(g.running, parseVersion(index.min_from)) < 0) return { ...refuse("min_from", `min_from ${index.min_from}`), min_from: index.min_from };
  if (index.blob.name !== blob || index.blob.sha256 !== blobSha) return refuse("blob_hash");
  return { ok: index };
}
