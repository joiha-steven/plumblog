
import { parseIndex, sha256Hex } from "./update-pack.mjs";
import { STATE_PREFIX } from "./update-plan.mjs";

export class Fail extends Error {
  constructor(code, detail, more) {
    super(detail);
    this.code = code;
    this.more = more;
  }
}

export class Halt extends Error {
  constructor(code, detail) {
    super(detail);
    this.code = code;
  }
}

export const STAGED_PREFIX = `${STATE_PREFIX}staged/`;
export const stagedKey = (run, name) => `${STAGED_PREFIX}${run.id}/${name}`;
export const INDEX_FILE = "index.json";
export const BLOB_FILE = "blob";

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

export async function loadIndex(bucket, run) {
  const obj = await bucket.get(stagedKey(run, INDEX_FILE));
  if (!obj) throw new Halt("state_unreadable", "staged index missing");
  const bytes = new Uint8Array(await obj.arrayBuffer());
  if ((await sha256Hex(bytes)) !== run.index_sha256) throw new Halt("state_unreadable", "staged index changed");
  const parsed = parseIndex(bytes);
  if (parsed.error) throw new Halt("state_unreadable", "staged index unreadable");
  return parsed.ok;
}

export const freshNonce = () => [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");

export const advance = (run, step, detail = {}) => ({ ...run, step, detail });
