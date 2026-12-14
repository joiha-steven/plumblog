// PUT /api/v1/update/token (decision 2026-12-07-update-js): remember the owner's Cloudflare
// token as the Worker secret UPDATE_TOKEN, or forget it. Storing a secret deploys the running
// version again, so it is refused while an update runs or a failed run holds its rollback, and
// whenever the newest uploaded version is not the one live alone at 100% (a rolled back canary):
// Cloudflare then refuses the change itself (error 10215, drill 2026-12-07), so the owner gets a
// plain answer instead. The token is checked against this account and script before it is
// stored (one that can manage API tokens is refused), and never logged or answered. It holds the run's lease while it works: a run step
// started meanwhile (another tab) would otherwise redeploy the version from before the secret
// change at its canary or rollback, silently undoing it.

import { api, CfError, site, TOKEN_SECRET, tokenShaped } from "./update-cloudflare.mjs";
import { busy, dropLease, holdsRestore, loadRun, takeLease } from "./update-state.mjs";

/** `{ body: { remember_token } }` and its log record, or `{ error, detail }` (an `update.*` code; detail token-free). */
export async function token(c) {
  const refuse = (code, detail) => ({ error: `update.${code}`, detail });
  const bucket = c.env.MEDIA;
  let lease;
  try {
    lease = await takeLease(bucket, c.requestId, c.now);
  } catch (e) {
    return refuse("state_unreadable", `lease: ${e}`);
  }
  if (!lease) return refuse("run_busy", "a run step holds the lease");
  try {
    return await change(c, refuse);
  } finally {
    await dropLease(bucket, lease).catch((e) => console.error(`${c.log} update: lease not dropped: ${e}`));
  }
}

/** The token change itself, under the lease. */
async function change(c, refuse) {
  const remember = c.fields.remember === true;
  let stored;
  try {
    stored = await loadRun(c.env.MEDIA);
  } catch (e) {
    return refuse("state_unreadable", String(e));
  }
  if (busy(stored?.run)) return refuse("run_busy", "a run is going");
  // A failed run leaves its canary as the newest upload until the owner rolls back and dismisses it.
  const held = stored?.run;
  if (held && !held.dismissed && (held.status === "failed" || holdsRestore(held))) return refuse("rollback_first", `${held.status} run at ${held.step}: roll back or dismiss it first`);
  const s = site(c.env);
  if (!s) return refuse("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME");
  const pasted = typeof c.fields.token === "string" ? c.fields.token.trim() : "";
  if (pasted && !tokenShaped(pasted)) return refuse("token_invalid", "not a token's shape");
  const done = (on) => ({
    body: { remember_token: on },
    logs: [{ kind: "settings.changed", subject: TOKEN_SECRET, fields: [["action", on ? "update.token_remember" : "update.token_forget"]] }],
  });
  /** The refusal when the newest upload is not the version live alone at 100%, else null. */
  const unsafe = async (cf) => {
    const v = await cf.versions();
    return v.newest !== null && v.newest === v.live ? null : refuse("rollback_first", `newest upload ${v.newest ?? "unknown"} is not the version live at 100% (${v.live ?? "split or unknown"})`);
  };
  try {
    if (remember) {
      if (!pasted) return refuse("token_missing", "remember without token");
      const cf = api(c.bases.cloudflare, s, pasted);
      await cf.check();
      if (await cf.managesTokens()) return refuse("token_too_strong", "the token can manage API tokens");
      const no = await unsafe(cf);
      if (no) return no;
      await cf.putSecret(TOKEN_SECRET, pasted);
      return done(true);
    }
    const kept = String(c.env.UPDATE_TOKEN ?? "").trim();
    // Nothing stored: nothing to delete.
    if (!kept) return done(false);
    const cf = api(c.bases.cloudflare, s, pasted || kept);
    const no = await unsafe(cf);
    if (no) return no;
    await cf.deleteSecret(TOKEN_SECRET);
    return done(false);
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    return refuse(e.code, e.message);
  }
}
