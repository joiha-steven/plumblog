
import { activeId, FORGOTTEN_SECRETS, mintedUpdaterName, oldUpdater, STATS_SECRET, TOKEN_SECRET, pasted, remembered, tokenShaped } from "./update-cf-token.mjs";
import { cleanUp } from "./update-token-cleanup.mjs";
import { api, CfError, site } from "./update-cloudflare.mjs";
import { busy, dropLease, holdsRestore, loadRun, takeLease } from "./update-state.mjs";

const STATS_ACCOUNT = "STATS_ACCOUNT_ID";
const STATS_ON = "plugins/on/stats";

const connected = (names) => names.includes(STATS_ACCOUNT) || names.includes(STATS_SECRET);

async function statsMarker(c) {
  try {
    return Boolean(await c.env.MEDIA.head(STATS_ON));
  } catch (e) {
    console.error(`${c.log} update: stats marker unreadable: ${e}`);
    return null;
  }
}

export async function statsUsed(c, names) {
  return connected(names) || (await statsMarker(c)) !== false;
}

export async function token(c) {
  const refuse = (code, detail) => ({ error: `update.${code}`, detail });
  return await guarded(c, refuse, () => change(c, refuse));
}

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
    const held = stored?.run;
    if (held && !held.dismissed && (held.status === "failed" || holdsRestore(held))) return refuse("rollback_first", `${held.status} run at ${held.step}: roll back or dismiss it first`);
    return await work();
  } finally {
    await dropLease(bucket, lease).catch((e) => console.error(`${c.log} update: lease not dropped: ${e}`));
  }
}

export async function unserved(cf, refuse) {
  const v = await cf.versions();
  return v.newest !== null && v.newest === v.live ? null : refuse("rollback_first", `newest upload ${v.newest ?? "unknown"} is not the version live at 100% (${v.live ?? "split or unknown"})`);
}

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

async function change(c, refuse) {
  const remember = c.fields.remember === true;
  const s = site(c.env);
  if (!s) return refuse("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME");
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
      if (stats && !names.includes(STATS_ACCOUNT)) await cf.putSecret(STATS_ACCOUNT, s.account);
      await cf.putSecret(TOKEN_SECRET, given);
      return done(true, await cleanUp(c, s, cf, given, ownId, names));
    }
    return await forget(c, s, given, done, unsafe);
  } catch (e) {
    if (!(e instanceof CfError)) throw e;
    return refuse(e.code, e.message);
  }
}

async function forget(c, s, given, done, unsafe) {
  const using = given || remembered(c.env);
  if (!using) return done(false);
  const base = c.bases.cloudflare;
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
