//! The mock's sign-in, passkey and API-token routes.

import me from "../../fixtures/me.json";
import tokenFixtures from "../../fixtures/tokens.json";
import { type JsonBody, type Method, type Result, fail } from "./client";

import { asksForCode, challenge, twoStepMe, twoStepRoutes } from "./mock-two-step";
import { keyList, setKeys, settings } from "./mock-settings";

type Body = JsonBody | undefined;

/** Cloudflare's public always-pass Turnstile key: the real widget works in dev. */
const TEST_SITE_KEY = "1x00000000000000000000AA";
/** Set by a mock sign-in, so `?auth=out` (still in the page's own address) lets the writer back in. */
export const SIGNED_IN = "pb.mock.signed-in";

interface MockToken {
  id: number;
  name: string;
  scope: string;
  created_at: number;
  expires_at: number | null;
  revoked_at: number | null;
}
/** The mock's API tokens; `?tokens=0` starts with none. The token text is made up and never listed. */
let tokens: MockToken[] | undefined;
const tokenList = (params: URLSearchParams): MockToken[] => (tokens ??= params.get("tokens") === "0" ? [] : structuredClone(tokenFixtures));

/** `/api/auth/tokens`: `?tokens=error` fails the list, `?tokens=forbidden` refuses a create; `?role=writer` cannot make an owner token. */
function tokenRoutes<T>(params: URLSearchParams, method: Method, path: string, body: Body): Result<T> | undefined {
  const done = (value: unknown = {}): Result<T> => ({ ok: true, value: value as T });
  if (path === "/api/auth/tokens" && method === "GET") {
    return params.get("tokens") === "error" ? fail("bad_response", 500) : done({ tokens: tokenList(params) });
  }
  if (path === "/api/auth/tokens" && method === "POST") {
    const name = String(body?.["name"] ?? "");
    const scope = String(body?.["scope"] ?? "");
    if (!name || [...name].length > 64 || !["read", "writer", "owner"].includes(scope)) return fail("input.invalid", 400);
    const flag = params.get("auth");
    if (flag === "reauth_wrong") return fail("auth.invalid_credentials", 401);
    if (flag === "reauth") return fail("auth.reauth_required", 403);
    if (flag === "locked") return fail("auth.locked", 429);
    if (flag === "turnstile" && !body?.["turnstile_token"]) return fail("auth.turnstile_required", 403);
    if (!body?.["current_password"] && !body?.["reauth_credential_id"]) return fail("auth.reauth_required", 403);
    if (params.get("tokens") === "forbidden" || (scope === "owner" && params.get("role") === "writer")) return fail("auth.forbidden", 403);
    const list = tokenList(params);
    const made = { id: Math.max(0, ...list.map((k) => k.id)) + 1, name, scope, created_at: Date.now(), expires_at: body?.["expires_at"] ? Number(body["expires_at"]) : null, revoked_at: null };
    list.push(made);
    return done({ ...made, token: "plb_mockMockMockMockMockMockMockMockMockMockMoc" });
  }
  const del = /^\/api\/auth\/tokens\/(\d+)$/.exec(path);
  if (del && method === "DELETE") {
    const at = tokenList(params).find((k) => k.id === Number(del[1]));
    if (!at) return fail("store.not_found", 404);
    at.revoked_at = Date.now();
    return done();
  }
  return undefined;
}

/** The mock's auth routes; the failure each `?auth=` value forces is the one the real route gives. */
export async function auth<T>(params: URLSearchParams, method: Method, path: string, body: Body): Promise<Result<T>> {
  const flag = params.get("auth");
  await new Promise((r) => setTimeout(r, 400));
  const done = (value: unknown = {}): Result<T> => ({ ok: true, value: value as T });
  if (flag === "offline") return fail("network", 0);
  if (path === "/api/auth/params") {
    return done({ site_id: "mock", stretch_iterations: 600000, turnstile_site_key: TEST_SITE_KEY, setup_required: params.get("setup") === "required", ...(params.get("demo") === "1" ? { demo_login: "demo", demo_password: "plum-demo-2026" } : {}) });
  }
  const user = { user: me.user };
  const signedIn = () => {
    sessionStorage.setItem(SIGNED_IN, "1");
    return done(user);
  };
  if (path === "/api/auth/login") {
    if (flag === "locked") return fail("auth.locked", 429);
    if (flag === "wrong") return fail("auth.invalid_credentials", 401);
    if (flag === "turnstile" && !body?.["turnstile_token"]) return fail("auth.turnstile_required", 403);
    if (flag === "turnstile_hold") {
      if (!body?.["turnstile_token"]) return fail("auth.turnstile_required", 403);
      return new Promise(() => undefined);
    }
    return asksForCode(flag) ? done(challenge()) : signedIn();
  }
  if (path === "/api/auth/login/two-step") return twoStepRoutes<T>(params, method, path, body) ?? signedIn();
  if (path === "/api/auth/setup") {
    return flag === "setup_invalid" ? fail("setup.invalid", 403) : signedIn();
  }
  if (path === "/api/auth/reset") {
    if (flag === "reset_taken") return fail("store.conflict", 409);
    if (flag === "reset_expired") return fail("auth.reset_expired", 403);
    return flag === "setup_invalid" ? fail("setup.invalid", 403) : signedIn();
  }
  if (path === "/api/auth/invite/accept") {
    return flag === "invite_invalid" ? fail("invite.invalid", 410) : signedIn();
  }
  if (path === "/api/auth/passkey/login/options") {
    if (flag === "origin") return fail("settings.origin_missing", 503);
    if (flag === "cancelled") return fail("cancelled", 0);
    if (flag === "turnstile" && !body?.["turnstile_token"]) return fail("auth.turnstile_required", 403);
    // The real browser prompt follows; screenshots use the failures above instead.
    return done({ publicKey: { challenge: "AAAAAAAAAAAAAAAAAAAAAA", rpId: location.hostname, timeout: 60000, userVerification: "preferred" } });
  }
  if (path === "/api/auth/passkey/login/verify") return signedIn();
  if (path === "/api/auth/logout") return done();
  if (path === "/api/auth/logout/others") {
    if (params.get("sessions") === "error") return fail("network", 0);
    return done({ ended: params.get("sessions") === "0" ? 0 : 2 });
  }
  if (path === "/api/auth/me" && method === "PATCH") {
    if (params.get("name") === "error") return fail("network", 0);
    me.user.display_name = String(body?.["display_name"] ?? "").trim();
    return done(user);
  }
  if (path === "/api/auth/me") return done({ ...user, passkeys: keyList(params), two_step: twoStepMe(params) });
  if (path === "/api/auth/passkey" && method === "GET") return done({ passkeys: keyList(params) });
  if (path === "/api/auth/passkey/register/options") {
    // The real server checks the proof when the key comes back; the mock fails here instead, so no prompt opens.
    if (flag === "origin") return fail("settings.origin_missing", 503);
    if (flag === "unsupported") return fail("unsupported", 0);
    if (flag === "reauth_wrong") return fail("auth.invalid_credentials", 401);
    if (flag === "reauth") return fail("auth.reauth_required", 403);
    return done({ publicKey: { challenge: "AAAAAAAAAAAAAAAAAAAAAA", rp: { id: location.hostname, name: "mock" }, user: { id: "AQ", name: "lan", displayName: "Lan" }, pubKeyCredParams: [{ type: "public-key", alg: -7 }], timeout: 60000 } });
  }
  if (path === "/api/auth/passkey/register/verify") {
    const list = keyList(params);
    // Anonymity mode stores no name (the mock keeps `settings` in this same file).
    const key = { id: Math.max(0, ...list.map((k) => k.id)) + 1, name: settings?.["anonymity"] === true ? "" : String(body?.["name"] ?? ""), created_at: Date.now(), last_used_at: null };
    list.push(key);
    return done({ passkey: key });
  }
  const del = /^\/api\/auth\/passkey\/(\d+)$/.exec(path);
  if (del && method === "DELETE") {
    if (flag === "reauth_wrong") return fail("auth.invalid_credentials", 401);
    if (flag === "reauth") return fail("auth.reauth_required", 403);
    if (flag === "conflict") return fail("store.conflict", 409);
    if (flag === "turnstile" && !body?.["turnstile_token"]) return fail("auth.turnstile_required", 403);
    setKeys(keyList(params).filter((k) => k.id !== Number(del[1])));
    return done();
  }
  const tok = tokenRoutes<T>(params, method, path, body) ?? twoStepRoutes<T>(params, method, path, body);
  if (tok) return tok;
  console.warn(`mock: ${method} ${path} is not served`);
  return fail("bad_response", 501);
}
