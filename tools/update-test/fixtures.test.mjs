// The shared update fixtures (crates/release/fixtures/manifest.json) through the JS updater
// modules (crates/worker/js/update-*.mjs). crates/cli/tests/release_fixtures.rs runs the same
// cases through the Rust rules; both must give every `expect` (decision 2026-12-07-update-js).
//   node --test tools/update-test/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import * as M from "../../crates/worker/js/update-minisign.mjs";
import * as P from "../../crates/worker/js/update-pack.mjs";
import * as L from "../../crates/worker/js/update-plan.mjs";
import { splitSql } from "../../crates/worker/js/update-sql.mjs";
import { canAbandon, STALL_MS } from "../../crates/worker/js/update-state.mjs";

const ROOT = new URL("../../", import.meta.url).pathname;
const DIR = join(ROOT, "crates/release/fixtures");
const MIGRATIONS = join(ROOT, "migrations");
// Same lists as crates/cli/tests/release_fixtures/run.rs.
const KINDS = [
  "minisign", "trusted_field", "version", "sums", "pack", "asset_hash", "gate", "sql",
  "plan_batch", "check_buckets", "pending", "manifest", "metadata", "version_body",
  "assets_body", "deployment", "override_value", "health", "boundary", "constants", "can_abandon",
];
const FILE_KEYS = ["pub", "sig", "data", "sums", "index", "blob"];

const utf8 = new TextDecoder("utf-8", { fatal: true });
const bytes = (input, k) => new Uint8Array(readFileSync(join(DIR, input[k])));
const text = (input, k) => input[`${k}_text`] ?? utf8.decode(bytes(input, k));
const index = (input) => {
  const r = P.parseIndex(bytes(input, "index"));
  assert.ok(r.ok, `index fixture ${input.index}: ${JSON.stringify(r.error)}`);
  return r.ok;
};

async function minisign(input) {
  const key = M.parsePublicKey(text(input, "pub"));
  return key.error ? key : M.verifyMinisig(key.ok, text(input, "sig"), bytes(input, "data"));
}

const packError = ({ at, problem, format }) => (format === undefined ? { at, problem } : { at, problem, format });
async function pack(input) {
  const r = P.parseIndex(bytes(input, "index"));
  if (r.error) return { error: packError(r.error) };
  const out = { ok: r.ok };
  if (input.blob !== undefined) {
    const v = await P.verifyBlob(r.ok, bytes(input, "blob"));
    out.blob = v.error ? packError(v.error) : "ok";
  }
  return out;
}

async function gate(input) {
  const key = M.parsePublicKey(text(input, "pub")).ok;
  const sumsBytes = bytes(input, "sums");
  const comment = await M.verifyMinisig(key, text(input, "sig"), sumsBytes);
  assert.ok(comment.ok !== undefined, "gate cases are signed genuinely");
  const r = await P.gate({
    running: P.parseVersion(input.running),
    release: P.parseVersion(input.release),
    sums: P.parseSums(utf8.decode(sumsBytes)).ok,
    trustedComment: comment.ok,
    index: input.index === undefined ? null : bytes(input, "index"),
  });
  if (!r.error) return { ok: r.ok?.version ?? null };
  // A JSON parser's own message is cut on both sides: the two word it differently.
  const cut = r.detail.indexOf(": Json(");
  const detail = cut < 0 ? r.detail : `${r.detail.slice(0, cut)}: Json(..)`;
  return { refusal: r.error, code: r.code, blocked: r.blocked, detail };
}

async function sql(input) {
  const whole = input.migration === undefined;
  const r = splitSql(whole ? input.text : readFileSync(join(MIGRATIONS, input.migration), "utf8"));
  if (r.error) return { unterminated: r.line };
  if (whole) return { statements: r.ok };
  return { count: r.ok.length, sha256: await P.sha256Hex(new TextEncoder().encode(r.ok.join("\n\0\n"))) };
}

async function bodyValue(b, blob) {
  return {
    content_type: b.content_type,
    heads: b.parts.map((p) => p.head),
    sources: b.parts.map((p) => p.source),
    tail: b.tail,
    len: L.bodyLength(b),
    sha256: await P.sha256Hex(L.bodyBytes(b, blob)),
  };
}

function plan(kind, input) {
  const i = index(input);
  switch (kind) {
    case "plan_batch": {
      const r = L.planBatch(i, input.buckets, input.max_files);
      return r.error ? r : { ok: { ...r.ok, files: r.ok.files.map((a) => a.path) } };
    }
    case "check_buckets":
      return L.checkBuckets(i, input.buckets);
    case "pending":
      return { pending: L.pending(i, input.applied).map((m) => m.name), next: L.nextMigration(i, input.applied)?.name ?? null };
    case "manifest":
      return L.manifest(i);
    case "metadata":
      return L.metadata(i, input.bindings, input.account, input.script, input.jwt);
    case "version_body":
      return bodyValue(L.versionBody(i, input.metadata, input.boundary), bytes(input, "blob"));
    default: {
      const files = input.files.map((p) => i.assets.files.find((a) => a.path === p));
      return bodyValue(L.assetsBody(files, input.boundary), bytes(input, "blob"));
    }
  }
}

const constants = () => ({
  format: P.FORMAT, min_from: P.MIN_FROM, max_index_bytes: P.MAX_INDEX_BYTES,
  max_asset_bytes: P.MAX_ASSET_BYTES, max_module_bytes: P.MAX_MODULE_BYTES,
  max_migration_bytes: P.MAX_MIGRATION_BYTES, max_headers_bytes: P.MAX_HEADERS_BYTES,
  max_assets: P.MAX_ASSETS, max_blob_bytes: P.MAX_BLOB_BYTES, js_module: P.JS_MODULE,
  wasm_module: P.WASM_MODULE, sums_max_bytes: P.SUMS_MAX_BYTES,
  free_batch_files: L.FREE_BATCH_FILES, state_prefix: L.STATE_PREFIX,
  max_health_tries: L.MAX_HEALTH_TRIES, health_path: L.HEALTH_PATH,
  health_window_ms: L.HEALTH_WINDOW_MS, health_passes: L.HEALTH_PASSES, stall_ms: STALL_MS,
  override_header: L.OVERRIDE_HEADER, version_header: L.VERSION_HEADER, record_sql: L.RECORD_SQL,
  assets_query: L.ASSETS_QUERY, upload_query: L.UPLOAD_QUERY, keep_bindings: L.KEEP_BINDINGS,
  required: L.REQUIRED, account_binding: L.ACCOUNT_BINDING, script_binding: L.SCRIPT_BINDING,
  part_end: L.PART_END, steps: L.STEPS, codes: L.CODES, statuses: L.STATUSES, blocked: L.BLOCKED,
});

function run(kind, input) {
  switch (kind) {
    case "minisign": return minisign(input);
    case "trusted_field": return M.trustedField(input.comment, input.name);
    case "version": { const v = P.parseVersion(input.text); return v && P.versionString(v); }
    case "sums": return P.parseSums(text(input, "sums"));
    case "pack": return pack(input);
    case "asset_hash": return P.assetHashBase64(new TextEncoder().encode(input.base64), input.path);
    case "gate": return gate(input);
    case "sql": return sql(input);
    case "deployment":
      return input.fn === "canary" ? L.canaryBody(input.old, input.new) : input.fn === "promote" ? L.promoteBody(input.new) : L.rollbackBody(input.old);
    case "override_value": return L.overrideValue(input.script, input.version);
    case "health": return L.health({ proof: input.proof, status: input.status, seen: input.seen, newId: input.new, passes: input.passes, elapsedMs: input.elapsed_ms, tries: input.tries });
    case "boundary": return L.isBoundary(input.text);
    case "constants": return constants();
    case "can_abandon": {
      // Absent keys stay absent, as in a stored run.
      const r = Object.fromEntries(["status", "step", "bookmark", "moved_at", "started_at"].filter((k) => input[k] != null).map((k) => [k, input[k]]));
      return canAbandon(r, input.now, input.lease_until ?? null);
    }
    default:
      if (KINDS.includes(kind)) return plan(kind, input);
      throw new Error(`unknown kind ${kind}`);
  }
}

function walk(dir, base = dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, base, out);
    else out.push(p.slice(base.length + 1));
  }
  return out;
}

const manifest = JSON.parse(readFileSync(join(DIR, "manifest.json"), "utf8"));
const sorted = (xs) => [...new Set(xs)].sort();

test("the manifest, its files and migrations/ match this runner", () => {
  assert.deepEqual(sorted(manifest.kinds), sorted(KINDS), "manifest.kinds differs from this runner's KINDS");
  assert.deepEqual(sorted(manifest.cases.map((c) => c.kind)), sorted(KINDS), "a kind has no case, or a case an unknown kind");
  const names = manifest.cases.map((c) => c.name);
  assert.equal(new Set(names).size, names.length, "a case name twice");
  for (const c of manifest.cases) assert.ok("expect" in c && c.input && typeof c.input === "object", `${c.name}: no expect or input`);
  const files = manifest.cases.flatMap((c) => FILE_KEYS.map((k) => c.input[k]).filter((v) => typeof v === "string"));
  assert.deepEqual(sorted(files), sorted(walk(DIR).filter((p) => p !== "manifest.json")), "fixture files and the files the cases read differ");
  const migrations = manifest.cases.map((c) => c.input.migration).filter(Boolean);
  assert.deepEqual(sorted(migrations), sorted(readdirSync(MIGRATIONS).filter((n) => n.endsWith(".sql"))), "every file in migrations/ needs a sql case");
});

test("the JS updater modules give every expected result", async () => {
  const failures = [];
  for (const c of manifest.cases) {
    const got = JSON.parse(JSON.stringify((await run(c.kind, c.input)) ?? null));
    try {
      assert.deepStrictEqual(got, c.expect);
    } catch {
      failures.push(`${c.name}:\n  expected ${JSON.stringify(c.expect)}\n  got      ${JSON.stringify(got)}`);
    }
  }
  assert.equal(failures.length, 0, `${failures.length} case(s) differ:\n${failures.join("\n")}`);
});
