/**
 * The mock's self-update (`/api/v1/update`, Settings > Update): in memory, one step per call as the server does.
 * Flags `?update=`: `uptodate`, `older`, `min_from`, `tool` (no pack), `deploy` (needs a deploy first), `github` (unreachable), `error` (the read fails),
 * `running` (a run found open, at step 5 of 12), `health` (found at the health check, third try), `unsafe` (the newest release failed its safety check), `failed` (found failed after the canary, with a restore point), `timeout` (found failed at health with no migration run: no restore card),
 * `remember` (the server holds a token), `uptodate_remember` (up to date with a token held), `disabled_remember` (the same with a token still held), `disabled` (the switch "Allow updates from the admin" is off; every other flag has it on), `long` (very long notes), `drop` (the connection drops once, at step 5),
 * `failpre` (a migration fails during the run), `failpost` (the health check fails, after the canary).
 * `?role=writer`: 403. Mock only: no token is checked, none is stored.
 */

import { type JsonBody, type Method, type Result, fail } from "./client";
import type { UpdateTokenNeed, UpdateTokenView } from "./model.gen";
import type { Run, StepName, UpdateInfo } from "../update/types";

type Body = JsonBody | undefined;
const FLOW: readonly [StepName, Run["detail"]][] = [
  ["verify_sums", {}],
  ["fetch_index", {}],
  ["fetch_blob", {}],
  ["assets_session", {}],
  ["upload_assets", { files_done: 5, files_total: 20 }],
  ["bookmark", {}],
  ["migrate", { migration: "0035_update_state.sql" }],
  ["upload_version", {}],
  ["deploy_canary", {}],
  ["health", {}],
  ["promote", {}],
  ["cleanup", {}],
];
const NOTES = "<h2>What changed</h2><ul><li>Update the blog from Settings with one button.</li><li>Faster feeds on large blogs.</li><li>A fix for tags that lost their order.</li></ul><p>Thank you to everyone who reported problems. <a href=\"https://github.com/joiha-steven/plumblog/releases\">All releases</a></p>";
const LONG = `${NOTES}<h3>Details</h3>${"<p>Every step of the update is checked before the next one starts, and the old version stays ready until the new one has passed its test.</p>".repeat(5)}<pre><code>blog update --verify ./release</code></pre>`;

const runAt = (i: number, over: Partial<Run> = {}): Run => ({
  id: "mock-run",
  version: "0.1.2",
  from_version: "0.1.1",
  step: FLOW[i]?.[0] ?? "cleanup",
  index: i,
  total: FLOW.length,
  status: "running",
  detail: FLOW[i]?.[1] ?? {},
  error: null,
  migrated: i >= 7,
  bookmark: i >= 6 ? "00000a1b-0000c2d3-4e5f6a7b8c9d0e1f" : null,
  previous_version_id: i >= 8 ? "mock-version-old" : null,
  can_cancel: i <= 5 && over.status === undefined,
  can_roll_back: i >= 8 && (over.status === undefined || over.status === "failed"),
  can_dismiss: over.status === "rolled_back" || over.status === "cancelled" || (over.status === "failed" && i < 8),
  can_abandon: false,
  probe: i === 9 && over.status === undefined ? { path: "/api/v1/update/probe", header: "Cloudflare-Workers-Version-Overrides", value: 'mock="mock-version-new"', nonce: "0".repeat(32) } : null,
  ...over,
});

/** The token view. Flag `?perms=`: `full` (the token may read its own list), `missing` (a required one missing, one unknown), `dead` (no longer active: nothing could be checked), `short` (too short to mask), `network` (the call drops), `gone` (the blog no longer keeps a token), `redeploy` (refused until the blog is deployed again); otherwise the usual token, whose list is hidden. */
function tokenShown(perms: string | null, stored: boolean): UpdateTokenView {
  // As the server (update-token-view.mjs): a dead token is refused everything, so no light says "missing".
  const dead = perms === "dead";
  const need = (group: string, required: boolean, present: boolean | null, used = true): UpdateTokenNeed => ({ group, required, used, probe: null, present: dead ? null : present });
  const missing = perms === "missing";
  const needed = [
    need("Workers Scripts Write", true, true),
    need("D1 Write", true, !missing),
    need("Workers R2 Storage Write", false, false),
    need("Turnstile Sites Write", false, null, false),
    need("Account Analytics Read", false, missing ? null : true),
    need("Account API Tokens Write", false, perms === "full"),
  ];
  const short = perms === "short";
  const full = perms === "full";
  return {
    stored,
    token_start: short ? null : "v1a9",
    token_end: short ? null : "Qk3f",
    token_length: short ? 12 : 40,
    permissions: full ? needed.filter((n) => n.present).map((n) => n.group) : null,
    permissions_unread: dead ? "inactive" : full ? null : "refused",
    list_needs_tokens_read: !dead && !full,
    lights_read_only: !full,
    needed,
    extra: full ? ["Workers KV Storage Write", "Zone Read", "DNS Write"] : [],
  };
}

export function updateMock(params: URLSearchParams) {
  const flag = params.get("update");
  let remembered = flag === "remember" || flag === "uptodate_remember" || flag === "disabled_remember";
  let allowed = flag !== "disabled" && flag !== "disabled_remember";
  let at = flag === "running" ? 4 : flag === "stalled" ? 7 : flag === "failed" || flag === "timeout" || flag === "health" ? 9 : -1;
  let dropped = false;
  let proofed = false;
  let cleared = false;
  let tries = flag === "health" ? 2 : 0;
  const info = (): UpdateInfo => {
    const same = flag === "uptodate" || flag === "uptodate_remember" || flag === "older";
    const latest = flag === "uptodate" || flag === "uptodate_remember" ? null : { version: "0.1.2", published_at: Date.now() - 86_400_000, url: "https://github.com/joiha-steven/plumblog/releases/tag/v0.1.2", notes_html: flag === "long" ? LONG : NOTES };
    return {
      running: { version: "0.1.1", version_id: "mock-version-old" },
      latest: flag === "github" ? null : latest,
      available: !same && flag !== "github" && flag !== "unsafe",
      blocked: flag === "older" ? "older" : flag === "min_from" ? "min_from" : flag === "deploy" ? "needs_deploy" : flag === "tool" ? "no_pack" : flag === "github" ? "github_unreachable" : null,
      error: flag === "unsafe" ? "signature_invalid" : null,
      min_from: flag === "min_from" ? "0.1.1" : null,
      remember_token: remembered,
      admin_updates: allowed,
      batch_files: 5,
      run: cleared ? null : flag === "running" ? runAt(4) : flag === "stalled" ? runAt(7, { can_abandon: true }) : flag === "health" ? runAt(9, { detail: { health_tries: tries, health_ms: tries * 3000 } }) : flag === "failed" ? runAt(9, { status: "failed", error: { code: "health_failed", step: "health", detail: "mock" } }) : flag === "timeout" ? runAt(9, { status: "failed", migrated: false, error: { code: "health_timeout", step: "health", detail: "mock" } }) : null,
    };
  };

  return async <T>(method: Method, url: string, body: Body): Promise<Result<T> | undefined> => {
    // `?refresh=true` ("Check now") is the same route.
    const path = url.split("?")[0] ?? url;
    if (!/^\/api\/v1\/(update(\/run|\/token(\/view)?|\/probe)?|settings\/admin_updates)$/.test(path)) return undefined;
    const mode = params.get("mock");
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 400));
    if (mode === "offline") return fail("network", 0);
    if (params.get("role") === "writer") return fail("auth.forbidden", 403);
    if (path === "/api/v1/update") return flag === "error" || mode === "error" ? fail("internal", 500) : { ok: true, value: info() as T };
    if (path === "/api/v1/settings/admin_updates") {
      allowed = body?.["value"] === true;
      return { ok: true, value: undefined as T };
    }
    if (path === "/api/v1/update/token/view") {
      if (!body?.["current_password"] && !body?.["reauth_credential_id"]) return fail("auth.reauth_required", 403);
      if (params.get("perms") === "network") return fail("network", 0);
      if (params.get("perms") === "redeploy") return fail("update.needs_deploy", 409);
      return { ok: true, value: tokenShown(params.get("perms"), remembered && params.get("perms") !== "gone") as T };
    }
    if (path === "/api/v1/update/token") {
      // As the Worker: saving or forgetting the token needs the owner's proof (password or passkey).
      if (!body?.["current_password"] && !body?.["reauth_credential_id"]) return fail("auth.reauth_required", 403);
      remembered = body?.["remember"] === true;
      return { ok: true, value: { remember_token: remembered, old_tokens_kept: [], old_token_left: null } as T };
    }
    if (path === "/api/v1/update/probe") {
      proofed = true;
      return { ok: true, value: { ok: true } as T };
    }
    const action = body?.["action"];
    if (action === "abandon") return { ok: true, value: runAt(at, { status: "failed", error: { code: "stalled", step: "upload_version", detail: "mock" } }) as T };
    if (action === "dismiss") {
      cleared = true;
      return { ok: true, value: runAt(Math.max(at, 0), { status: "rolled_back" }) as T };
    }
    if (!remembered && (typeof body?.["token"] !== "string" || body["token"] === "")) return fail("input.invalid", 400);
    if (action === "start") at = 0;
    else if (action === "next") {
      if (flag === "drop" && at === 3 && !dropped) {
        dropped = true;
        return fail("network", 0);
      }
      if (at === 9 && !proofed) return { ok: true, value: runAt(9, { detail: { health_tries: ++tries, health_ms: tries * 3000 } }) as T };
      at++;
    } else if (action === "cancel") return { ok: true, value: runAt(Math.max(at, 0), { status: "cancelled" }) as T };
    else if (action === "rollback") return { ok: true, value: runAt(Math.max(at, 0), { status: "rolled_back" }) as T };
    else return fail("input.invalid", 400);
    if ((flag === "failpre" && at === 6) || (flag === "failpost" && at === 9) || (flag === "failed" && at === 9)) {
      const failing = FLOW[at]?.[0] ?? "health";
      const code = failing === "migrate" ? "migration_failed" : "health_failed";
      return { ok: true, value: runAt(at, { status: "failed", error: { code, step: failing, detail: "mock" } }) as T };
    }
    return { ok: true, value: (at >= FLOW.length ? runAt(FLOW.length - 1, { status: "done", index: FLOW.length }) : runAt(at)) as T };
  };
}
