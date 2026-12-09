/** Settings > General: the values, validators, plan and usage helpers and the wording of a failed save. */

import { type Api, type ApiError, waitSecs } from "./api/client";
import { type UploadUsage } from "./api/model.gen";
import { h } from "./dom";
import { lang, langs, t } from "./i18n";
import { editHref } from "./router";
import { failed, limitText } from "./ui";

export const KEYS = ["site_title", "site_description", "site_footer", "site_icon", "site_image", "site_lang", "site_languages", "multilang", "site_per_page", "site_timezone", "site_comments", "anonymity", "upload_daily_bytes", "media_file_max_bytes", "cloudflare_plan"] as const;
export type Key = (typeof KEYS)[number];
export type Values = Record<Key, string>;

/** What the Worker reads when `site_lang` is absent. */
export const DEFAULT_LANG = "en";
export const MAX_PER_PAGE = 50;
export const OFF = "off";
export const BY_LANG = "by_lang";
export const GIB = 2 ** 30;
/** The API takes 0 to 2^40 bytes: 1024 GiB. */
export const MAX_GIB = 1024;
export const MIB = 2 ** 20;
/** The largest file the API takes as a setting: 20 MB (the single upload) to 5 GB, in MB. */
export const FILE_MIN_MB = 20;
export const FILE_MAX_MB = 5120;

/** The form's text for each key, from the stored JSON values; absent keys read as empty. */
export function toText(stored: Record<string, unknown>): Values {
  const str = (k: string): string => (typeof stored[k] === "string" ? (stored[k] as string) : "");
  const per = stored["site_per_page"];
  return {
    site_title: str("site_title"),
    site_description: str("site_description"),
    site_footer: str("site_footer"),
    site_icon: str("site_icon"),
    site_image: str("site_image"),
    site_lang: str("site_lang") || DEFAULT_LANG,
    site_languages: [...new Set(Array.isArray(stored["site_languages"]) ? stored["site_languages"].filter((c): c is string => typeof c === "string") : [])].sort().join(","),
    // No row reads as off, as the Worker does.
    multilang: stored["multilang"] === "by_lang" ? BY_LANG : OFF,
    site_per_page: typeof per === "number" || typeof per === "string" ? String(per) : "",
    // No row: UTC for readers, and each browser's own zone in this admin.
    site_timezone: str("site_timezone"),
    // On unless stored as `false`, as the Worker reads it.
    site_comments: stored["site_comments"] === false ? "false" : "true",
    // Off unless stored as `true`; only the owner's switch writes it.
    anonymity: stored["anonymity"] === true ? "true" : "false",
    upload_daily_bytes: capText(stored["upload_daily_bytes"]),
    media_file_max_bytes: fileMaxText(stored["media_file_max_bytes"]),
    // No row is the free plan, as the Worker reads it.
    cloudflare_plan: stored["cloudflare_plan"] === "paid" ? "paid" : "free",
  };
}

/** What each plan allows, from the Worker's own table (`plumblog_model::plan`), sent beside the settings. */
export type PlanLimits = { d1_daily_rows: number; write_daily_rows: number; upload_daily_bytes: number; write_per_minute: number; search_per_minute: number; prerender_posts: number };
export type Plans = { free: PlanLimits; paid: PlanLimits };
/** The plan block's inputs: what Cloudflare said (absent: nobody could tell) and the table (absent: an older Worker). */
export type PlanInfo = { detected: "free" | "paid" | undefined; plans: Plans | undefined };
export const FREE_LIMITS_URL = "https://developers.cloudflare.com/workers/platform/limits/";
export const PRICING_URL = "https://developers.cloudflare.com/workers/platform/pricing/";

/**
 * The stored cap as the field shows it, in GB. A value the Worker ignores for the default (not
 * whole bytes from 0 to 2^40) reads as empty, as absent does. One decimal from 0.1 GB; below
 * that two significant digits, so a small cap never reads as 0 (uploads off).
 */
export function capText(b: unknown): string {
  if (typeof b !== "number" || !Number.isInteger(b) || b < 0 || b > MAX_GIB * GIB) return "";
  const v = b / GIB;
  return String(v === 0 || v >= 0.1 ? Math.round(v * 10) / 10 : Number(v.toPrecision(2)));
}

/** The stored largest file as the field shows it, in MB; a value the Worker ignores for the default reads as empty. */
export function fileMaxText(b: unknown): string {
  if (typeof b !== "number" || !Number.isInteger(b) || b < FILE_MIN_MB * MIB || b > FILE_MAX_MB * MIB) return "";
  return String(Math.round(b / MIB));
}

/** Empty (the default applies), or a whole number of MB the Worker takes. */
export const fileMaxOk = (v: string): boolean => {
  const s = v.trim();
  return s === "" || (/^\d+$/.test(s) && Number(s) >= FILE_MIN_MB && Number(s) <= FILE_MAX_MB);
};

export const same = (a: string, b: string): boolean => a.trim() === b.trim();

/** An empty number is valid (the default applies); anything else must be a whole 1 to 50. */
export const perPageOk = (v: string): boolean => {
  const s = v.trim();
  if (s === "") return true;
  const n = Number(s);
  return /^\d+$/.test(s) && n >= 1 && n <= MAX_PER_PAGE;
};

export type ImageParts = typeof import("./settings-image");

/** Empty (the default applies), or GiB with at most one decimal, 0 to 1024. */
export const gibOk = (v: string): boolean => {
  const s = v.trim();
  return s === "" || (/^\d+(\.\d)?$/.test(s) && Number(s) <= MAX_GIB);
};

/** Today's use of the upload cap; null when it could not be read (the field still works). */
export async function loadUsage(api: Api): Promise<UploadUsage | null> {
  const r = await api.call<UploadUsage>("GET", "/api/v1/media/usage");
  if (!r.ok) console.warn(`admin settings: upload usage unavailable: ${r.error.code} (${r.error.status})`);
  return r.ok ? r.value : null;
}

/** The one plain message for a failed write. */
export function explain(e: ApiError, image = false, key?: Key, turningOff = false): string {
  switch (e.code) {
    case "network":
      return t("admin.settings.err_network");
    case "auth.forbidden":
      return t("admin.settings.err_forbidden");
    case "input.invalid":
      if (key === "cloudflare_plan") return t("admin.settings.err_plan");
      return e.field === "value" && image ? t("admin.settings.err_image") : t("admin.settings.err_invalid");
    case "api.rate_limited":
      return t("admin.settings.err_rate_limited", { secs: String(waitSecs(e.retry_after)) });
    case "settings.anonymity_on":
      return t("admin.settings.err_anonymity_on");
    case "settings.multilang_invalid":
      return t("admin.settings.err_multilang_invalid");
    case "settings.multilang_slug_clash":
      return key === "site_lang" ? t("admin.settings.err_lang_slug_clash") : t("admin.settings.err_multilang_slug_clash");
    case "settings.languages_over_d1":
    case "settings.languages_over_budget":
      return languagesText(e, key === "multilang" && turningOff);
    case "settings.languages_over_save":
      // A flip has no smaller step to suggest; its numbers are in the system log.
      if (key === "multilang" && turningOff) return t("admin.settings.err_multilang_off_over_save");
      if (key === "multilang") return t("admin.settings.err_multilang_over_save");
      return t("admin.settings.err_languages_over_save", {
        reads: (e.estimated_reads ?? 0).toLocaleString(lang()),
        rows: (e.estimated_rows ?? 0).toLocaleString(lang()),
        limit_reads: (e.limit_reads ?? 2_000_000).toLocaleString(lang()),
        limit_rows: (e.limit_rows ?? 40_000).toLocaleString(lang()),
      });
    default:
      return limitText(e) ?? t("admin.settings.err_other", { code: e.code });
  }
}

/**
 * One pair of posts that would share an address: "<title> and <title> share /<slug>", each title a link
 * to its edit page, with its language after it when the two differ. Posts the server did not describe read "Post #id".
 */
export function clashLine(a: number, b: number, known: NonNullable<ApiError["clash_posts"]>): (HTMLElement | string)[] {
  const pa = known.find((p) => p.id === a);
  const pb = known.find((p) => p.id === b);
  const one = (id: number, p: typeof pa, tag: boolean): (HTMLElement | string)[] => [
    h("a", { href: editHref(id) }, p?.title || t("admin.settings.clash_post", { id: String(id) })),
    ...(tag && p?.lang ? [` ${t("admin.settings.clash_lang", { lang: langName(p.lang) })}`] : []),
  ];
  const tag = pa !== undefined && pb !== undefined && pa.lang !== pb.lang;
  if (!pa || !pb) return [...one(a, pa, false), ` ${t("admin.settings.clash_and")} `, ...one(b, pb, false)];
  // The template's own order of {a} and {b} and the words around them, per language.
  return t("admin.settings.clash_pair", { a: "{a}", b: "{b}", slug: pa.slug })
    .split(/(\{a\}|\{b\})/)
    .flatMap((part) => (part === "{a}" ? one(a, pa, tag) : part === "{b}" ? one(b, pb, tag) : [part]));
}

/** A refused change of site languages, with its numbers; without `resets_at` the change needs more than a whole free day. */
export function languagesText(e: ApiError, off = false): string {
  const n = (v: number | undefined): string => (v ?? 0).toLocaleString(lang());
  const args = { rows: n(e.estimated_rows), limit: n(e.limit_rows), left: n(e.left_rows) };
  // Turning the switch off says "Still on: nothing changed" in the switch's own words.
  if (e.resets_at === undefined) {
    if (off) return t("admin.settings.err_multilang_off_over_d1_never", args);
    return t("admin.settings.err_languages_over_d1_never", args);
  }
  const time = new Date(e.resets_at).toLocaleTimeString(lang(), { hour: "numeric", minute: "2-digit" });
  if (e.code === "settings.languages_over_d1") {
    if (off) return t("admin.settings.err_multilang_off_over_d1", { ...args, time });
    return t("admin.settings.err_languages_over_d1", { ...args, time });
  }
  if (off) return t("admin.settings.err_multilang_off_over_budget", { ...args, time });
  return t("admin.settings.err_languages_over_budget", { ...args, time });
}

/** Text where `...` marks code, as the locale files write it for the terminal too: the marked parts become <code>. */
export function rich(text: string): (HTMLElement | string)[] {
  return text.split("`").map((p, i) => (i % 2 ? h("code", {}, p) : p)).filter((p) => p !== "");
}

/** Under the plan, with anonymity on. Paid: what paying tells Cloudflare. Free: the server reads every picture, within its CPU limit. */
export const anonPlanNote = (paid: boolean): HTMLElement =>
  h("p", { class: "hint", id: paid ? "set-plan-anon" : "set-plan-anon-free" }, paid ? t("admin.settings.plan_anon") : t("admin.settings.plan_anon_free"));

/** A language in its own name: the admin's text for its own, else the browser's (a stored language the admin has no text for), else the code. */
export function langName(code: string): string {
  // i18n: admin.lang.en admin.lang.es admin.lang.ja admin.lang.ko admin.lang.vi admin.lang.zh-hans admin.lang.zh-hant
  if ((langs() as readonly string[]).includes(code)) return t(`admin.lang.${code}`);
  try {
    const own = new Intl.DisplayNames([code], { type: "language" }).of(code);
    return own ? own.charAt(0).toLocaleUpperCase(code) + own.slice(1) : code;
  } catch {
    // A tag the browser cannot name (not a language code): shown as stored.
    return code;
  }
}
