// PUT /api/v1/update/token (decision 2026-12-07-update-js): remember the owner's Cloudflare
// token as the Worker secret UPDATE_TOKEN, or forget it. Storing a secret deploys the running
// version again, so it is refused while an update runs. The token is checked against this
// account and script before it is stored, and never logged or answered.

import { api, CfError, site, TOKEN_SECRET, tokenShaped } from "./update-cloudflare.mjs";
import { busy, loadRun } from "./update-state.mjs";

/** `{ body: { remember_token } }` and its log record, or `{ error, detail }` (an `update.*` code; detail token-free). */
export async function token(c) {
  const refuse = (code, detail) => ({ error: `update.${code}`, detail });
  const remember = c.fields.remember === true;
  let stored;
  try {
    stored = await loadRun(c.env.MEDIA);
  } catch (e) {
    return refuse("state_unreadable", String(e));
  }
  if (busy(stored?.run)) return refuse("run_busy", "a run is going");
  // A failed run may leave the broken canary as the newest version: a secret change would deploy it.
  if (stored?.run?.status === "failed" && !stored.run.dismissed) return refuse("run_busy", "a failed run is not rolled back or dismissed yet");
  const s = site(c.env);
  if (!s) return refuse("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME");
  const pasted = typeof c.fields.token === "string" ? c.fields.token.trim() : "";
  if (pasted && !tokenShaped(pasted)) return refuse("token_invalid", "not a token's shape");
  const done = (on) => ({
    body: { remember_token: on },
    logs: [{ kind: "settings.changed", subject: TOKEN_SECRET, fields: [["action", on ? "update.token_remember" : "update.token_forget"]] }],
  });
  try {
    if (remember) {
      if (!pasted) return refuse("token_missing", "remember without token");
      const cf = api(c.bases.cloudflare, s, pasted);
      await cf.check();
      await cf.putSecret(TOKEN_SECRET, pasted);
      return done(true);
    }
    const kept = String(c.env.UPDATE_TOKEN ?? "").trim();
    // Nothing stored: nothing to delete.
    if (!kept) return done(false);
    await api(c.bases.cloudflare, s, pasted || kept).deleteSecret(TOKEN_SECRET);
    return done(false);
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    return refuse(e.code, e.message);
  }
}
