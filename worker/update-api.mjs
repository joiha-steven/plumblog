
import { scrub } from "./update-cloudflare.mjs";
import { cron } from "./update-cron.mjs";
import { VIA } from "./update-counter.mjs";
import { bases } from "./update-fetch.mjs";
import { HEALTH_WINDOW_MS } from "./update-plan.mjs";
import { run } from "./update-run.mjs";
import { probe } from "./update-steps-live.mjs";
import { status } from "./update-status.mjs";
import { token } from "./update-token.mjs";

const INPUT = ["route", "request_id", "fields", "plan", "running", "release_key", "test"];
const BINDINGS = ["MEDIA", "DB", "UPDATE_TOKEN", "CF_ACCOUNT_ID", "CF_SCRIPT_NAME"];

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
    bases: bases(input.test),
    healthWindowMs: Number.isInteger(input.test?.health_window_ms) ? input.test.health_window_ms : HEALTH_WINDOW_MS,
    env,
    token: (typeof input.fields?.token === "string" ? input.fields.token.trim() : "") || String(env.UPDATE_TOKEN ?? "").trim(),
  };
}

export async function handle(input, env) {
  const extra = [...Object.keys(input).filter((k) => !INPUT.includes(k)), ...Object.keys(env).filter((k) => !BINDINGS.includes(k))];
  if (extra.length) return { error: "internal", detail: `update: refused input ${extra.join(",")}` };
  if (input.test) console.log(`update.handover input=${Object.keys(input).sort().join(",")} env=${Object.keys(env).sort().join(",")}`);
  const c = context(input, env);
  try {
    switch (input.route) {
      case "status":
        return await status(c);
      case "cron":
        return await cron(c);
      case "token":
        return await token(c);
      case "run":
        return await run(c);
      case "probe":
        return await probe(c);
      default:
        return { error: "internal", detail: `update: no route ${input.route}` };
    }
  } catch (e) {
    let detail = String(e?.stack ?? e);
    for (const t of [c.fields.token, env.UPDATE_TOKEN]) if (typeof t === "string" && t.trim()) detail = scrub(detail, t.trim());
    return { error: "internal", detail };
  }
}
