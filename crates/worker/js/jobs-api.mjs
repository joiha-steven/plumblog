// The lazy JS module `jobs` (docs/ARCHITECTURE.md, Lazy JS modules): the plugin Worker's
// deploy, import()ed by entry.mjs only when the wasm's `deploy_jobs`
// (crates/worker/src/api/v1/plugin_deploy.rs) hands it the switched-on server parts. It gets
// only the bindings crates/worker/src/lazy_js.rs lists for it; anything else is refused.
// Rust calls it with `op`: `lease` first, then `deploy` with that lease (or `drop` when its
// reads failed), so the plugins it reads are read under the updater's lease.
// Answer: `{ body }` or `{ error, detail }` (an `update.*` code, `update.partial` after a
// Cloudflare write; detail token-free); a deploy's also has `logs`, the lines leaving parts
// wrote during `uninstall`, which the wasm writes to the System log.

import { scrub } from "./update-cloudflare.mjs";
import { bases } from "./update-fetch.mjs";
import { deployJobs, giveBack, leaseFor } from "./update-jobs.mjs";

const INPUT = ["op", "lease", "request_id", "fields", "parts", "known", "runtime", "site", "anonymous", "test"];
const BINDINGS = ["MEDIA", "CF_ACCOUNT_ID", "CF_SCRIPT_NAME", "JOBS"];

/** The deploy context. Its token is the one Rust hands over, never the secret read here. */
export function context(input, env) {
  const pasted = typeof input.fields?.token === "string" ? input.fields.token.trim() : "";
  return {
    now: Date.now(),
    log: `[${input.request_id}]`,
    requestId: String(input.request_id),
    token: pasted,
    env,
    bases: bases(input.test),
    parts: Array.isArray(input.parts) ? input.parts : [],
    // Every plugin whose package is still here (bundled, or installed at any version); null
    // when not handed over, which refuses the deploy rather than uninstall what it cannot see.
    known: Array.isArray(input.known) ? input.known.filter((n) => typeof n === "string") : null,
    runtime: String(input.runtime ?? ""),
    anonymous: input.anonymous === true,
    site: { url: String(input.site?.url ?? ""), lang: String(input.site?.lang ?? "") },
    // The etag `lease` answered; the deploy writes only while it is still the lease's.
    lease: typeof input.lease === "string" && input.lease ? { etag: input.lease } : null,
  };
}

/** Runs one deploy. Never throws: a bug is `internal`, its text scrubbed of the token. */
export async function handle(input, env) {
  const extra = [...Object.keys(input).filter((k) => !INPUT.includes(k)), ...Object.keys(env).filter((k) => !BINDINGS.includes(k))];
  if (extra.length) return { error: "internal", detail: `jobs: refused input ${extra.join(",")}` };
  const c = context(input, env);
  try {
    if (input.op === "lease") return await leaseFor(c);
    if (input.op === "drop") return await giveBack(c);
    return { ...(await deployJobs(c)), logs: c.logs ?? [] };
  } catch (e) {
    return { error: "internal", detail: scrub(String(e?.stack ?? e), c.token), logs: c.logs ?? [] };
  }
}
