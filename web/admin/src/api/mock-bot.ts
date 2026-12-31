/**
 * The mock's bot check (Settings > Comments): `?bot=` picks how the page finds it (`off`, `notoken`, `noswitch`, `neither`,
 * `origin`, `on`; none: on, set up by `blog setup`, so nothing to press). `?botfail=<code>` refuses the press,
 * `?botcli`: deployed from a terminal; `?botslow` never starts the new version. After a press the third read answers from the new version.
 */

import { type JsonBody, type Method, type Result, fail } from "./client";

let reads = -1; // counts the reads since the press; -1 before one
const params = (): URLSearchParams => new URLSearchParams(location.search);

/** The bot check's part of `GET /api/v1/comments/setup`. */
export function botSetup(): { turnstile: string; token_stored: boolean; admin_updates: boolean; version_id: string; deployed_by_cli: boolean } {
  const flag = params().get("bot");
  if (reads >= 0) reads++;
  const moved = reads > 2 && !params().has("botslow");
  const off = flag !== null && flag !== "on";
  return {
    turnstile: flag === "origin" ? "origin" : off && !moved ? "site_key" : "ready",
    token_stored: flag === "off" || flag === "on" || flag === "noswitch",
    admin_updates: flag === "off" || flag === "on" || flag === "notoken",
    version_id: moved ? "mock-new" : "mock-old",
    deployed_by_cli: flag === null || params().has("botcli"),
  };
}

export async function botMock<T>(method: Method, path: string, body?: JsonBody): Promise<Result<T> | undefined> {
  if (method !== "POST" || path !== "/api/v1/update/turnstile") return undefined;
  await new Promise((r) => setTimeout(r, 400));
  const b = body as Record<string, unknown> | undefined;
  if (!b?.["current_password"] && !b?.["reauth_credential_id"]) return fail("auth.reauth_required", 403);
  const code = params().get("botfail");
  if (code && !b["replace"]) return fail(code as Parameters<typeof fail>[0], code === "network" ? 0 : 409);
  const fresh = params().get("bot") === "off" || b["replace"] === true;
  if (fresh) reads = 0;
  return { ok: true, value: { widget_created: fresh, host_added: false, secret_stored: fresh, site_key_stored: fresh, version_id: "mock-old" } as T };
}
