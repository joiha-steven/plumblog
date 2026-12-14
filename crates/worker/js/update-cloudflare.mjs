// The Cloudflare API about this Worker, with the owner's token (decision
// 2026-12-07-update-js). The token only ever goes in the Authorization header (and, for the
// secret it is stored as, the request body); every error text is scrubbed of it before it
// reaches an answer, a log line or R2.

import { bytes, send } from "./update-fetch.mjs";
import { ACCOUNT_BINDING, SCRIPT_BINDING } from "./update-plan.mjs";

/** The Worker secret a remembered token is kept in. */
export const TOKEN_SECRET = "UPDATE_TOKEN";
// An answer worth reading is a few KB; a version's bindings maybe tens.
const MAX_BODY = 1024 * 1024;
// Error text kept for the log.
const DETAIL_MAX = 300;
// Cloudflare's codes for a token that is not valid at all (not one that cannot reach this
// account or script): 1000 invalid token, 6003/6111 malformed Authorization, 9106/9109
// missing or unusable credentials. 10000 ("Authentication error") is a valid token without
// access here: a mismatch. From Cloudflare's docs and forum answers; confirm on a real account.
const REJECTED_CODES = [1000, 6003, 6111, 9106, 9109];
// The secrets API refusing because the newest upload is not the deployed version (a rolled back
// canary, drill 2026-12-07): the owner must roll back and dismiss first.
const NOT_DEPLOYED = 10215;

/** This Worker's account and script, or null for a Worker deployed before `blog deploy` set them (or with values unfit for a URL). */
export function site(env) {
  const account = String(env[ACCOUNT_BINDING] ?? "").trim();
  const script = String(env[SCRIPT_BINDING] ?? "").trim();
  return /^[0-9a-fA-F]{32}$/.test(account) && /^[a-z0-9_-]{1,63}$/.test(script) ? { account, script } : null;
}

/** A pasted token: printable ASCII without spaces, of a sane length (anything else could break the header). */
export const tokenShaped = (t) => t.length >= 20 && t.length <= 512 && /^[\x21-\x7e]+$/.test(t);

/** `text` without `token` anywhere in it, cut to DETAIL_MAX. */
export function scrub(text, token) {
  const clean = token ? String(text).split(token).join("[token]") : String(text);
  return [...clean].slice(0, DETAIL_MAX).join("");
}

/** A refused call. `code`: token_rejected, account_mismatch, rollback_first or cloudflare_error; `detail` is scrubbed; `cfCodes`: Cloudflare's own error codes. */
export class CfError extends Error {
  constructor(code, detail, status = 0, cfCodes = []) {
    super(detail);
    this.code = code;
    this.status = status;
    this.cfCodes = cfCodes;
  }
}

/** Sorts a refused answer: an invalid token, a token for another account, or anything else. */
export function classify(status, doc, token) {
  const errors = Array.isArray(doc?.errors)
    ? doc.errors.map((e) => [Number.isInteger(e?.code) ? e.code : 0, typeof e?.message === "string" ? e.message : ""])
    : [];
  const detail = scrub(`HTTP ${status}: ${errors.map(([c, m]) => `${c}: ${m}`).join("; ")}`, token);
  const codes = errors.map(([c]) => c);
  if (status === 401 || codes.some((c) => REJECTED_CODES.includes(c))) return new CfError("token_rejected", detail, status, codes);
  if (status === 403 || status === 404) return new CfError("account_mismatch", detail, status, codes);
  if (status === 400 && codes.includes(NOT_DEPLOYED)) return new CfError("rollback_first", detail, status, codes);
  return new CfError("cloudflare_error", detail, status, codes);
}

/** Calls about one Worker (`site`) with one token, at `base` (update-fetch.mjs `bases().cloudflare`). */
export function api(base, s, token) {
  const scriptUrl = (rest) => `${base}/accounts/${s.account}/workers/scripts/${s.script}${rest}`;
  /** One JSON call; the answer's `result`. Throws CfError. */
  async function call(method, url, body) {
    const headers = { authorization: `Bearer ${token}` };
    if (body !== undefined) headers["content-type"] = "application/json";
    let res, raw;
    try {
      res = await send(method, url, headers, body === undefined ? undefined : JSON.stringify(body));
      raw = await bytes(res, MAX_BODY);
    } catch (e) {
      throw new CfError("cloudflare_error", scrub(e.message, token));
    }
    let doc = null;
    try {
      doc = JSON.parse(new TextDecoder().decode(raw));
    } catch {
      // Not JSON: classified by status alone.
    }
    if (res.status >= 200 && res.status < 300 && doc?.success !== false) return doc?.result ?? null;
    throw classify(res.status, doc, token);
  }
  /** Whether the token reaches this account and script: lists the script's secrets (names only). */
  const check = () => call("GET", scriptUrl("/secrets")).then(() => undefined);
  return {
    call,
    scriptUrl,
    check,
    /**
     * Whether the token may read, so also might create, API tokens of this account or of its
     * user: such a token is never stored (decision 2026-12-14-one-token). Cloudflare answers
     * 401 or 403, or its code 1000 or 9109 (an account token asking about the user), when it
     * may not; anything else it says throws, so "cannot tell" refuses.
     */
    async managesTokens() {
      for (const owner of [`accounts/${s.account}`, "user"]) {
        try {
          await call("GET", `${base}/${owner}/tokens/permission_groups`);
          return true;
        } catch (e) {
          if (e.status !== 401 && e.status !== 403 && !e.cfCodes.some((c) => c === 1000 || c === 9109)) throw e;
        }
      }
      return false;
    },
    /**
     * `{ newest, live }`: the newest uploaded version's id and the version deployed alone at
     * 100% (null when the deployment is split or unreadable). Cloudflare's secrets API makes a
     * version from the newest upload and deploys it, and refuses (10215) when that upload is not
     * the deployed one: after a failed or rolled back canary, the newest upload is the canary.
     */
    async versions() {
      const listed = await call("GET", scriptUrl("/versions"));
      const deployed = await call("GET", scriptUrl("/deployments"));
      const items = Array.isArray(listed?.items) ? listed.items : [];
      // The highest `number` is the newest, whatever the order of the page.
      const newest = items.reduce((a, v) => (Number.isInteger(v?.number) && (!a || v.number > a.number) ? v : a), null);
      const list = Array.isArray(deployed?.deployments) ? deployed.deployments : [];
      const current = list.reduce((a, d) => (!a || String(d?.created_on ?? "") > String(a?.created_on ?? "") ? d : a), null);
      const split = current?.versions;
      const live = Array.isArray(split) && split.length === 1 && split[0]?.percentage === 100 ? (split[0].version_id ?? null) : null;
      return { newest: typeof newest?.id === "string" ? newest.id : null, live };
    },
    /** Stores `text` as secret `name` (Cloudflare deploys the running version again with it). */
    putSecret: (name, text) => call("PUT", scriptUrl("/secrets"), { name, text, type: "secret_text" }).then(() => undefined),
    /** Deletes secret `name`; one already gone counts as deleted. Checks the script first, so a 404 after it can only be the secret. */
    async deleteSecret(name) {
      await check();
      try {
        await call("DELETE", scriptUrl(`/secrets/${name}`));
      } catch (e) {
        if (!(e.code === "account_mismatch" && e.status === 404)) throw e;
      }
    },
  };
}
