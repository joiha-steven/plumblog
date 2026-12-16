
import { pasted, scrub } from "./update-cf-token.mjs";
import { bases } from "./update-fetch.mjs";
import { deployJobs, giveBack, leaseFor } from "./update-jobs.mjs";

const INPUT = ["op", "lease", "request_id", "fields", "parts", "known", "runtime", "site", "anonymous", "test"];
const BINDINGS = ["MEDIA", "CF_ACCOUNT_ID", "CF_SCRIPT_NAME", "JOBS"];

export function context(input, env) {
  return {
    now: Date.now(),
    log: `[${input.request_id}]`,
    requestId: String(input.request_id),
    token: pasted(input.fields),
    env,
    bases: bases(input.test),
    parts: Array.isArray(input.parts) ? input.parts : [],
    known: Array.isArray(input.known) ? input.known.filter((n) => typeof n === "string") : null,
    runtime: String(input.runtime ?? ""),
    anonymous: input.anonymous === true,
    site: { url: String(input.site?.url ?? ""), lang: String(input.site?.lang ?? "") },
    lease: typeof input.lease === "string" && input.lease ? { etag: input.lease } : null,
  };
}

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
