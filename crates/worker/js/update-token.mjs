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

import { activeId, FORGOTTEN_SECRETS, mintedUpdaterName, oldUpdater, STATS_SECRET, TOKEN_SECRET, pasted, remembered, tokenShaped } from "./update-cf-token.mjs";
import { cleanUp } from "./update-token-cleanup.mjs";
import { api, CfError } from "./update-cloudflare.mjs";
import { locatable, locate } from "./update-site.mjs";
import { busy, dropLease, holdsRestore, loadRun, takeLease } from "./update-state.mjs";

// The account id the stats SQL API needs beside the token (crates/model STATS_ACCOUNT_ID).
const STATS_ACCOUNT = "STATS_ACCOUNT_ID";
// The stats plugin's R2 "on" marker (plumblog_model::PLUGIN_ON_PREFIX, as stats.mjs reads it).
const STATS_ON = "plugins/on/stats";

/** Stats was connected: STATS_ACCOUNT_ID (what the stats reads need), or the old read token. */
const connected = (names) => names.includes(STATS_ACCOUNT) || names.includes(STATS_SECRET);

/** Whether the stats plugin's marker is present; null when R2 could not be read (logged). */
async function statsMarker(c) {
  try {
    return Boolean(await c.env.MEDIA.head(STATS_ON));
  } catch (e) {
    console.error(`${c.log} update: stats marker unreadable: ${e}`);
    return null;
  }
}

/**
 * Whether stats reads with the token being saved: the plugin is on, or stats was connected.
 * The view's lights count an unreadable marker as on; a save refuses instead (`change`), since
 * neither guess is safe for a write: one breaks stats, the other refuses a good token.
 */
export async function statsUsed(c, names) {
  return connected(names) || (await statsMarker(c)) !== false;
}

/** `{ body: { remember_token, old_tokens_kept, old_token_left, stats_stopped } }` and its log record, or `{ error, detail }` (an `update.*` code; detail token-free). */
export async function token(c) {
  const refuse = (code, detail) => ({ error: `update.${code}`, detail });
  return await guarded(c, refuse, () => change(c, refuse));
}

/**
 * Runs `work(lease)` only where a secret change is safe from the run (the header): under the run's
 * lease, with no run going and no failed run holding its rollback; else `refuse(code, detail)`'s
 * answer. The cron's old token cleanup (update-old-token.mjs) goes through here too.
 */
export async function guarded(c, refuse, work) {
  const bucket = c.env.MEDIA;
  let lease;
  try {
    lease = await takeLease(bucket, c.requestId, c.now);
  } catch (e) {
    return refuse("state_unreadable", `lease: ${e}`);
  }
  if (!lease) return refuse("run_busy", "a run step holds the lease");
  try {
    let stored;
    try {
      stored = await loadRun(bucket);
    } catch (e) {
      return refuse("state_unreadable", String(e));
    }
    if (busy(stored?.run)) return refuse("run_busy", "a run is going");
    // A failed run leaves its canary as the newest upload until the owner rolls back and dismisses it.
    const held = stored?.run;
    if (held && !held.dismissed && (held.status === "failed" || holdsRestore(held))) return refuse("rollback_first", `${held.status} run at ${held.step}: roll back or dismiss it first`);
    return await work(lease);
  } finally {
    await dropLease(bucket, lease).catch((e) => console.error(`${c.log} update: lease not dropped: ${e}`));
  }
}

/** `refuse`'s answer when the newest upload (`cf`) is not the version live alone at 100%, else null. Call it just before the first write. */
export async function unserved(cf, refuse) {
  const v = await cf.versions();
  return v.newest !== null && v.newest === v.live ? null : refuse("newest_not_live", `newest upload ${v.newest ?? "unknown"} is not the version live at 100% (${v.live ?? "split or unknown"})`);
}

/**
 * The permission the token behind `cf` lacks for what the old tokens did, as an `update.*` code,
 * else null. Reads only: the account's D1 list, and one Analytics Engine query while stats
 * uses the token (`statsUsed`). A refusal (401, 403) names the permission; any other failure throws.
 */
async function lacking(c, s, cf, stats) {
  const account = `${c.bases.cloudflare}/accounts/${s.account}`;
  const reads = [["token_needs_d1", () => cf.call("GET", `${account}/d1/database`)]];
  if (stats) reads.push(["token_needs_analytics", () => cf.call("POST", `${account}/analytics_engine/sql`, "SHOW TABLES")]);
  for (const [code, read] of reads) {
    try {
      await read();
    } catch (e) {
      if (e instanceof CfError && (e.status === 401 || e.status === 403)) return code;
      throw e;
    }
  }
  return null;
}

/** The token change itself, `guarded`. */
async function change(c, refuse) {
  const remember = c.fields.remember === true;
  if (!locatable(c)) return refuse("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME and no version id");
  const given = pasted(c.fields);
  if (given && !tokenShaped(given)) return refuse("token_invalid", "not a token's shape");
  const done = (on, { kept, left } = { kept: [], left: null }, stopped = false) => ({
    body: { remember_token: on, old_tokens_kept: kept, old_token_left: left, stats_stopped: stopped },
    logs: [{ kind: "settings.changed", subject: TOKEN_SECRET, fields: [["action", on ? "update.token_remember" : "update.token_forget"]] }],
  });
  const unsafe = (cf) => unserved(cf, refuse);
  try {
    if (remember) {
      if (!given) return refuse("token_missing", "remember without token");
      const s = await locate(c, given);
      const cf = api(c.bases.cloudflare, s, given);
      const names = await cf.secretNames();
      const ownId = await activeId(cf.call, c.bases.cloudflare, s.account);
      if (!ownId) return refuse("token_rejected", "the token is not active");
      const stats = connected(names) || (await statsMarker(c));
      if (stats === null) return refuse("state_unreadable", "the stats plugin's marker is unreadable, so whether the token needs Analytics is unknown");
      const missing = await lacking(c, s, cf, stats);
      if (missing) return refuse(missing, `the token cannot do what the old ones did: ${missing}`);
      const no = await unsafe(cf);
      if (no) return no;
      // The account id before the token, so a failed write never follows a stored token; and
      // both before any revoke, so a failed write leaves every old token as it was.
      // Only where stats is used: the id is what later saves read as "stats is connected".
      if (stats && !names.includes(STATS_ACCOUNT)) await cf.putSecret(STATS_ACCOUNT, s.account);
      await cf.putSecret(TOKEN_SECRET, given);
      return done(true, await cleanUp(c, s, cf, given, ownId, names));
    }
    return await forget(c, given, done, unsafe);
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    return refuse(e.code, e.message);
  }
}

/**
 * Forgetting: the save's cleanup of the updater token `blog` minted (by id and name, with the
 * token being forgotten), then its secrets go. The stats read token from before #908 stays, so
 * an old blog's statistics keep working; the next save revokes it. An updater token that could
 * not be revoked is still forgotten here (keeping it would keep a token), and named in
 * `old_token_left` so the owner can delete it in Cloudflare. `stats_stopped`: stats was connected
 * (STATS_ACCOUNT_ID, which every stats read needs) and no old read token is left, so the stats
 * cron gate (cf-secrets.mjs hasStatsToken) closes. The marker is not read: forgetting must work
 * while R2 does not answer.
 */
async function forget(c, given, done, unsafe) {
  const using = given || remembered(c.env);
  // No token to ask with: nothing this Worker can delete.
  if (!using) return done(false);
  const base = c.bases.cloudflare;
  const s = await locate(c, using);
  const cf = api(base, s, using);
  const no = await unsafe(cf);
  if (no) return no;
  const names = await cf.secretNames();
  const ownId = await activeId(cf.call, base, s.account);
  let found = { kept: [], left: null };
  if (ownId) found = await cleanUp(c, s, cf, using, ownId, names, { stats: false });
  else if (oldUpdater(c.env) && oldUpdater(c.env) !== using) console.error(`${c.log} update: forget: the token is not active, the old updater token cannot be revoked`);
  const left = found.kept.includes("updater") ? mintedUpdaterName(s.script) : found.left;
  for (const name of FORGOTTEN_SECRETS.filter((n) => names.includes(n))) await cf.deleteSecret(name);
  return done(false, { kept: [], left }, names.includes(STATS_ACCOUNT) && !names.includes(STATS_SECRET));
}
