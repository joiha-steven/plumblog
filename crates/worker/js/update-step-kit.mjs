// What the run's steps share (update-run.mjs, update-steps-*.mjs): how a step stops, where
// the run's staged files live in R2, and the verified index read back from them.

import { parseIndex, sha256Hex } from "./update-pack.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";

/** Ends the run: status `failed`, `error: { code, step, detail }` (`code` from update-plan.mjs CODES). */
export class Fail extends Error {
  /** `more`: run detail to keep with the failure, so the page names what failed (the migration file). */
  constructor(code, detail, more) {
    super(detail);
    this.code = code;
    this.more = more;
  }
}

/**
 * Refuses this request only, answered as `update.<code>` (an ErrorCode): the run stays as it
 * was, so the browser's next `next` tries the same step again (a network failure, a token
 * Cloudflare refused, a lease another request holds).
 */
export class Halt extends Error {
  constructor(code, detail) {
    super(detail);
    this.code = code;
  }
}

/** The run's downloads; run.json, the lease and the status cache stay outside it. */
export const STAGED_PREFIX = `${STATE_PREFIX}staged/`;
export const stagedKey = (run, name) => `${STAGED_PREFIX}${run.id}/${name}`;
export const INDEX_FILE = "index.json";
export const BLOB_FILE = "blob";

/** Deletes every staged object (this run's and any a failed run left). Returns how many. */
export async function dropStaged(bucket) {
  let n = 0;
  let cursor;
  do {
    const page = await bucket.list({ prefix: STAGED_PREFIX, cursor });
    const keys = page.objects.map((o) => o.key);
    if (keys.length) await bucket.delete(keys);
    n += keys.length;
    cursor = page.truncated ? page.cursor : undefined;
  } while (cursor);
  return n;
}

/**
 * The index `fetch_index` staged, checked again: its bytes must still hash to the SHA256SUMS
 * entry the run verified, then parse and validate. Throws Halt when the staged copy is gone or
 * changed (R2 lost it; cancel and start again).
 */
export async function loadIndex(bucket, run) {
  const obj = await bucket.get(stagedKey(run, INDEX_FILE));
  if (!obj) throw new Halt("state_unreadable", "staged index missing");
  const bytes = new Uint8Array(await obj.arrayBuffer());
  if ((await sha256Hex(bytes)) !== run.index_sha256) throw new Halt("state_unreadable", "staged index changed");
  const parsed = parseIndex(bytes);
  if (parsed.error) throw new Halt("state_unreadable", "staged index unreadable");
  return parsed.ok;
}

/** 32 random hex digits: a health probe's nonce. */
export const freshNonce = () => [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");

/** The step after `step` with its progress cleared. */
export const advance = (run, step, detail = {}) => ({ ...run, step, detail });
