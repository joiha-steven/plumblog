// The admin updater's routes in JS (decision 2026-12-07-update-js), the lazy JS module
// `update` (docs/ARCHITECTURE.md, Lazy JS modules): import()ed by entry.mjs only when the wasm,
// having checked owner, session and CSRF, hands a request over. The wasm sends a plain object
// it built itself (never the request's headers) and only the bindings crates/worker/src/lazy_js.rs
// lists for it; anything else is refused, so a cookie or Authorization header can never reach
// this code. Answer: `{ body, notes?, logs? }` or `{ error, detail, logs? }`; the
// wasm renders `notes` into `latest.notes_html`, writes `logs` to the system log and turns
// `error` (an ErrorCode string) into the API's error answer, `detail` only logged.

import { TOKEN_SECRETS, oldStats, oldUpdater, pasted, redact, remembered } from "./update-cf-token.mjs";
import { cron } from "./update-cron.mjs";
import { VIA } from "./update-counter.mjs";
import { bases } from "./update-fetch.mjs";
import { oldToken } from "./update-old-token.mjs";
import { HEALTH_WINDOW_MS } from "./update-plan.mjs";
import { run } from "./update-run.mjs";
import { probe } from "./update-steps-live.mjs";
import { status } from "./update-status.mjs";
import { token } from "./update-token.mjs";
import { tokenView } from "./update-token-view.mjs";
import { turnstile } from "./update-turnstile.mjs";

const INPUT = ["route", "request_id", "fields", "plan", "running", "release_key", "anonymous", "needed", "host", "site_key", "held_secret", "test"];
const BINDINGS = ["MEDIA", "DB", ...TOKEN_SECRETS, "STATS_ACCOUNT_ID", "CF_ACCOUNT_ID", "CF_SCRIPT_NAME"];

/**
 * The request context every route gets: `now` (ms), `log` (`[request id]`), `fields` (the
 * route's checked fields), `plan` ("free" | "paid"), `running` ({ version, version_id }),
 * `releaseKey` (minisign public key text), `anonymous` (anonymity mode: no request but the owner's own), `bases` (update-fetch.mjs), `env` (BINDINGS),
 * `via` (which door asked, for the release counter: update-counter.mjs; undefined for routes that do not check),
 * `host` (the configured origin's host, else ""; what a Worker without CF_SCRIPT_NAME looks for itself by: update-site.mjs),
 * `siteKey` and `heldSecret` (turnstile only: the stored site key and the running TURNSTILE_SECRET, else ""),
 * `needed` (token_view only: crates/model ONE_TOKEN_GROUPS as `[{ group, required }]`), `requestId` (the run's lease holder), `token` (pasted, else remembered; "" when neither) and
 * `healthWindowMs` (HEALTH_WINDOW_MS; only a contract-tests build hands over a shorter one).
 */
export function context(input, env) {
  return {
    now: Date.now(),
    log: `[${input.request_id}]`,
    requestId: String(input.request_id),
    fields: input.fields ?? {},
    via: VIA[input.route],
    plan: input.plan,
    running: input.running,
    releaseKey: input.release_key,
    anonymous: input.anonymous === true,
    needed: input.needed,
    host: String(input.host ?? ""),
    siteKey: String(input.site_key ?? ""),
    heldSecret: String(input.held_secret ?? ""),
    bases: bases(input.test),
    healthWindowMs: Number.isInteger(input.test?.health_window_ms) ? input.test.health_window_ms : HEALTH_WINDOW_MS,
    env,
    token: pasted(input.fields) || remembered(env),
  };
}

/** Runs one handed-over request (`input`: the wasm's plain object; no body stream here). Never throws for a route's failure. */
export async function handle(input, env) {
  const extra = [...Object.keys(input).filter((k) => !INPUT.includes(k)), ...Object.keys(env).filter((k) => !BINDINGS.includes(k))];
  if (extra.length) return { error: "internal", detail: `update: refused input ${extra.join(",")}` };
  // Test builds only: what was handed over, by name, so a test can prove nothing else was.
  if (input.test) console.log(`update.handover input=${Object.keys(input).sort().join(",")} env=${Object.keys(env).sort().join(",")}`);
  const c = context(input, env);
  try {
    switch (input.route) {
      case "status":
        return await status(c);
      case "cron":
        return await cron(c);
      case "old_token":
        return await oldToken(c);
      case "token":
        return await token(c);
      case "token_view":
        return await tokenView(c);
      case "turnstile":
        return await turnstile(c);
      case "run":
        return await run(c);
      case "probe":
        return await probe(c);
      default:
        return { error: "internal", detail: `update: no route ${input.route}` };
    }
  } catch (e) {
    // A bug, not a refusal: the wasm logs it as `internal`. Scrubbed, since a stack or message
    // could quote a value that held the token.
    return { error: "internal", detail: redact(e?.stack ?? e, pasted(c.fields), remembered(env), oldUpdater(env), oldStats(env), c.heldSecret) };
  }
}
