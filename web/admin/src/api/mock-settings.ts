//! The mock's settings, passkeys, time zones, plan numbers and theme/plugin option routes.

import settingsFixture from "../../fixtures/settings.json";
import { menuRefused, seedMenu } from "./mock-menu";
import { type ApiError, type JsonBody, type Method, type Result, fail } from "./client";
import { type PluginInfo, type ThemeInfo } from "./model.gen";
import { mockServer } from "./mock-server";

type Body = JsonBody | undefined;

interface Key {
  id: number;
  name: string;
  created_at: number;
  last_used_at: number | null;
}
/** The mock's passkeys; reset by a page load, like the rest of the mock. */
let keys: Key[] | undefined;
export const setKeys = (list: Key[]): void => {
  keys = list;
};
export const keyList = (params: URLSearchParams): Key[] => {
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

/** A few of the Worker's zones, as `GET /api/v1/timezones` lists them (the real list is generated, about 400; CST6CDT is in it, and Safari cannot format it, so tools/webkit-smoke.mjs needs it here). */
export const ZONES = ["Africa/Cairo", "America/Chicago", "CST6CDT", "America/Los_Angeles", "America/New_York", "America/Sao_Paulo", "Asia/Bangkok", "Asia/Ho_Chi_Minh", "Asia/Kolkata", "Asia/Tokyo", "Australia/Sydney", "Europe/London", "Europe/Paris", "Pacific/Auckland", "UTC"];

export const ZONE_ALIASES: Record<string, string> = { "Asia/Saigon": "Asia/Ho_Chi_Minh", "Asia/Calcutta": "Asia/Kolkata", "US/Pacific": "America/Los_Angeles" };

/** The numbers the Worker sends beside the settings (`plumblog_model::plan::plans_json`). */
const PLANS = {
  free: { d1_daily_rows: 100_000, write_daily_rows: 25_000, upload_daily_bytes: 2 * 2 ** 30, write_per_minute: 300, search_per_minute: 30, prerender_posts: 3 },
  paid: { d1_daily_rows: 1_600_000, write_daily_rows: 400_000, upload_daily_bytes: 20 * 2 ** 30, write_per_minute: 600, search_per_minute: 60, prerender_posts: 12 },
};
let planSeen = false;
/** The mock's settings; reset by a page load, like the rest of the mock. */
export let settings: Record<string, unknown> | undefined;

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

export async function settingsCall<T>(params: URLSearchParams, method: Method, key: string | undefined, body: Body): Promise<Result<T>> {
  const mode = params.get("mock");
  if (mode === "loading") await new Promise(() => undefined);
  await new Promise((r) => setTimeout(r, 250));
  if (mode === "error") return fail("internal", 500);
  if (mode === "offline") return fail("network", 0);
  settings ??= mode === "empty" ? {} : structuredClone(settingsFixture);
  // The main menu (Appearance): `?menu=empty` none, `gone` one id with no tag, `full` six, `long` six with very long names (with `?tags=many`), else three (a new page load resets it).
  if (mode !== "empty") seedMenu(settings, params);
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
    // On needs the password or a passkey, as the server asks; `anon_wrong` refuses it.
    if (key === "anonymity" && body["value"] === true) {
      if (!body["current_password"] && !body["reauth_credential_id"]) return fail("auth.reauth_required", 403);
      if (params.get("settings") === "anon_wrong") return fail("auth.invalid_credentials", 401);
    }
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
    // The Worker's rule: distinct positive tag ids, at most six.
    if (key === "site_menu_tags") {
      const v = body["value"];
      if (!Array.isArray(v) || v.length > 6 || new Set(v).size !== v.length || !v.every((x) => typeof x === "number" && Number.isInteger(x) && x > 0)) return fail("input.invalid", 400, { field: "value" });
      if (params.get("menu") === "fail") return fail("internal", 500);
    }
    const refused = key === "site_menu" || key === "site_footer_menu" ? menuRefused<T>(body, params) : undefined;
    if (refused) return refused;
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
export async function optionsCall<T>(params: URLSearchParams, method: Method, path: string, body: Body): Promise<Result<T> | undefined> {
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
  const part = params.get("server");
  let state = optionStates.get(params);
  if (!state) {
    state = {
      values: {
        "themes/spring": mode === "empty" ? {} : structuredClone(themeFixtures.stored),
        ...Object.fromEntries(Object.entries(pluginFixtures.stored).map(([n, v]) => [`plugins/${n}`, mode === "empty" ? {} : structuredClone(v)])),
      },
      plugins: mode === "empty" ? [] : [...structuredClone(pluginFixtures.plugins).map((x) => ({ ...x, server: null })), ...(part ? [{ ...structuredClone(pluginFixtures.uploaded), server: mockServer(part) }] : [])].map((x) => ({ ...x, ...(flag === "removed" ? { available: false } : {}) })),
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
    if (part === "fail" && p.server) return fail("update.cloudflare_error", 502);
    // Cast until the model has the code (it comes with the jobs deploy).
    if (part === "partial" && p.server) return fail("update.partial" as ApiError["code"], 502);
    if (part === "token" && p.server && !body?.["token"]) return fail("update.token_missing", 409);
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
      // Spring's options in es too, so a Spanish shot shows its longer labels (plugins have en and vi only).
      const d = structuredClone(themeFixtures.declarations[lang?.startsWith("es") ? "es" : l]);
      return done(flag === "bare" ? { ...d, groups: [], options: [] } : d);
    }
    const all = pluginFixtures.declarations as Record<string, Record<string, unknown>>;
    // An uploaded plugin with nothing to set (the mailer) declares no options.
    return done(all[name ?? ""]?.[l] ?? { name, version: "1.1.0", lang: l, groups: [], options: [] });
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
