// PUT /api/v1/update/token (decision 2026-12-07-update-js, issue #908): store the owner's one
// Cloudflare token as the Worker secret CLOUDFLARE_TOKEN, or forget every stored token. Storing a
// secret deploys the running version again, so it is refused while an update runs or a failed
// run holds its rollback, and whenever the newest uploaded version is not the one live alone at
// 100% (a rolled back canary): Cloudflare then refuses the change itself (error 10215, drill
// 2026-12-07), so the owner gets a plain answer instead. The token is checked against this
// account and script and must be active before it is stored; then the narrow tokens `blog`
// minted before are revoked (update-token-cleanup.mjs). It is never logged or answered. It holds
// the run's lease while it works: a run step started meanwhile (another tab) would otherwise
// redeploy the version from before the secret change at its canary or rollback, silently
// undoing it.

import { activeId, TOKEN_SECRET, TOKEN_SECRETS, pasted, remembered, tokenShaped } from "./update-cf-token.mjs";
import { cleanUp } from "./update-token-cleanup.mjs";
import { api, CfError, site } from "./update-cloudflare.mjs";
import { busy, dropLease, holdsRestore, loadRun, takeLease } from "./update-state.mjs";

// The account id the stats SQL API needs beside the token (crates/model STATS_ACCOUNT_ID).
const STATS_ACCOUNT = "STATS_ACCOUNT_ID";

/** `{ body: { remember_token, old_tokens_kept } }` and its log record, or `{ error, detail }` (an `update.*` code; detail token-free). */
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
  const given = pasted(c.fields);
  if (given && !tokenShaped(given)) return refuse("token_invalid", "not a token's shape");
  const done = (on, kept = []) => ({
    body: { remember_token: on, old_tokens_kept: kept },
    logs: [{ kind: "settings.changed", subject: TOKEN_SECRET, fields: [["action", on ? "update.token_remember" : "update.token_forget"]] }],
  });
  /** The refusal when the newest upload is not the version live alone at 100%, else null. */
  const unsafe = async (cf) => {
    const v = await cf.versions();
    return v.newest !== null && v.newest === v.live ? null : refuse("rollback_first", `newest upload ${v.newest ?? "unknown"} is not the version live at 100% (${v.live ?? "split or unknown"})`);
  };
  try {
    if (remember) {
      if (!given) return refuse("token_missing", "remember without token");
      const cf = api(c.bases.cloudflare, s, given);
      const names = await cf.secretNames();
      const ownId = await activeId(cf.call, c.bases.cloudflare, s.account);
      if (!ownId) return refuse("token_rejected", "the token is not active");
      const no = await unsafe(cf);
      if (no) return no;
      // Written first: a failed write leaves every old token as it was.
      await cf.putSecret(TOKEN_SECRET, given);
      if (!names.includes(STATS_ACCOUNT)) await cf.putSecret(STATS_ACCOUNT, s.account);
      return done(true, await cleanUp(c, s, cf, given, ownId, names));
    }
    const kept = remembered(c.env);
    // Nothing stored: nothing to delete.
    if (!kept) return done(false);
    const cf = api(c.bases.cloudflare, s, given || kept);
    const no = await unsafe(cf);
    if (no) return no;
    const names = await cf.secretNames();
    for (const name of TOKEN_SECRETS.filter((n) => names.includes(n))) await cf.deleteSecret(name);
    return done(false);
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    return refuse(e.code, e.message);
  }
}
