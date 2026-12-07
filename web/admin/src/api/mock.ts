/**
 * The same interface as client.ts over web/admin/fixtures, for building screens before their
 * API exists (`scripts/admin-dev`). Query flags force each state for review and screenshots:
 * `?mock=loading|error|offline|empty`, `?role=writer`, `?demo=1` (every write is refused as on the demo site). The auth endpoints answer from
 * `?auth=`: `out` (signed out), `wrong|locked|turnstile|origin|setup_invalid|reset_expired|reset_taken|invite_invalid|
 * offline|cancelled` force that failure (`turnstile_hold`: like `turnstile`, then a call with a
 * token never answers, to hold the busy state for a screenshot); otherwise a call succeeds after a short wait.
 * Adding or removing a passkey (account screen): `reauth_wrong|reauth|conflict|origin|unsupported|turnstile`
 * fail as the server does (`turnstile`: removing only; adding sends its token after the browser prompt), before any browser prompt (no real WebAuthn runs in shots); `?passkeys=0`
 * starts with none. Removing works on a list kept in memory. `?upload=quota` answers 429 `media.daily_quota` (and `?usage=error|off` shapes `GET /api/v1/media/usage`); `?upload=fail` makes uploads fail
 * halfway and `?upload=slow` takes 20 s. API tokens (`/api/auth/tokens`, account screen): `?tokens=0|error|forbidden`; a create asks to confirm (`current_password`, or `reauth_*` for a passkey), and `?auth=reauth_wrong|reauth|locked|turnstile` fail it like the passkey forms. `POST /api/auth/logout/others` answers `{ended: 2}` (`?sessions=0` answers 0, `?sessions=error` fails).
 *
 * Publishing: a post update with `status` follows the server's rules (a draft carries no time, a
 * scheduled time must be in the future); `?slug=taken` makes the first publish fail once with a
 * taken slug; trash and restore work on the same list. `?create=slow` leaves every create
 * unanswered (the editor's "still saving" message).
 *
 * The system log (`logList`) answers as `GET /api/v1/log` does: filters, opaque cursor, newest first,
 * `auth.forbidden` for a writer. fixtures/log.json holds fixed times; the mock shifts them so the
 * newest entry is 20 minutes old, which keeps "Last 24 hours" and the day headings meaningful.
 * `?log=loading|error|offline|empty` forces a state on the log alone.
 * The media library lives in memory too (fixtures/media.json; `?mock=empty` empties it, `?media=error`
 * fails only its list; delete answers 403 for another's picture to a writer and 409 with the posts while in use).
 * Settings (`/api/v1/settings`): a map kept in memory from fixtures/settings.json (`?mock=empty`: every key
 * absent, so the defaults show). Writes need the owner (`?role=writer` gets 403 `auth.forbidden`);
 * `?settings=off` starts with `multilang` off; `?settings=anon` starts with `anonymity` on (the sweep already run);
 * `anonymity` (owner only, true/false): switching on sweeps (deletes `site_timezone`, clears passkey names and last-used times)
 * and, while on, writing `site_timezone` fails with 409 `settings.anonymity_on`;
 * `?settings=anon_late` turns it on just before a zone write (another tab did), `anon_fail` loses the switch's save (network),
 * `?clean=N` (with `anon`) is how many older images still hold hidden data, read by `GET /api/v1/media/clean/status` (default 3, `0` none, `error` fails it),
 * `anon_unfinished` saves it and then answers 500 (the clearing failed), `anon_unknown` loses the save and the read after it;
 * `?plan=free|paid|unknown|override` sets the Cloudflare plan the account was detected on (and the site's choice): `free`
 * (detected free, Paid cannot be chosen), `paid`, `unknown` (nothing detected, the default), `override` (detected paid, the
 * owner chose free); a save of `paid` on a free account fails with 400 `input.invalid` as the Worker answers;
 * `?menu=empty|gone|full|long|fail` shapes the main menu (the deprecated `site_menu_tags`, Appearance): none, an id with no tag, six tags, six with long names, a save that fails (500); `?menu=items` stores `site_menu` with a page, tags and a link, and `?menu=items-full` eight items;
 * `?settings=invalid` makes writing `site_per_page` fail with 400 `input.invalid`, as a refused value would;
 * `?settings=clash` makes turning `multilang` off (or changing `site_lang` while off) fail with 409
 * `settings.multilang_slug_clash`, `over_save` makes writing `multilang` fail with 429 `settings.languages_over_save`;
 * `?settings=off_over_d1` makes turning `multilang` off fail with 429 `settings.languages_over_d1` with a time to retry
 * (the next 00:00 UTC), `off_over_d1_never` the same for a flip bigger than a whole free day (no time).
 * Appearance and Plugins (`/api/v1/themes`, `/api/v1/plugins`, fixtures/theme-declarations.json and plugins.json): option
 * values and plugin states are kept in memory; declarations answer in `?lang=` (English and Vietnamese fixtures).
 * `?mock=empty` leaves no plugins and every option at its default. `?options=` forces `invalid` (writing `excerpt_words`
 * or a plugin's `heading` fails with 400 `input.invalid`), `unavailable` (the bound theme did not load: the list says so, its
 * declarations answer 409 `theme.unavailable`), `bare` (a theme with no options), `plugin-error` (switching a plugin fails) `list-error` (only the theme list fails) or `removed` (every plugin is gone from the build, so none has settings).
 *
 * People and invitations (`/api/v1/users`, `/api/v1/invites`, Settings): in memory from fixtures/users.json
 * (`?mock=empty`: only you, no invitations; `?role=writer`: 403). The last-owner rule is the server's.
 * `?users=error` fails only the people list, `last_owner|gone|forbidden|posts` makes every change fail that way
 * (`posts`: delete refused because the person still has posts); `?invites=error` fails only the invitations list.
 *
 * Tags (`/api/v1/tags`, `/api/v1/tags/top`, `/api/v1/tags/{id}`) from fixtures/tags.json, counted over the posts
 * like the server (kind post, not trashed, at most 8, `more` when the site has others): `?tags=none` (no tags),
 * `many` (60 more, some with long names), `error` (the top list fails); `?counts=cap` puts published at the cap.
 * Webhooks (`/api/v1/webhooks`): mock-webhooks.ts, its own chunk (flags in its header).
 * Stats (`/api/v1/stats`): mock-stats.ts, its own chunk (`?stats=off|unconnected|empty|approx|gaps|loading|error|offline`).
 *
 * Posts live in memory, from fixtures/posts.json, and reset on page load; the long post (id 1)
 * keeps its body in post-1.txt, so its `markdown` in the JSON is empty and is filled in here.
 * They answer as `/api/v1/posts` does: paged lists (opaque cursor), `post.not_found`, 409
 * `store.conflict` on a stale `expected_version` (`?conflict=1` makes the first update
 * conflict, as if another device saved first) or a taken slug. Rendering is not simulated:
 * `html` stays as the fixture has it, and the only warning computed is `markdown.math_invalid`.
 */

import me from "../../fixtures/me.json";
import logEntries from "../../fixtures/log.json";
import mediaFixtures from "../../fixtures/media.json";
import { MEDIA_TYPES } from "./media-types.gen";
import { mimeOf } from "../media/kinds";
import posts from "../../fixtures/posts.json";
import settingsFixture from "../../fixtures/settings.json";
import seriesFixtures from "../../fixtures/series.json";
import tagFixtures from "../../fixtures/tags.json";
import tokenFixtures from "../../fixtures/tokens.json";
import usersFixture from "../../fixtures/users.json";
import longPost from "../../fixtures/post-1.txt";
import { TAXON_SLUG, isSlug } from "../editor/slug";
import { type Api, type Encoder, type JsonBody, type LogQuery, type Me, type Media, type MediaItem, type MediaPage, type Method, type Result, fail } from "./client";
import { LOG_KINDS, LOG_LEVELS, type Invite, type LogEntry, type LogPage, type PluginInfo, type Post, type PostCreateInput, type PostPage, type PostRead, type PostUpdateInput, type RenderWarning, type TagTop, type TagUse, type ThemeInfo, type User } from "./model.gen";

/** `crates/store` COUNT_CAP: each status count stops there. */
const COUNT_CAP = 1000;

/** Cloudflare's public always-pass Turnstile key: the real widget works in dev. */
type Tag = Pick<TagUse, "id" | "slug" | "name">;
const TEST_SITE_KEY = "1x00000000000000000000AA";
/** Set by a mock sign-in, so `?auth=out` (still in the page's own address) lets the writer back in. */
const SIGNED_IN = "pb.mock.signed-in";

type Body = JsonBody | undefined;

interface Key {
  id: number;
  name: string;
  created_at: number;
  last_used_at: number | null;
}
/** The mock's passkeys; reset by a page load, like the rest of the mock. */
let keys: Key[] | undefined;
const keyList = (params: URLSearchParams): Key[] => {
  const list = rawKeys(params);
  // `?settings=anon`: the passkeys are already swept, whichever call comes first.
  if (params.get("settings") === "anon" && !anonSeen) sweep(params);
  return list;
};
const rawKeys = (params: URLSearchParams): Key[] =>
  (keys ??=
    params.get("passkeys") === "0"
      ? []
      : [
          { id: 1, name: "MacBook Pro", created_at: Date.UTC(2026, 8, 3), last_used_at: Date.UTC(2026, 10, 24) },
          { id: 2, name: "iPhone 16", created_at: Date.UTC(2026, 10, 12), last_used_at: null },
        ]);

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
async function auth<T>(params: URLSearchParams, method: Method, path: string, body: Body): Promise<Result<T>> {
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
    return signedIn();
  }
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
  if (path === "/api/auth/me") return done({ ...user, passkeys: keyList(params) });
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
    keys = keyList(params).filter((k) => k.id !== Number(del[1]));
    return done();
  }
  const tok = tokenRoutes<T>(params, method, path, body);
  if (tok) return tok;
  console.warn(`mock: ${method} ${path} is not served`);
  return fail("bad_response", 501);
}

const PAGE = 20;
const LOG_PAGE = 50;
const LOG_LEVEL_RANK: Record<string, number> = Object.fromEntries(LOG_LEVELS.map((l, i) => [l, i]));
const LOG_NEWEST_AGO = 20 * 60_000;

/** The server's search, roughly: every word starts a word of the title or text, accents and case ignored. */
function matches(q: string, p: { title: string; markdown: string }): boolean {
  const fold = (x: string): string[] => x.normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/\u0111/g, "d").replace(/\u0110/g, "D").toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const words = fold(`${p.title} ${p.markdown}`);
  const want = fold(q).slice(0, 8);
  return want.length > 0 && want.every((w) => words.some((x) => x.startsWith(w)));
}

/** Whether an entry passes the filters, as the server applies them (`level` is a minimum). */
function logMatches(e: LogEntry, q: LogQuery): boolean {
  if (q.kind !== undefined && e.kind !== q.kind) return false;
  if (q.level !== undefined && (LOG_LEVEL_RANK[e.level] ?? 0) < (LOG_LEVEL_RANK[q.level] ?? 0)) return false;
  if (q.code !== undefined && e.error_code !== q.code) return false;
  if (q.actor !== undefined && e.actor_id !== q.actor) return false;
  if (q.from !== undefined && e.at < q.from) return false;
  if (q.to !== undefined && e.at >= q.to) return false;
  if (q.q !== undefined) {
    const needle = q.q.toLowerCase();
    const hit = e.request_id === q.q || e.subject.toLowerCase().includes(needle) || e.fields.some((f) => f.value.toLowerCase().includes(needle));
    if (!hit) return false;
  }
  return true;
}

/** A few of the Worker's zones, as `GET /api/v1/timezones` lists them (the real list is generated, about 400; CST6CDT is in it, and Safari cannot format it, so tools/webkit-smoke.mjs needs it here). */
const ZONES = ["Africa/Cairo", "America/Chicago", "CST6CDT", "America/Los_Angeles", "America/New_York", "America/Sao_Paulo", "Asia/Bangkok", "Asia/Ho_Chi_Minh", "Asia/Kolkata", "Asia/Tokyo", "Australia/Sydney", "Europe/London", "Europe/Paris", "Pacific/Auckland", "UTC"];

const ZONE_ALIASES: Record<string, string> = { "Asia/Saigon": "Asia/Ho_Chi_Minh", "Asia/Calcutta": "Asia/Kolkata", "US/Pacific": "America/Los_Angeles" };

/** The numbers the Worker sends beside the settings (`plumblog_model::plan::plans_json`). */
const PLANS = {
  free: { d1_daily_rows: 100_000, write_daily_rows: 25_000, upload_daily_bytes: 2 * 2 ** 30, write_per_minute: 300, search_per_minute: 30, prerender_posts: 3 },
  paid: { d1_daily_rows: 1_600_000, write_daily_rows: 400_000, upload_daily_bytes: 20 * 2 ** 30, write_per_minute: 600, search_per_minute: 60, prerender_posts: 12 },
};
let planSeen = false;
/** The mock's settings; reset by a page load, like the rest of the mock. */
let settings: Record<string, unknown> | undefined;

/** A post as a refused change names it (mock data, not UI text). */
const clashPost = (id: number, title: string, slug: string, lang: string) => ({ id, title, slug, lang });

let anonSeen = false;
let anonStart = false;
// `?settings=anon_unknown`: the read right after a lost switch save is lost too.
let loseNextRead = false;
/** What switching anonymity on deletes right now, as the server's sweep does. */
function sweep(params: URLSearchParams): void {
  anonSeen = true;
  if (settings) {
    settings["anonymity"] = true;
    delete settings["site_timezone"];
  }
  for (const k of keyList(params)) {
    k.name = "";
    k.last_used_at = null;
  }
}

async function settingsCall<T>(params: URLSearchParams, method: Method, key: string | undefined, body: Body): Promise<Result<T>> {
  const mode = params.get("mock");
  if (mode === "loading") await new Promise(() => undefined);
  await new Promise((r) => setTimeout(r, 250));
  if (mode === "error") return fail("internal", 500);
  if (mode === "offline") return fail("network", 0);
  settings ??= mode === "empty" ? {} : structuredClone(settingsFixture);
  // The main menu (Appearance): `?menu=empty` none, `gone` one id with no tag, `full` six, `long` six with very long names (with `?tags=many`), else three (a new page load resets it).
  const menuMode = params.get("menu");
  if (settings["site_menu"] === undefined && mode !== "empty" && menuMode?.startsWith("items")) {
    const link = { label: "GitHub", url: "https://github.com/plumblog" };
    settings["site_menu"] = menuMode === "items-full" ? [{ page: 4 }, { tag: 1 }, { tag: 4 }, { tag: 6 }, { page: 32 }, link, { label: "Newsletter", url: "/newsletter" }, { label: "Mail", url: "mailto:me@example.com" }] : [{ page: 4 }, { tag: 1 }, { tag: 4 }, link];
  }
  if (settings["site_menu_tags"] === undefined && mode !== "empty") {
    const menu = params.get("menu");
    settings["site_menu_tags"] = menu === "empty" ? [] : menu === "gone" ? [1, 9999, 4] : menu === "full" ? [1, 2, 3, 4, 5, 6] : menu === "long" ? [100, 107, 114, 1, 4, 6] : [1, 4, 6];
  }
  if (params.get("settings") === "off" && settings["multilang"] === "by_lang") settings["multilang"] = "off";
  // `?blog=many`: eight blog languages, to see the add buttons and the panel with a long list.
  if (params.get("blog") === "many") settings["site_languages"] = ["vi", "en", "fr", "de", "ja", "pt-br", "zh-hant", "es"];
  // `?settings=zone`: the site has a time zone (none otherwise, as a new site).
  if (params.get("settings") === "zone") settings["site_timezone"] ??= "Asia/Ho_Chi_Minh";
  if (params.get("settings") === "anon" && !anonStart) {
    anonStart = true;
    settings["anonymity"] = true;
    delete settings["site_timezone"];
  }
  const plan = params.get("plan");
  if (plan && !planSeen) {
    planSeen = true;
    if (plan === "free" || plan === "paid" || plan === "override") settings["cloudflare_plan_detected"] = plan === "free" ? "free" : "paid";
    settings["cloudflare_plan"] = plan === "paid" ? "paid" : plan === "unknown" ? undefined : "free";
    if (plan === "unknown") delete settings["cloudflare_plan"];
  }
  if (method === "GET" && key === undefined) {
    if (loseNextRead) {
      loseNextRead = false;
      return fail("network", 0);
    }
    return { ok: true, value: { settings: structuredClone(settings), plans: PLANS } as T };
  }
  if (key === undefined) return fail("api.not_found", 404);
  if (params.get("role") === "writer") return fail("auth.forbidden", 403);
  if (method === "PUT") {
    if (body?.["value"] === undefined) return fail("input.invalid", 400, { field: "value" });
    if (params.get("settings") === "invalid" && key === "site_per_page") return fail("input.invalid", 400, { field: "value" });
    if (key === "anonymity" && typeof body["value"] !== "boolean") return fail("input.invalid", 400, { field: "value" });
    if (key === "cloudflare_plan" && body["value"] !== "free" && body["value"] !== "paid") return fail("input.invalid", 400, { field: "value" });
    if (key === "cloudflare_plan" && body["value"] === "paid" && settings["cloudflare_plan_detected"] === "free") return fail("input.invalid", 400, { field: "value" });
    // `anon_late`: another tab turned the mode on after this page loaded, so a zone save meets the 409.
    if (params.get("settings") === "anon_late" && key === "site_timezone") settings["anonymity"] = true;
    // `anon_fail`: the switch's save is lost on the way, as offline.
    if (params.get("settings") === "anon_fail" && key === "anonymity") return fail("network", 0);
    if (params.get("settings") === "anon_unknown" && key === "anonymity") {
      loseNextRead = true;
      return fail("network", 0);
    }
    // `anon_unfinished`: the server saves the switch, then its clearing fails (500), as a timed-out sweep would.
    if (params.get("settings") === "anon_unfinished" && key === "anonymity" && body["value"] === true) {
      settings[key] = true;
      sweep(params);
      return fail("internal", 500);
    }
    if (key === "site_timezone" && settings["anonymity"] === true) return fail("settings.anonymity_on", 409);
    if (key === "site_timezone" && !ZONES.includes(String(body["value"]))) return fail("input.invalid", 400, { field: "value" });
    if (key === "multilang" && body["value"] !== "off" && body["value"] !== "by_lang") return fail("settings.multilang_invalid", 400, { field: "value" });
    const flag = params.get("settings");
    if (flag === "clash" && ((key === "multilang" && body["value"] === "off") || (key === "site_lang" && settings["multilang"] !== "by_lang"))) return fail("settings.multilang_slug_clash", 409, { clashes: [[1, 2], [3, 4]], clash_posts: [clashPost(1, "M\u1ed9t ng\u00e0y \u1edf \u0110\u00e0 L\u1ea1t", "da-lat", "vi"), clashPost(2, "A day in Da Lat", "da-lat", "en"), clashPost(3, "C\u00e0 ph\u00ea s\u00e1ng", "ca-phe", "vi"), clashPost(4, "Morning coffee", "ca-phe", "vi")] });
    if (flag === "off_over_d1" && key === "multilang" && body["value"] === "off") return fail("settings.languages_over_d1", 429, { estimated_rows: 14000, limit_rows: 100000, left_rows: 4000, resets_at: (Math.floor(Date.now() / 86_400_000) + 1) * 86_400_000 });
    if (flag === "off_over_d1_never" && key === "multilang" && body["value"] === "off") return fail("settings.languages_over_d1", 429, { estimated_rows: 120000, limit_rows: 100000, left_rows: 100000 });
    if (flag === "over_save" && key === "multilang") return fail("settings.languages_over_save", 429, { estimated_reads: 2400000, limit_reads: 2000000, estimated_rows: 30000, limit_rows: 40000 });
    // The Worker's rule: distinct positive tag ids, at most six.
    if (key === "site_menu_tags") {
      const v = body["value"];
      if (!Array.isArray(v) || v.length > 6 || new Set(v).size !== v.length || !v.every((x) => typeof x === "number" && Number.isInteger(x) && x > 0)) return fail("input.invalid", 400, { field: "value" });
      if (params.get("menu") === "fail") return fail("internal", 500);
    }
    // The Worker's rule for `site_menu`, roughly: at most eight items (each fully checked there).
    if (key === "site_menu") {
      const v = body["value"];
      if (!Array.isArray(v) || v.length > 8) return fail("input.invalid", 400, { field: "value" });
      if (params.get("menu") === "fail") return fail("internal", 500);
    }
    settings[key] = body["value"];
    if (key === "anonymity" && body["value"] === true) sweep(params);
  } else if (method === "DELETE") {
    delete settings[key];
  }
  else return fail("api.not_found", 404);
  return { ok: true, value: undefined as T };
}

/** The mock's option values (`themes/<name>`, `plugins/<name>`) and plugin switches; reset by a page load. */
interface OptionState {
  values: Record<string, Record<string, unknown>>;
  plugins: PluginInfo[];
}
const optionStates = new WeakMap<URLSearchParams, OptionState>();

/** Like the API's `?lang=`: a description in Vietnamese when the fixture has one, else as stored (English). */
const translated = <X extends { name: string; title: string | null; description: string | null }>(x: X, vi: Record<string, string>, titles: Record<string, string>, l: string): X =>
  l === "vi" ? { ...x, description: vi[x.name] ?? x.description, title: titles[x.name] ?? x.title } : x;

/** `/api/v1/themes[...]` and `/api/v1/plugins[...]`; undefined for any other path. */
async function optionsCall<T>(params: URLSearchParams, method: Method, path: string, body: Body): Promise<Result<T> | undefined> {
  const url = /^\/api\/v1\/(themes|plugins)(?:\/([a-z0-9_-]+)(?:\/(declarations|options)(?:\/([a-z0-9_]+))?)?)?(?:\?lang=([\w-]+))?$/.exec(path);
  if (!url) return undefined;
  const [, kind, named, what, key, lang] = url;
  // `_active`: the server's alias for the active theme on the read routes.
  const name = kind === "themes" && method === "GET" && named === "_active" ? "spring" : named;
  const mode = params.get("mock");
  if (mode === "loading") await new Promise(() => undefined);
  await new Promise((r) => setTimeout(r, 250));
  if (mode === "error") return fail("internal", 500);
  if (mode === "offline") return fail("network", 0);
  // Loaded on first use so the dev shell does not carry them (the shell has a size budget).
  const [themeFixtures, pluginFixtures] = await Promise.all([import("../../fixtures/theme-declarations.json"), import("../../fixtures/plugins.json")]).then(([a, b]) => [a.default, b.default] as const);
  const flag = params.get("options");
  const done = (value: unknown): Result<T> => ({ ok: true, value: structuredClone(value) as T });
  const writer = params.get("role") === "writer";
  const l = lang?.startsWith("vi") ? "vi" : "en";
  let state = optionStates.get(params);
  if (!state) {
    state = {
      values: {
        "themes/spring": mode === "empty" ? {} : structuredClone(themeFixtures.stored),
        ...Object.fromEntries(Object.entries(pluginFixtures.stored).map(([n, v]) => [`plugins/${n}`, mode === "empty" ? {} : structuredClone(v)])),
      },
      plugins: mode === "empty" ? [] : structuredClone(pluginFixtures.plugins).map((x) => (flag === "removed" ? { ...x, available: false } : x)),
    };
    optionStates.set(params, state);
  }
  const { values: optionValues, plugins } = state;
  if (kind === "themes" && name === undefined) {
    // `?options=list-error`: only the theme list fails, the active theme's form still loads.
    if (flag === "list-error") return fail("internal", 500);
    const themes = (structuredClone(themeFixtures.themes) as ThemeInfo[]).map((x) => translated(x, themeFixtures.description_vi, themeFixtures.title_vi, l));
    if (flag === "unavailable") themes.push({ name: "gazette", title: null, version: null, description: null, author: null, active: false, source: "pushed", available: false });
    return done({ themes });
  }
  if (kind === "plugins" && name === undefined) return done({ plugins: plugins.map((x) => translated(x, pluginFixtures.description_vi, pluginFixtures.title_vi, l)) });
  if (kind === "plugins" && what === undefined && method === "PUT") {
    if (writer) return fail("auth.forbidden", 403);
    const p = plugins.find((x) => x.name === name);
    // Like the API: a plugin that is not in the build cannot be switched on, only off.
    if (!p || (!p.available && body?.["enabled"] === true)) return fail("store.not_found", 404);
    if (flag === "plugin-error") return fail("internal", 500);
    p.enabled = body?.["enabled"] === true;
    p.disabled_reason = null;
    return { ok: true, value: undefined as T };
  }
  const owner = `${kind}/${name}`;
  const known = kind === "themes" ? themeFixtures.themes.some((x) => x.name === name) : plugins.some((x) => x.name === name && x.available);
  if (!known) return fail("store.not_found", 404, { field: "name" });
  if (what === "declarations") {
    if (kind === "plugins" && writer) return fail("auth.forbidden", 403);
    if (kind === "themes") {
      if (flag === "unavailable") return fail("theme.unavailable", 409);
      const d = structuredClone(themeFixtures.declarations[l]);
      return done(flag === "bare" ? { ...d, groups: [], options: [] } : d);
    }
    const all = pluginFixtures.declarations as Record<string, Record<string, unknown>>;
    return done(all[name ?? ""]?.[l]);
  }
  const values = (optionValues[owner] ??= {});
  if (what === "options" && method === "GET" && key === undefined) return done({ options: values });
  if (writer) return fail("auth.forbidden", 403);
  if (what === "options" && method === "PUT" && key !== undefined) {
    if (body?.["value"] === undefined) return fail("input.invalid", 400, { field: "value" });
    if (flag === "invalid" && (key === "excerpt_words" || key === "heading")) return fail("input.invalid", 400, { field: "value" });
    values[key] = body["value"];
    return { ok: true, value: undefined as T };
  }
  if (what === "options" && method === "DELETE" && key === undefined) {
    optionValues[owner] = {};
    return { ok: true, value: undefined as T };
  }
  return fail("api.not_found", 404);
}

const DAY = 86_400_000;

/** The mock's people and invitations; each mock API starts from the fixture. */
function peopleMock(params: URLSearchParams, signedIn: number) {
  const empty = params.get("mock") === "empty";
  let users: User[] = (usersFixture.users as User[]).filter((u) => !empty || u.id === signedIn).map((u) => structuredClone(u));
  let invites: Invite[] = empty
    ? []
    : usersFixture.invites.map((i) => ({ id: i.id, role: i.role, created_by: i.created_by, created_at: Date.now() - i.created_ago_days * DAY, expires_at: Date.now() + i.expires_in_days * DAY }));
  const flag = params.get("users");
  const activeOwners = (): User[] => users.filter((u) => u.role === "owner" && u.disabled_at === null);

  return async <T>(method: Method, path: string, body: Body): Promise<Result<T> | undefined> => {
    const um = /^\/api\/v1\/users(?:\?(.*)|\/(\d+)(?:\/(role|disabled))?)?$/.exec(path);
    const im = /^\/api\/v1\/invites(?:\/(\d+))?$/.exec(path);
    if (!um && !im) return undefined;
    const mode = params.get("mock");
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 200));
    if (mode === "offline") return fail("network", 0);
    if (mode === "error") return fail("internal", 500);
    if (params.get("role") === "writer") return fail("auth.forbidden", 403);
    const done = (value: unknown): Result<T> => ({ ok: true, value: value as T });
    if (im) {
      if (method === "GET" && im[1] === undefined) return params.get("invites") === "error" ? fail("internal", 500) : done({ invites: structuredClone(invites) });
      if (method === "POST" && im[1] === undefined) {
        const role = body?.["role"];
        const at = body?.["expires_at"];
        if ((role !== "owner" && role !== "writer") || (at !== undefined && (typeof at !== "number" || at <= Date.now() || at > Date.now() + 30 * DAY))) return fail("input.invalid", 400, { field: "expires_at" });
        const made = { id: Math.max(0, ...invites.map((i) => i.id)) + 1, role, created_by: signedIn, created_at: Date.now(), expires_at: at ?? Date.now() + 7 * DAY };
        invites.push(made);
        return done({ ...made, code: "mock-7f3a-91c2-b2d8-44e0" });
      }
      if (method === "DELETE" && im[1] !== undefined) {
        const at = invites.findIndex((i) => i.id === Number(im[1]));
        if (at < 0 || flag === "gone") return fail("store.not_found", 404);
        invites.splice(at, 1);
        return done(undefined);
      }
      return fail("api.not_found", 404);
    }
    if (um && method === "GET" && um[2] === undefined) {
      if (flag === "error") return fail("internal", 500);
      const q = new URLSearchParams(um[1] ?? "");
      const after = Number(q.get("cursor") ?? 0);
      const limit = Number(q.get("limit") ?? PAGE);
      const rest = [...users].sort((a, b) => a.id - b.id).filter((u) => u.id > after);
      const page = rest.slice(0, limit);
      const last = page[page.length - 1];
      return done({ users: structuredClone(page), next_cursor: rest.length > limit && last ? String(last.id) : null });
    }
    const target = users.find((u) => u.id === Number(um?.[2]));
    if (!um || um[2] === undefined || !target || flag === "gone") return fail("user.not_found", 404);
    if (flag === "forbidden") return fail("auth.forbidden", 403);
    // Takes the person out of the active owners: refused when they are the only one left.
    const leaving = target.role === "owner" && target.disabled_at === null && activeOwners().length === 1;
    if (method === "PUT" && um[3] === "role") {
      const role = body?.["role"];
      if (role !== "owner" && role !== "writer") return fail("input.invalid", 400, { field: "role" });
      if (role !== "owner" && (flag === "last_owner" || leaving)) return fail("user.last_owner", 409);
      if (target.role === "owner" && role !== "owner") invites = invites.filter((i) => i.created_by !== target.id);
      target.role = role;
      target.updated_at = Date.now();
      return done(structuredClone(target));
    }
    if (method === "PUT" && um[3] === "disabled") {
      const off = body?.["disabled"] === true;
      if (off && (flag === "last_owner" || leaving)) return fail("user.last_owner", 409);
      target.disabled_at = off ? Date.now() : null;
      target.updated_at = Date.now();
      return done(structuredClone(target));
    }
    if (method === "DELETE" && um[3] === undefined) {
      if (flag === "last_owner" || leaving) return fail("user.last_owner", 409);
      if (flag === "posts" || (posts as Post[]).some((p) => p.author_id === target.id)) return fail("store.conflict", 409);
      users = users.filter((u) => u !== target);
      return done(undefined);
    }
    return fail("api.not_found", 404);
  };
}

/** An approximation: the server warns on TeX that does not render (`$\notacommand$`); the mock
 * only knows a `$$` that never closes, enough to show a warning. */
const warningsOf = (markdown: string): RenderWarning[] =>
  (markdown.match(/\$\$/g)?.length ?? 0) % 2 === 1 ? ["markdown.math_invalid"] : [];

const wordsOf = (markdown: string): number => markdown.split(/\s+/).filter(Boolean).length;
/** A rough automatic excerpt (the server's comes from the rendered text): the first 30 words, marks dropped. */
const autoExcerpt = (markdown: string): string => markdown.replace(/[#*_>`[\]()!~=-]+/g, " ").split(/\s+/).filter(Boolean).slice(0, 30).join(" ");

const nextResetAt = (now: number): number => (Math.floor(now / 86_400_000) + 1) * 86_400_000;

/** `GET /api/v1/media/usage`: 0.4 GiB used of the cap setting (default 2 GiB); `?usage=error` fails it, `?usage=off` is a cap of 0. */
function usageCall<T>(params: URLSearchParams): Result<T> {
  if (params.get("usage") === "error") return fail("internal", 500);
  const GIB = 2 ** 30;
  const set = settings?.["upload_daily_bytes"];
  const limit = params.get("usage") === "off" ? 0 : typeof set === "number" ? set : 2 * GIB;
  const used = Math.round(0.4 * GIB);
  const fileMax = settings?.["media_file_max_bytes"];
  return { ok: true, value: { used_bytes: used, limit_bytes: limit, left_bytes: Math.max(0, limit - used), resets_at: nextResetAt(Date.now()), file_max_bytes: typeof fileMax === "number" ? fileMax : 500 * 2 ** 20, part_bytes: 10 * 2 ** 20 } as T };
}

export function mockApi(params: URLSearchParams): Api {
  const mode = params.get("mock");
  const up = params.get("upload");
  let mediaId = 100;
  const sizes = params.get("sizes");
  const encoder: Encoder = async (_file, { signal, onProgress }) => {
    const total = 4;
    for (let done = 1; done <= total; done++) {
      await new Promise((r) => {
        const id = setTimeout(r, sizes === "slow" ? 5000 : 200);
        signal?.addEventListener("abort", () => (clearTimeout(id), r(undefined)), { once: true });
      });
      if (signal?.aborted) throw new DOMException("aborted", "AbortError");
      if (sizes === "none") return { variants: [], skipped: [{ reason: "encoder_unavailable" }] };
      onProgress?.({ done, total });
    }
    const v = (mime: "image/avif" | "image/webp", width: number) => ({ mime, width, height: width, bytes: new Uint8Array(4), sha256: "0".repeat(64) });
    if (sizes === "part") return { variants: [v("image/webp", 480), v("image/webp", 960)], skipped: [{ reason: "encoder_unavailable", mime: "image/avif" }] };
    return { variants: [v("image/avif", 480), v("image/webp", 480)], skipped: [] };
  };
  const role = params.get("role") === "writer" ? "writer" : "owner";
  const store: Post[] = (posts as Post[]).map((p) => structuredClone(p));
  // Fixed times in the fixture, shifted once so the newest entry is 20 minutes old.
  const newest = Math.max(...(logEntries as LogEntry[]).map((e) => e.at));
  const logStore: LogEntry[] = (logEntries as LogEntry[]).map((e) => ({ ...structuredClone(e), at: e.at + Date.now() - LOG_NEWEST_AGO - newest }));
  const library: MediaItem[] = (mediaFixtures as MediaItem[]).map((m) => structuredClone(m));
  const first = store.find((p) => p.id === 1);
  if (first) first.markdown = longPost;
  /** The first update fails once with the server's newer version when `?conflict=1`. */
  let conflictPending = params.get("conflict") === "1";
  /** The first publish fails once with a taken slug when `?slug=taken`. */
  let slugPending = params.get("slug") === "taken";
  const people = peopleMock(params, me.user.id);
  const tagMode = params.get("tags");
  const tags: Tag[] =
    mode === "empty" || tagMode === "none"
      ? []
      : [
          ...(tagFixtures as Tag[]),
          // `?tags=huge`: past the editor's 1,000-tag cap.
          ...(tagMode === "huge" ? Array.from({ length: 1050 }, (_, i) => ({ id: 2000 + i, slug: `bulk-${i}`, name: `Kho ${String(i).padStart(4, "0")}` })) : []),
          ...(tagMode === "many" ? Array.from({ length: 60 }, (_, i) => ({ id: 100 + i, slug: `extra-${i}`, name: i % 7 === 0 ? `M\u1ed9t th\u1ebb c\u00f3 c\u00e1i t\u00ean r\u1ea5t d\u00e0i s\u1ed1 ${i} \u0111\u1ec3 th\u1eed ch\u1ed7 c\u1eaft ch\u1eef` : `Th\u1ebb ${i}` })) : []),
        ];
  if (tagMode === "many") for (const [i, p] of store.entries()) if (p.kind === "post") p.tags = [...p.tags, 100 + (i % 60)];
  /** A whole post as the server answers it: `tag_names` follow `tags` (none when a tag is unknown here, e.g. `?tags=none`). */
  const full = (p: Post): Post => {
    const names = p.tags.map((id) => tags.find((x) => x.id === id)?.name);
    return { ...structuredClone(p), tag_names: names.every((n) => n !== undefined) ? names : [] } as Post;
  };
  /** `GET /posts/{id}` (shape `post_read`): the post and every version of its group, itself included, by language then id. */
  const read = (p: Post): PostRead => ({
    ...full(p),
    translations: store
      .filter((x) => x.translation_group === p.translation_group)
      .sort((a, b) => (a.lang < b.lang ? -1 : a.lang > b.lang ? 1 : a.id - b.id))
      .map((x) => ({ id: x.id, lang: x.lang, title: x.title, status: x.status, slug: x.slug })),
  });
  const tagsCall = async <T>(path: string, method: Method = "GET", body?: Body): Promise<Result<T>> => {
    await settle();
    const bad = down<T>();
    if (bad) return bad;
    const url = new URL(path, location.origin);
    if (url.pathname === "/api/v1/tags/top") {
      if (tagMode === "error") return fail("internal", 500);
      const used = tags
        .map((tg) => ({ ...tg, posts: store.filter((p) => p.kind === "post" && p.status === "published" && p.tags.includes(tg.id)).length, capped: false }))
        .filter((u) => u.posts > 0)
        .sort((a, b) => b.posts - a.posts || a.name.localeCompare(b.name) || a.id - b.id)
        .slice(0, 8);
      return { ok: true, value: { tags: used, more: tags.length > used.length } satisfies TagTop as T };
    }
    if (method === "POST") {
      // Like the server: any writer may add a tag; a slug in use is 409 on `slug`.
      const slug = typeof body?.["slug"] === "string" ? body["slug"] : "";
      const name = typeof body?.["name"] === "string" ? body["name"].trim() : "";
      if (!isSlug(slug, TAXON_SLUG)) return fail("input.invalid", 400, { field: "slug" });
      if (!name) return fail("input.invalid", 400, { field: "name" });
      if (tags.some((x) => x.slug === slug)) return fail("store.conflict", 409, { field: "slug" });
      const tg = { id: Math.max(0, ...tags.map((x) => x.id)) + 1, slug, name };
      tags.push(tg);
      return { ok: true, value: tg as T };
    }
    const one = /^\/api\/v1\/tags\/(\d+)$/.exec(url.pathname);
    if (one) {
      const tg = tags.find((x) => x.id === Number(one[1]));
      return tg ? { ok: true, value: tg as T } : fail("store.not_found", 404);
    }
    // By display name, a page at a time. The server orders by a stored Vietnamese collation
    // key (crates/model/src/sort_key.rs); the browser's "vi" collation with numeric runs is
    // close enough for a mock. The cursor here is just an offset.
    const from = Number(atob(url.searchParams.get("cursor") ?? "MA"));
    const limit = Number(url.searchParams.get("limit") ?? 20);
    const counted = tags.map((tg) => ({ ...tg, posts: store.filter((p) => p.kind === "post" && p.status !== "trashed" && p.tags.includes(tg.id)).length }));
    // `?sort=posts`: most used first, then by name (the screens' sort keys; the real API gains it with them).
    const byName = (a: Tag, b: Tag) => a.name.localeCompare(b.name, "vi", { numeric: true }) || a.id - b.id;
    const sorted = url.searchParams.get("sort") === "posts" ? counted.sort((a, b) => b.posts - a.posts || byName(a, b)) : counted.sort(byName);
    const page = sorted.slice(from, from + limit);
    return { ok: true, value: { tags: page, next_cursor: sorted.length > from + limit ? btoa(String(from + limit)) : null } as T };
  };
  let taxonomy: ReturnType<typeof import("./mock-taxonomy")["taxonomyMock"]> | undefined;
  /** `/api/v1/series`, by slug like the server; `?mock=empty` has none. The cursor is the last slug, base64. */
  const seriesCall = async <T>(path: string): Promise<Result<T>> => {
    await settle();
    const bad = down<T>();
    if (bad) return bad;
    const url = new URL(path, location.origin);
    const after = url.searchParams.get("cursor");
    const limit = Number(url.searchParams.get("limit") ?? 20);
    const all = (mode === "empty" ? [] : seriesFixtures).slice().sort((a, b) => (a.slug < b.slug ? -1 : 1));
    const rest = after === null ? all : all.filter((x) => x.slug > atob(after));
    const page = rest.slice(0, limit);
    const last = page[page.length - 1];
    return { ok: true, value: { series: page, next_cursor: rest.length > limit && last ? btoa(last.slug) : null } as T };
  };
  let webhooks: Promise<Awaited<typeof import("./mock-webhooks")>["webhooksMock"] extends (p: URLSearchParams) => infer R ? R : never> | undefined;
  // Its own chunk: the mock is part of the dev shell, which has a size budget too.
  let moderation: Promise<Awaited<typeof import("./mock-comments")>["commentsMock"] extends (p: URLSearchParams) => infer R ? R : never> | undefined;
  let stats: Promise<Awaited<typeof import("./mock-stats")>["statsMock"] extends (p: URLSearchParams) => infer R ? R : never> | undefined;
  const down = <T>(): Result<T> | undefined => {
    if (mode === "error") return fail("internal", 500);
    if (mode === "offline") return fail("network", 0);
    return undefined;
  };
  // The demo site (`?demo=1`): every write answers as the Worker's central check does.
  const refusal = <T>(): Result<T> | undefined => (params.get("demo") === "1" ? fail("demo.read_only", 403) : undefined);
  const settle = async () => {
    if (mode === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 150));
  };
  return {
    async me() {
      await settle();
      if (params.get("auth") === "out" && !sessionStorage.getItem(SIGNED_IN)) return fail("auth.unauthenticated", 401);
      if (mode === "error") return fail("internal", 500);
      if (mode === "offline") return fail("network", 0);
      const user: Me = { ...(me.user as Me), role };
      return { ok: true, value: user };
    },
    async posts(q) {
      await settle();
      const bad = down<PostPage>();
      if (bad) return bad;
      if (q.order !== undefined && q.order !== "updated") return fail("input.invalid", 400, { field: "order" });
      if (q.q !== undefined && (q.q.trim() === "" || q.q.trim().length > 100)) return fail("input.invalid", 400, { field: "q" });
      let offset = 0;
      if (q.cursor !== undefined) {
        offset = Number(atob(q.cursor));
        if (!Number.isInteger(offset) || offset < 0) return fail("input.invalid", 400, { field: "cursor" });
      }
      const limit = q.limit ?? PAGE;
      const passes = (p: Post) => (q.kind === undefined || p.kind === q.kind) && (q.status === undefined || p.status === q.status) && (q.lang === undefined || p.lang === q.lang) && (q.tag === undefined || p.tags.includes(q.tag)) && (q.series === undefined || p.series_id === q.series) && (q.q === undefined || matches(q.q, p));
      // As the server: one row per translation group, its version with the smallest id among those that pass and are not trashed, and one row for every trashed version.
      const row = (p: Post) => passes(p) && (p.status === "trashed" || !store.some((x) => x.translation_group === p.translation_group && x.id < p.id && x.status !== "trashed" && passes(x)));
      const all = mode === "empty" ? [] : store.filter(row);
      all.sort((a, b) => b.updated_at - a.updated_at || b.id - a.id);
      const page = all.slice(offset, offset + limit).map((p) => {
        const { tag_names: _t, word_goal: _g, markdown: _m, html: _h, media_ids: _i, warnings: _w, notices: _n, ...summary } = p;
        // As the server: every version of the post's group.
        const langs = store.filter((x) => x.translation_group === p.translation_group).sort((a, b) => (a.lang < b.lang ? -1 : a.lang > b.lang ? 1 : a.id - b.id)).map((x) => ({ id: x.id, lang: x.lang, status: x.status }));
        return { ...summary, langs };
      });
      const next = offset + limit < all.length ? btoa(String(offset + limit)) : null;
      // As the server: first page only, by kind and lang, whatever the status filter.
      let counts: PostPage["counts"] = null;
      if (q.cursor === undefined) {
        counts = { draft: 0, scheduled: 0, published: 0, trashed: 0, cap: COUNT_CAP };
        // Live statuses count groups, the trash versions.
        const seen = new Set<string>();
        if (mode !== "empty")
          for (const p of store)
            if ((q.kind === undefined || p.kind === q.kind) && (q.lang === undefined || p.lang === q.lang) && (p.status === "trashed" || !seen.has(`${p.status}:${p.translation_group}`))) {
              seen.add(`${p.status}:${p.translation_group}`);
              counts[p.status]++;
            }
        if (params.get("counts") === "cap") counts.published = COUNT_CAP;
      }
      return { ok: true, value: { posts: page, next_cursor: next, counts } };
    },
    async post(id) {
      await settle();
      if (mode === "offline") return fail("network", 0);
      const p = store.find((x) => x.id === id);
      return p ? { ok: true, value: read(p) } : fail("post.not_found", 404);
    },
    async logList(q) {
      // `?log=loading|error|offline|empty` forces a state on the log alone (`?mock=` also stops `me`, so the shell fails first).
      const state = params.get("log") ?? mode;
      if (state === "loading") await new Promise(() => undefined);
      await new Promise((r) => setTimeout(r, 150));
      if (state === "error") return fail("internal", 500);
      if (state === "offline") return fail("network", 0);
      if (role !== "owner") return fail("auth.forbidden", 403);
      if (q.kind !== undefined && !(LOG_KINDS as readonly string[]).includes(q.kind)) return fail("input.invalid", 400, { field: "kind" });
      if (q.q !== undefined && (q.q.length < 1 || q.q.length > 100)) return fail("input.invalid", 400, { field: "q" });
      const limit = q.limit ?? LOG_PAGE;
      if (!Number.isInteger(limit) || limit < 1 || limit > 100) return fail("input.invalid", 400, { field: "limit" });
      let offset = 0;
      if (q.cursor !== undefined) {
        try {
          offset = Number(atob(q.cursor));
        } catch {
          offset = -1;
        }
        if (!Number.isInteger(offset) || offset < 0) return fail("input.invalid", 400, { field: "cursor" });
      }
      const all = state === "empty" ? [] : logStore.filter((e) => logMatches(e, q)).map((e) => structuredClone(e));
      all.sort((a, b) => b.at - a.at || b.id - a.id);
      const next = offset + limit < all.length ? btoa(String(offset + limit)) : null;
      return { ok: true, value: { entries: all.slice(offset, offset + limit), next_cursor: next } };
    },
    async createPost(input: PostCreateInput) {
      await settle();
      if (params.get("create") === "slow") await new Promise(() => undefined);
      const bad = down<Post>() ?? refusal<Post>();
      if (bad) return bad;
      // As the server: without `lang` the post is in the site's main language (en here).
      const lang = input.lang ?? "en";
      if (store.some((p) => p.slug === input.slug && p.lang === lang)) return fail("store.conflict", 409, { field: "slug" });
      const origin = input.translation_of === undefined ? undefined : store.find((p) => p.id === input.translation_of);
      // One version per language in a group. `?tr=net` fails a translation's create like a dropped connection, `?tr=clash` like a held address.
      if (origin && store.some((p) => p.translation_group === origin.translation_group && p.lang === lang)) return fail("store.conflict", 409, { field: "lang", post_id: store.find((p) => p.translation_group === origin.translation_group && p.lang === lang)?.id ?? 0 });
      if (params.get("tr") === "net" && origin) return fail("network", 0);
      if (params.get("tr") === "clash" && origin) return fail("store.conflict", 409, { field: "slug", post_id: origin.id });
      const now = Date.now();
      const id = Math.max(0, ...store.map((p) => p.id)) + 1;
      const status = input.status ?? "draft";
      const words = wordsOf(input.markdown);
      const post: Post = {
        id,
        kind: input.kind ?? "post",
        translation_group: origin?.translation_group ?? id,
        lang,
        slug: input.slug,
        status,
        trashed_from: null,
        published_at: input.published_at ?? (status === "published" ? now : null),
        author_id: 1,
        title: input.title,
        excerpt: input.excerpt || autoExcerpt(input.markdown),
        excerpt_auto: !input.excerpt,
        word_count: words,
        reading_minutes: Math.max(1, Math.round(words / 200)),
        pinned: input.pinned ?? false,
        comments_enabled: input.comments_enabled ?? true,
        cover_media_id: input.cover_media_id ?? null,
        series_id: input.series_id ?? null,
        series_position: input.series_position ?? null,
        created_at: now,
        updated_at: now,
        version: 1,
        tags: input.tags ?? [],
        tag_names: [],
        word_goal: input.word_goal ?? null,
        markdown: input.markdown,
        html: "",
        media_ids: [],
        warnings: warningsOf(input.markdown),
        notices: [],
      };
      store.push(post);
      return { ok: true, value: full(post) };
    },
    async updatePost(id, input: PostUpdateInput) {
      await settle();
      const bad = down<Post>() ?? refusal<Post>();
      if (bad) return bad;
      const p = store.find((x) => x.id === id);
      if (!p) return fail("post.not_found", 404);
      if (conflictPending) {
        conflictPending = false;
        p.version += 1;
        p.updated_at = Date.now();
      }
      if (input.expected_version !== p.version) return fail("store.conflict", 409, { field: "expected_version", version: p.version });
      const { expected_version: _v, ...fields } = input;
      if (fields.status === "published" && p.status !== "published" && slugPending) {
        slugPending = false;
        return fail("store.conflict", 409, { field: "slug" });
      }
      if (fields.status === "scheduled" && (fields.published_at ?? 0) <= Date.now()) return fail("input.invalid", 400, { field: "published_at" });
      if (fields.status === "draft" && fields.published_at !== null && fields.published_at !== undefined) return fail("input.invalid", 400, { field: "published_at" });
      if (fields.slug !== undefined && store.some((x) => x.id !== id && x.slug === fields.slug && x.lang === (fields.lang ?? p.lang))) {
        return fail("store.conflict", 409, { field: "slug" });
      }
      if (fields.lang !== undefined && fields.lang !== p.lang && store.some((x) => x.id !== id && x.translation_group === p.translation_group && x.lang === fields.lang)) return fail("store.conflict", 409, { field: "lang", post_id: store.find((x) => x.id !== id && x.translation_group === p.translation_group && x.lang === fields.lang)?.id ?? 0 });
      for (const k of Object.keys(fields) as (keyof typeof fields)[]) if (fields[k] === undefined) delete fields[k];
      // Like the server: a save that changes only the goal keeps updated_at.
      const goalOnly = fields.word_goal !== undefined && (Object.keys(fields) as (keyof typeof fields)[]).every((k) => k === "word_goal" || JSON.stringify(fields[k]) === JSON.stringify(p[k]));
      Object.assign(p, fields);
      // Like the server: "" asks for the automatic excerpt, a written one stays until replaced.
      if (fields.excerpt !== undefined) p.excerpt_auto = fields.excerpt === "";
      if (p.excerpt_auto && (fields.excerpt !== undefined || fields.markdown !== undefined)) p.excerpt = autoExcerpt(p.markdown);
      if (fields.tags !== undefined) p.tags = [...new Set(fields.tags)].sort((a, b) => a - b);
      if (fields.markdown !== undefined) {
        p.word_count = wordsOf(p.markdown);
        p.reading_minutes = Math.max(1, Math.round(p.word_count / 200));
        p.warnings = warningsOf(p.markdown);
      }
      p.version += 1;
      if (!goalOnly) p.updated_at = Date.now();
      if (p.status === "published" && p.published_at === null) p.published_at = p.updated_at;
      return { ok: true, value: full(p) };
    },
    // The mock's site icons are always current, so Settings never draws or uploads any.
    async putBlob() {
      await settle();
      return down<undefined>() ?? { ok: true, value: undefined };
    },
    // The dev Worker's real renderer (crates/worker/src/contract.rs, test builds only).
    previewUrl: "/__preview",
    async call<T>(method: Method, path: string, body?: Body): Promise<Result<T>> {
      if (method !== "GET") {
        const no = refusal<T>();
        if (no) return no;
      }
      if (/^\/api\/v1\/(tags|series|redirects)/.test(path)) {
        taxonomy ??= (await import("./mock-taxonomy")).taxonomyMock(params, tags, store);
        const xm = await taxonomy<T>(method, path, body);
        if (xm) return xm;
      }
      if ((method === "GET" && path.startsWith("/api/v1/tags")) || (method === "POST" && path === "/api/v1/tags")) return tagsCall<T>(path, method, body);
      if (method === "GET" && path.startsWith("/api/v1/series")) return seriesCall<T>(path);
      if (method === "GET" && path === "/api/v1/site/icons") {
        const sizes = [180, 192, 512].map((size) => ({ size, fresh: true, src: "/icon.svg", plate: null }));
        return { ok: true, value: { hash: "0".repeat(64), sizes } as T };
      }
      if (path.split("?")[0] === "/api/v1/timezones") {
        // `?resolve=` names the canonical zone of an alias, as the Worker does.
        const asked = new URLSearchParams(path.split("?")[1] ?? "").get("resolve") ?? "";
        const resolved = ZONES.includes(asked) ? asked : (ZONE_ALIASES[asked] ?? null);
        return { ok: true, value: { timezones: ZONES, resolved } as T };
      }
      const sm = /^\/api\/v1\/settings(?:\/([a-z0-9_-]+))?$/.exec(path);
      if (sm) return settingsCall<T>(params, method, sm[1], body);
      if (method === "GET" && path === "/api/v1/media/usage") return usageCall<T>(params);
      if (method === "GET" && path.startsWith("/api/v1/media/clean/status")) {
        const n = params.get("clean");
        if (n === "error") return fail("internal", 500);
        const left = n === null ? 3 : Number(n) || 0;
        return { ok: true, value: { left, objects_left: left * 4, rows_per_batch: null, trash_queued: 0, files_kept: 0 } as T };
      }
      const pm = await people<T>(method, path, body);
      if (pm) return pm;
      if (path.startsWith("/api/v1/webhooks")) {
        webhooks ??= import("./mock-webhooks").then((m) => m.webhooksMock(params));
        const wm = await (await webhooks)<T>(method, path, body);
        if (wm) return wm;
      }
      if (path.startsWith("/api/v1/stats")) {
        stats ??= import("./mock-stats").then((m) => m.statsMock(params));
        const sm = await (await stats)<T>(method, path, body);
        if (sm) return sm;
      }
      if (path.startsWith("/api/v1/comments/")) {
        moderation ??= import("./mock-comments").then((m) => m.commentsMock(params));
        const cm = await (await moderation)<T>(method, path, body);
        if (cm) return cm;
      }
      const om = await optionsCall<T>(params, method, path, body);
      if (om) return om;
      // The main menu's reads (Appearance): one post by id, and the published pages.
      const one = /^\/api\/v1\/posts\/(\d+)$/.exec(path);
      if (method === "GET" && (one || path.startsWith("/api/v1/posts?"))) {
        await settle();
        const bad = down<T>();
        if (bad) return bad;
        if (one) {
          const p = store.find((x) => x.id === Number(one[1]));
          return p ? { ok: true, value: read(p) as T } : fail("post.not_found", 404);
        }
        const q = new URLSearchParams(path.split("?")[1]);
        const rows = store.filter((x) => (!q.get("kind") || x.kind === q.get("kind")) && (!q.get("status") || x.status === q.get("status")));
        return { ok: true, value: { posts: rows.map((x) => ({ id: x.id, title: x.title, status: x.status, kind: x.kind })), next_cursor: null } as T };
      }
      const m = /^\/api\/v1\/posts\/(\d+)\/(trash|restore)$/.exec(path);
      if (method !== "POST" || !m) return auth<T>(params, method, path, body);
      await settle();
      const bad = down<T>();
      if (bad) return bad;
      const p = store.find((x) => x.id === Number(m[1]));
      if (!p) return fail("post.not_found", 404);
      if (m[2] === "trash") {
        p.trashed_from = p.status === "trashed" ? p.trashed_from : p.status;
        p.status = "trashed";
      } else p.status = p.trashed_from ?? "draft";
      p.version += 1;
      p.updated_at = Date.now();
      return { ok: true, value: full(p) as T };
    },
    // The library lives in memory like the posts; `usage` is kept beside each item and sent only with one.
    async media(q) {
      await settle();
      // `?media=error`: the library fails while the rest of the admin works.
      if (params.get("media") === "error") return fail("internal", 500);
      const bad = down<MediaPage>();
      if (bad) return bad;
      // Keyset like the server: newest first, the cursor is the last item's "created_at.id".
      let before: [number, number] | undefined;
      if (q.cursor !== undefined) {
        const [at, id] = atob(q.cursor).split(".").map(Number);
        if (!Number.isInteger(at) || !Number.isInteger(id)) return fail("input.invalid", 400, { field: "cursor" });
        before = [at as number, id as number];
      }
      const limit = q.limit ?? PAGE;
      const all = (mode === "empty" ? [] : library)
        .filter((m) => (!q.missing_alt || m.alt === "") && (!q.unused || !m.usage?.length) && (q.kind === undefined || q.kind.split(",").includes(m.kind)))
        .sort((a, b) => b.created_at - a.created_at || b.id - a.id)
        .filter((m) => !before || m.created_at < before[0] || (m.created_at === before[0] && m.id < before[1]));
      const page = all.slice(0, limit);
      const last = page[page.length - 1];
      const media = page.map(({ usage: _u, ...m }) => m);
      return { ok: true, value: { media, next_cursor: all.length > limit && last ? btoa(`${last.created_at}.${last.id}`) : null } };
    },
    async mediaItem(id) {
      await settle();
      const bad = down<MediaItem>();
      if (bad) return bad;
      const m = library.find((x) => x.id === id);
      return m ? { ok: true, value: structuredClone(m) } : fail("store.not_found", 404);
    },
    async setMediaAlt(id, alt) {
      await settle();
      const bad = down<MediaItem>();
      if (bad) return bad;
      const m = library.find((x) => x.id === id);
      if (!m) return fail("store.not_found", 404);
      m.alt = alt;
      return { ok: true, value: structuredClone(m) };
    },
    async deleteMedia(id) {
      await settle();
      const bad = down<undefined>();
      if (bad) return bad;
      const m = library.find((x) => x.id === id);
      if (!m) return fail("store.not_found", 404);
      if (m.uploaded_by !== me.user.id && role !== "owner") return fail("auth.forbidden", 403);
      if (m.usage?.length) return fail("store.conflict", 409, { posts: [...m.usage] });
      library.splice(library.indexOf(m), 1);
      return { ok: true, value: undefined };
    },
    // Sends nothing: progress over a second or two, then the picture from this browser.
    async upload(file, progress, signal) {
      if (mode === "offline") return fail("network", 0);
      const steps = 12;
      for (let i = 1; i <= steps; i++) {
        await new Promise((r) => {
          const id = setTimeout(r, up === "slow" ? 1700 : 120);
          signal?.addEventListener("abort", () => (clearTimeout(id), r(undefined)), { once: true });
        });
        if (signal?.aborted) return fail("cancelled", 0);
        if (up === "fail" && i > steps / 2) return fail("internal", 500);
        if (up === "quota" && i > 2) return fail("media.daily_quota", 429, { limit_bytes: 2 * 2 ** 30, left_bytes: Math.round(0.1 * 2 ** 30), resets_at: nextResetAt(Date.now()) });
        progress(i / steps);
      }
      const url = URL.createObjectURL(file);
      const size = await new Promise<[number, number]>((resolve) => {
        const img = new Image();
        img.onload = () => resolve([img.naturalWidth, img.naturalHeight]);
        img.onerror = () => resolve([0, 0]);
        img.src = url;
      });
      if (up === "refuse") return fail("input.invalid", 400, { field: "sha256" });
      // `?upload=dup`: the caller's own first picture answers, as the server does for a known hash.
      const known = up === "dup" ? library[0] : undefined;
      if (known) return { ok: true, value: { id: known.id, url: known.src, width: known.width, height: known.height, item: known, existing: true } };
      const mime = mimeOf(file) ?? file.type;
      const kind = MEDIA_TYPES.find((x) => x.mime === mime)?.kind ?? "picture";
      const px = kind === "picture" ? size : null;
      const item: MediaItem = { id: ++mediaId, src: url, mime, bytes: file.size, kind, width: px?.[0] ?? null, height: px?.[1] ?? null, alt: "", variants: [], uploaded_by: me.user.id, created_at: Date.now() };
      library.unshift(item);
      return { ok: true, value: { id: item.id, url, width: item.width, height: item.height, item, existing: false } };
    },
    // Sends nothing: a part at a time, then the file as a file (a picture over 20 MB is one). `?upload=half` stops at 40% until cancelled.
    async uploadParts(file, o) {
      if (mode === "offline") return fail("network", 0);
      const steps = 10;
      for (let i = 1; i <= steps; i++) {
        await new Promise((r) => {
          const id = setTimeout(r, up === "slow" ? 1700 : 300);
          o.signal?.addEventListener("abort", () => (clearTimeout(id), r(undefined)), { once: true });
        });
        if (o.signal?.aborted) return fail("cancelled", 0);
        if (up === "fail" && i > steps / 2) return fail("internal", 500);
        o.progress(i / steps);
        if (up === "half" && i === 4) await new Promise((r) => o.signal?.addEventListener("abort", () => r(undefined), { once: true }));
      }
      const mime = mimeOf(file) ?? file.type;
      const known = MEDIA_TYPES.find((x) => x.mime === mime);
      // As the server stores it: a picture this big is a file with no sizes.
      const stored = known?.kind === "picture" ? "application/octet-stream" : mime;
      const item: MediaItem = { id: ++mediaId, src: `/media/${mediaId}/${encodeURIComponent(file.name)}`, mime: stored, bytes: file.size, kind: known?.kind === "picture" ? "file" : (known?.kind ?? "file"), width: null, height: null, alt: "", variants: [], uploaded_by: me.user.id, created_at: Date.now() };
      library.unshift(item);
      return { ok: true, value: { id: item.id, url: item.src, width: null, height: null, item, existing: false } };
    },
    async addVariant(id, v, signal) {
      await new Promise((r) => setTimeout(r, 150));
      if (signal?.aborted) return fail("cancelled", 0);
      if (sizes === "store") return fail("internal", 500);
      const m = library.find((x) => x.id === id);
      if (!m) return fail("store.not_found", 404);
      m.variants = [...(m.variants ?? []).filter((x) => !(x.mime === v.mime && x.width === v.width)), { mime: v.mime, width: v.width }];
      return { ok: true, value: structuredClone(m) };
    },
    async original(id, signal) {
      if (signal?.aborted) return fail("cancelled", 0);
      const m = library.find((x) => x.id === id);
      if (!m) return fail("store.not_found", 404);
      if (m.uploaded_by !== me.user.id && role !== "owner") return fail("auth.forbidden", 403);
      // The mock's encoder needs no real picture.
      return { ok: true, value: new Blob([], { type: m.mime }) };
    },
    // `?sizes=slow` makes sizes for 20 s, `none` finds no encoder, `part` makes WebP only, `store` fails every size's POST.
    encoder: async () => encoder,
  };
}
