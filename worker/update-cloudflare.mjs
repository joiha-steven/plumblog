
import { authorization, scrub } from "./update-cf-token.mjs";
import { bytes, send } from "./update-fetch.mjs";
import { ACCOUNT_BINDING, SCRIPT_BINDING } from "./update-plan.mjs";

const MAX_BODY = 1024 * 1024;
const REJECTED_CODES = [1000, 6003, 6111, 9106, 9109];
const NOT_DEPLOYED = 10215;

export function site(env) {
  const account = String(env[ACCOUNT_BINDING] ?? "").trim();
  const script = String(env[SCRIPT_BINDING] ?? "").trim();
  return /^[0-9a-fA-F]{32}$/.test(account) && /^[a-z0-9_-]{1,63}$/.test(script) ? { account, script } : null;
}

export class CfError extends Error {
  constructor(code, detail, status = 0, cfCodes = []) {
    super(detail);
    this.code = code;
    this.status = status;
    this.cfCodes = cfCodes;
  }
}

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

export function api(base, s, token, timeoutMs = undefined) {
  const scriptUrl = (rest) => `${base}/accounts/${s.account}/workers/scripts/${s.script}${rest}`;
  async function call(method, url, body) {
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
    }
    if (res.status >= 200 && res.status < 300 && doc?.success !== false) return doc?.result ?? null;
    throw classify(res.status, doc, token);
  }
  const secretNames = () => call("GET", scriptUrl("/secrets")).then((r) => (Array.isArray(r) ? r.map((x) => x?.name).filter((n) => typeof n === "string") : []));
  const check = () => secretNames().then(() => undefined);
  return {
    call,
    scriptUrl,
    check,
    secretNames,
    async versions() {
      const listed = await call("GET", scriptUrl("/versions"));
      const deployed = await call("GET", scriptUrl("/deployments"));
      const items = Array.isArray(listed?.items) ? listed.items : [];
      const newest = items.reduce((a, v) => (Number.isInteger(v?.number) && (!a || v.number > a.number) ? v : a), null);
      const list = Array.isArray(deployed?.deployments) ? deployed.deployments : [];
      const current = list.reduce((a, d) => (!a || String(d?.created_on ?? "") > String(a?.created_on ?? "") ? d : a), null);
      const split = current?.versions;
      const live = Array.isArray(split) && split.length === 1 && split[0]?.percentage === 100 ? (split[0].version_id ?? null) : null;
      return { newest: typeof newest?.id === "string" ? newest.id : null, live };
    },
    putSecret: (name, text) => call("PUT", scriptUrl("/secrets"), { name, text, type: "secret_text" }).then(() => undefined),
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
