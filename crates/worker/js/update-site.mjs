// Which Worker this is, for a blog whose deploy did not say (issue #954): the Deploy to Cloudflare
// button sets neither CF_ACCOUNT_ID nor CF_SCRIPT_NAME. The proof is the running version's id
// (CF_VERSION_METADATA), a UUID Cloudflare made: the script that has that version is this one. A
// name alone never counts, since two accounts can hold the same one. Nothing is stored, so a
// database restored from another blog cannot point here at that blog. Only the token save, the
// token view and the bot check use it; the updater still asks for `site(env)`.

import { api, CfError, site } from "./update-cloudflare.mjs";

// Version reads and script lists together: with a token save's own calls (at most 18) this stays
// under the Free plan's 50 calls per request.
const MAX_TRIES = 20;
const ACCOUNT = /^[0-9a-fA-F]{32}$/;
const SCRIPT = /^[a-z0-9_-]{1,63}$/;
const VERSION = /^[0-9a-zA-Z-]{8,64}$/;

/** Whether `locate` has anything to go on; without either, `blog deploy` must name the Worker. */
export const locatable = (c) => site(c.env) !== null || VERSION.test(String(c.running?.version_id ?? ""));

/** The script a `<script>.<subdomain>.workers.dev` host names: only where to look first, never the proof. */
function named(host) {
  const labels = String(host ?? "").split(".");
  return labels.length === 4 && host.endsWith(".workers.dev") && SCRIPT.test(labels[0]) ? labels[0] : null;
}

/** This answer says "not here" (another account, no such script or version), not "cannot tell". */
const elsewhere = (e) => e instanceof CfError && (e.status === 403 || e.status === 404 || (e.status === 400 && e.code !== "token_rejected"));

/**
 * This Worker's `{ account, script }` with `token`: the deploy's own bindings, else the one script
 * whose versions hold the running one. Throws CfError: `needs_deploy` (no version id),
 * `too_many_workers` (more than one request may ask about), `account_mismatch` (the token reaches no Worker with this
 * version), or the call's own; a call that fails any other way stops the search, never skips a Worker.
 */
export async function locate(c, token) {
  const told = site(c.env);
  if (told) return told;
  if (!locatable(c)) throw new CfError("needs_deploy", "no CF_ACCOUNT_ID/CF_SCRIPT_NAME and no version id");
  const base = c.bases.cloudflare;
  const { call } = api(base, null, token);
  let tries = 0;
  const ask = async (path) => {
    if (tries++ >= MAX_TRIES) throw new CfError("too_many_workers", `this version is in none of the first Workers asked about (${MAX_TRIES} calls)`);
    try {
      return await call("GET", `${base}/accounts/${path}`);
    } catch (e) {
      if (elsewhere(e)) return null;
      throw e;
    }
  };
  const isThis = async (account, script) => (await ask(`${account}/workers/scripts/${script}/versions/${c.running.version_id}`))?.id === c.running.version_id;

  let listed;
  try {
    listed = await call("GET", `${base}/accounts?per_page=50`);
  } catch (e) {
    // 9109 here is a valid token that may not list accounts, not a refused one.
    throw e instanceof CfError && e.status === 403 ? new CfError("account_mismatch", `accounts: ${e.message}`, e.status, e.cfCodes) : e;
  }
  const accounts = (Array.isArray(listed) ? listed : []).map((a) => a?.id).filter((id) => ACCOUNT.test(String(id)));
  const guess = named(c.host);
  if (guess) for (const account of accounts) if (await isThis(account, guess)) return { account, script: guess };
  for (const account of accounts) {
    const scripts = await ask(`${account}/workers/scripts`);
    for (const { id } of Array.isArray(scripts) ? scripts.filter(Boolean) : []) {
      if (id !== guess && SCRIPT.test(String(id)) && (await isThis(account, id))) return { account, script: id };
    }
  }
  throw new CfError("account_mismatch", `no Worker with this version in the ${accounts.length} account(s) the token reaches`);
}
