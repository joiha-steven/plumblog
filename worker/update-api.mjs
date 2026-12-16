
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

const INPUT = ["route", "request_id", "fields", "plan", "running", "release_key", "anonymous", "needed", "test"];
const BINDINGS = ["MEDIA", "DB", ...TOKEN_SECRETS, "STATS_ACCOUNT_ID", "CF_ACCOUNT_ID", "CF_SCRIPT_NAME"];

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
    bases: bases(input.test),
    healthWindowMs: Number.isInteger(input.test?.health_window_ms) ? input.test.health_window_ms : HEALTH_WINDOW_MS,
    env,
    token: pasted(input.fields) || remembered(env),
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
      case "old_token":
        return await oldToken(c);
      case "token":
        return await token(c);
      case "token_view":
        return await tokenView(c);
      case "run":
        return await run(c);
      case "probe":
        return await probe(c);
      default:
        return { error: "internal", detail: `update: no route ${input.route}` };
    }
  } catch (e) {
    return { error: "internal", detail: redact(e?.stack ?? e, pasted(c.fields), remembered(env), oldUpdater(env), oldStats(env)) };
  }
}
