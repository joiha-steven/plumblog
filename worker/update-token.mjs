
import { api, CfError, site, TOKEN_SECRET, tokenShaped } from "./update-cloudflare.mjs";
import { busy, dropLease, holdsRestore, loadRun, takeLease } from "./update-state.mjs";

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

async function change(c, refuse) {
  const remember = c.fields.remember === true;
  let stored;
  try {
    stored = await loadRun(c.env.MEDIA);
  } catch (e) {
    return refuse("state_unreadable", String(e));
  }
  if (busy(stored?.run)) return refuse("run_busy", "a run is going");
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
  const unsafe = async (cf) => {
    const v = await cf.versions();
    return v.newest !== null && v.newest === v.live ? null : refuse("rollback_first", `newest upload ${v.newest ?? "unknown"} is not the version live at 100% (${v.live ?? "split or unknown"})`);
  };
  try {
    if (remember) {
      if (!pasted) return refuse("token_missing", "remember without token");
      const cf = api(c.bases.cloudflare, s, pasted);
      await cf.check();
      const no = await unsafe(cf);
      if (no) return no;
      await cf.putSecret(TOKEN_SECRET, pasted);
      return done(true);
    }
    const kept = String(c.env.UPDATE_TOKEN ?? "").trim();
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
