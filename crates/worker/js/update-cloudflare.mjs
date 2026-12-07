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

/** A refused call. `code`: token_rejected, account_mismatch or cloudflare_error; `detail` is scrubbed. */
export class CfError extends Error {
  constructor(code, detail, status = 0) {
    super(detail);
    this.code = code;
    this.status = status;
  }
}

/** Sorts a refused answer: an invalid token, a token for another account, or anything else. */
export function classify(status, doc, token) {
  const errors = Array.isArray(doc?.errors)
    ? doc.errors.map((e) => [Number.isInteger(e?.code) ? e.code : 0, typeof e?.message === "string" ? e.message : ""])
    : [];
  const detail = scrub(`HTTP ${status}: ${errors.map(([c, m]) => `${c}: ${m}`).join("; ")}`, token);
  if (status === 401 || errors.some(([c]) => REJECTED_CODES.includes(c))) return new CfError("token_rejected", detail, status);
  if (status === 403 || status === 404) return new CfError("account_mismatch", detail, status);
  return new CfError("cloudflare_error", detail, status);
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
