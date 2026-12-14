//! The mock's two-step sign-in: the `two_step` part of `/api/auth/me`, the setup, enable, recovery and
//! disable routes, and the second sign-in step. `?twostep=on|off|nopw` sets the account's state; `?auth=`
//! forces a failure: `two_step` (sign-in asks for a code), `two_step_wrong`, `two_step_expired`,
//! `reauth_wrong` (wrong password), `conflict`.

import { type JsonBody, type Method, type Result, fail } from "./client";

type Body = JsonBody | undefined;

let on: boolean | undefined;
let left = 10;

/** `?twostep=` decides the first state; later the routes keep it. */
const isOn = (params: URLSearchParams): boolean => (on ??= params.get("twostep") === "on");

export const twoStepMe = (params: URLSearchParams): { on: boolean; recovery_left: number; has_password: boolean } => ({
  on: isOn(params),
  recovery_left: left,
  has_password: params.get("twostep") !== "nopw",
});

/** True when a mock sign-in should answer with a challenge. */
export const asksForCode = (flag: string | null): boolean => flag === "two_step" || flag === "two_step_wrong" || flag === "two_step_expired";

export const challenge = (): { two_step: true; challenge: string } => ({ two_step: true, challenge: "mockMockMockMockMockMockMockMockMockMockMoc" });

/** A 21x21 test pattern inside a 4-module quiet zone: three finder squares and some fill. It only has to look like a QR code. */
function fakeQr(): { size: number; path: string } {
  const n = 21;
  const pad = 4;
  let seed = 7;
  const dark = (x: number, y: number): boolean => {
    for (const [fx, fy] of [[0, 0], [n - 7, 0], [0, n - 7]] as const) {
      const dx = x - fx;
      const dy = y - fy;
      if (dx >= 0 && dx < 7 && dy >= 0 && dy < 7) return dx === 0 || dx === 6 || dy === 0 || dy === 6 || (dx >= 2 && dx <= 4 && dy >= 2 && dy <= 4);
    }
    if ((x < 8 && y < 8) || (x > n - 9 && y < 8) || (x < 8 && y > n - 9)) return false;
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed % 3 === 0;
  };
  let path = "";
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) if (dark(x, y)) path += `M${x + pad} ${y + pad}h1v1h-1z`;
  return { size: n + 2 * pad, path };
}

/** As the Worker parses: 6 digits, or 16 base32 characters with any dashes. */
const shaped = (code: string): boolean => /^\d{6}$/.test(code) || /^[a-z2-7]{16}$/i.test(code.replace(/-/g, ""));

/** A wrong or malformed code, or undefined when it passes. */
function badCode(flag: string | null, body: Body): Result<never> | undefined {
  if (flag === "two_step_wrong") return fail("auth.two_step_wrong", 401);
  const code = String(body?.["code"] ?? "").replace(/\s/g, "");
  if (!shaped(code)) return fail("input.invalid", 400);
  return code === "000000" ? fail("auth.two_step_wrong", 401) : undefined;
}

const B32 = "abcdefghijklmnopqrstuvwxyz234567";
/** Ten fixed codes in the Worker's shape: 16 base32 characters as `xxxx-xxxx-xxxx-xxxx`. */
const codes = (): string[] =>
  Array.from({ length: 10 }, (_, i) => Array.from({ length: 16 }, (_, j) => B32[(i * 7 + j * 13 + j * j) % 32]).join("").replace(/(.{4})(?=.)/g, "$1-"));

/** The two-step routes under `/api/auth/`; undefined for any other path. */
export function twoStepRoutes<T>(params: URLSearchParams, method: Method, path: string, body: Body): Result<T> | undefined {
  const done = (value: unknown = {}): Result<T> => ({ ok: true, value: value as T });
  const flag = params.get("auth");
  if (method !== "POST") return undefined;
  if (path === "/api/auth/login/two-step") {
    if (flag === "two_step_expired") return fail("auth.two_step_expired", 401);
    if (flag === "locked") return fail("auth.locked", 429);
    return badCode(flag, body) ?? undefined;
  }
  const m = /^\/api\/auth\/two-step\/(setup|enable|recovery|disable)$/.exec(path);
  if (!m) return undefined;
  const action = m[1];
  if (action !== "enable") {
    if (params.get("twostep") === "nopw") return fail("two_step.no_password", 409);
    if (!body?.["current_password"]) return fail("auth.reauth_required", 403);
    if (flag === "reauth_wrong") return fail("auth.invalid_credentials", 401);
  }
  if (flag === "conflict") return fail("store.conflict", 409);
  if (action === "setup") return isOn(params) ? fail("store.conflict", 409) : done({ secret: "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP", uri: "otpauth://totp/mock:lan?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=mock", qr: fakeQr() });
  const bad = badCode(flag, body);
  if (bad) return bad;
  if (action === "enable") {
    on = true;
    left = 10;
    return done({ recovery_codes: codes(), ended: 2 });
  }
  if (!isOn(params)) return fail("store.conflict", 409);
  if (action === "recovery") {
    left = 10;
    return done({ recovery_codes: codes() });
  }
  on = false;
  return done();
}
