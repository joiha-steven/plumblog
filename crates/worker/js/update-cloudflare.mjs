// The Cloudflare API about this Worker, with the owner's token (decision
// 2026-12-07-update-js). The token goes in the request's header (and, for the secret it is
// stored as, the request body), and every error text is scrubbed of it before it reaches an
// answer, a log line or R2; the token's own handling is update-cf-token.mjs.

import { authorization, scrub } from "./update-cf-token.mjs";
import { bytes, send } from "./update-fetch.mjs";
import { ACCOUNT_BINDING, SCRIPT_BINDING } from "./update-plan.mjs";

// An answer worth reading is a few KB; a version's bindings maybe tens.
const MAX_BODY = 1024 * 1024;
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

/** A refused call. `code`: token_rejected, account_mismatch, newest_not_live or cloudflare_error; `detail` is scrubbed; `cfCodes`: Cloudflare's own error codes. */
export class CfError extends Error {
  constructor(code, detail, status = 0, cfCodes = []) {
    super(detail);
    this.code = code;
    this.status = status;
    this.cfCodes = cfCodes;
  }
}

/** Sorts a refused answer: an invalid token, a token for another account, or anything else. `hide`: every secret the call carried. */
export function classify(status, doc, ...hide) {
  const errors = Array.isArray(doc?.errors)
    ? doc.errors.map((e) => [Number.isInteger(e?.code) ? e.code : 0, typeof e?.message === "string" ? e.message : ""])
    : [];
  const detail = scrub(`HTTP ${status}: ${errors.map(([c, m]) => `${c}: ${m}`).join("; ")}`, ...hide);
  const codes = errors.map(([c]) => c);
  if (status === 401 || codes.some((c) => REJECTED_CODES.includes(c))) return new CfError("token_rejected", detail, status, codes);
  if (status === 403 || status === 404) return new CfError("account_mismatch", detail, status, codes);
  if (status === 400 && codes.includes(NOT_DEPLOYED)) return new CfError("newest_not_live", detail, status, codes);
  return new CfError("cloudflare_error", detail, status, codes);
}

/** Calls about one Worker (`site`) with one token, at `base` (update-fetch.mjs `bases().cloudflare`); `timeoutMs` cuts each call (update-fetch.mjs's default when absent). */
export function api(base, s, token, timeoutMs = undefined) {
  const scriptUrl = (rest) => `${base}/accounts/${s.account}/workers/scripts/${s.script}${rest}`;
  /** One call (`body`: an object sent as JSON, or a string sent as text); the whole answer (`result_info` for a paged list). `hide`: a secret in `body`, kept out of the error text. Throws CfError. */
  async function answer(method, url, body, hide = "") {
    const headers = authorization(token);
    const text = typeof body === "string";
    if (body !== undefined) headers["content-type"] = text ? "text/plain" : "application/json";
    let res, raw;
    try {
      res = await send(method, url, headers, body === undefined || text ? body : JSON.stringify(body), timeoutMs);
      raw = await bytes(res, MAX_BODY);
    } catch (e) {
      throw new CfError("cloudflare_error", scrub(e.message, token));
    }
    let doc = null;
    try {
      doc = JSON.parse(new TextDecoder().decode(raw));
    } catch {
      // Not JSON: never a yes, and classified by status alone.
    }
    // Cloudflare says yes with `success: true`; its SQL API (the one text body) answers rows. Anything
    // else on a 200 (a proxy's page, a cut answer) is no answer, never an empty one.
    const yes = text ? Array.isArray(doc?.data) : doc?.success === true;
    if (res.status >= 200 && res.status < 300 && yes) return doc;
    throw classify(res.status, doc, token, hide);
  }
  /** `answer`'s `result`. */
  const call = async (method, url, body, hide) => (await answer(method, url, body, hide))?.result ?? null;
  /** The names of the script's secrets (never their values); proves the token reaches this account and script. */
  const secretNames = () => call("GET", scriptUrl("/secrets")).then((r) => (Array.isArray(r) ? r.map((x) => x?.name).filter((n) => typeof n === "string") : []));
  /** Whether the token reaches this account and script. */
  const check = () => secretNames().then(() => undefined);
  return {
    answer,
    call,
    scriptUrl,
    check,
    secretNames,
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
    putSecret: (name, text) => call("PUT", scriptUrl("/secrets"), { name, text, type: "secret_text" }, text).then(() => undefined),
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
