/**
 * The Settings screen: a list of sections on the left (a strip of tabs on phones) and the
 * current section on the right. Its own lazy chunk, loaded by screens.ts on first use.
 * Adding a section: one line in `ENTRIES` (and a renderer in `SECTIONS` when this file draws it).
 */

import { type Api, type ApiError, waitSecs } from "./api/client";
import { type MediaCleanStatus, PERMISSION_ROLES, type Permission, type Role, type UploadUsage } from "./api/model.gen";
import { h } from "./dom";
import { lang, langs, loadArea, t } from "./i18n";
import { HREF, editHref } from "./router";
import { getOnce } from "./early";
import { helpPair, labelRow, type Help } from "./help";
import { resetPhrase, unitText } from "./units";
import { browserZone, setSiteZone, zoneCity, zoneNice } from "./zone-clock";
import { chunkFailed, closePop, failed, limitText, loadingRows, openPop, secHeader } from "./ui";

interface Entry {
  key: string;
  href: string;
  label: () => string;
  permission: Permission;
}

/** The section list. Entries drawn by other screens (they only link there) belong here too. */
const ENTRIES: readonly Entry[] = [
  { key: "general", href: HREF.settings, label: () => t("admin.settings.general"), permission: "settings.manage" },
  { key: "users", href: "/admin/settings/users", label: () => t("admin.settings.users"), permission: "user.manage" },
  { key: "appearance", href: "/admin/settings/appearance", label: () => t("admin.settings.appearance"), permission: "theme.manage" },
  { key: "plugins", href: "/admin/settings/plugins", label: () => t("admin.settings.plugins"), permission: "plugin.manage" },
  { key: "webhooks", href: "/admin/settings/webhooks", label: () => t("admin.webhooks.title"), permission: "settings.manage" },
  { key: "redirects", href: "/admin/settings/redirects", label: () => t("admin.redirects.title"), permission: "settings.manage" },
  { key: "update", href: "/admin/settings/update", label: () => t("admin.update.title"), permission: "settings.manage" },
  { key: "log", href: HREF.syslog, label: () => t("admin.syslog.title"), permission: "syslog.view" },
];

export interface SettingsOptions {
  role: Role;
  /** The signed-in user, marked "you" in People. */
  userId: number;
  /** Read at each use: a page that goes offline keeps its values but cannot save. */
  offline: () => boolean;
  /** The section id from the route; General when absent. */
  section?: string | undefined;
  /** The page header, where a section puts its main create action (People, Webhooks). */
  head: HTMLElement;
}

/** The section list for `role`, `active` marked current. Exported so a section drawn by another screen shows the same list. */
export function settingsNav(role: Role, active: string): HTMLElement {
  const nav = h(
    "nav",
    { class: "subnav", "aria-label": t("admin.settings.sections") },
    ...ENTRIES.filter((e) => PERMISSION_ROLES[e.permission].includes(role)).map((e) =>
      h("a", { href: e.href, "aria-current": e.key === active ? "page" : null }, h("span", {}, e.label())),
    ),
  );
  // On phones the list is a scrolling strip: bring the open section's tab into view before the first
  // paint (instant, nearest), so a section at the end, like Redirects, never opens with its tab off-screen.
  requestAnimationFrame(() => nav.querySelector<HTMLElement>("[aria-current=page]")?.scrollIntoView({ block: "nearest", inline: "nearest" }));
  return nav;
}

export function mountSettings(box: HTMLElement, api: Api, o: SettingsOptions): void {
  const active = o.section ?? "general";
  const nav = settingsNav(o.role, active);
  const content = h("div", { class: "settings-main" });
  box.replaceChildren(h("div", { class: "settings" }, nav, content));
  if (active === "general") general(content, api, o.offline, o.role);
  else if (active === "users") usersSection(content, api, o);
  else if (active === "webhooks") webhooksSection(content, api, o);
  else if (active === "redirects") redirectsSection(content, api, o);
  else if (active === "update") updateSection(content, api, o);
  else if (active === "appearance" || active === "plugins") options(content, api, o.offline, active, o.role);
}

/** People is its own chunk: the General form never carries it. */
function usersSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./users"), loadArea("users")]).then(
      ([m]) => m.mountUsers(content, api, { me: o.userId, offline: o.offline, head: o.head }),
      // A chunk that failed to load (offline, new deploy): say so instead of a blank screen.
      (e: unknown) => content.replaceChildren(chunkFailed("people", e, load, o.offline)),
    );
  };
  load();
}

/** Webhooks is its own chunk too. */
function webhooksSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./webhooks/index"), loadArea("webhooks")]).then(
      ([m]) => m.mountWebhooks(content, api, { offline: o.offline, head: o.head }),
      (e: unknown) => content.replaceChildren(chunkFailed("webhooks", e, load, o.offline)),
    );
  };
  load();
}

/** Update: a chunk of its own too (the one-click self-update). */
function updateSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./update/index"), loadArea("update")]).then(
      ([m]) => m.mountUpdate(content, api, { offline: o.offline }),
      (e: unknown) => content.replaceChildren(chunkFailed("update", e, load, o.offline)),
    );
  };
  load();
}

/** Redirects: a chunk of its own as well. */
function redirectsSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    // The heading and intro are the page's largest paint: draw them now, not once the chunk is in.
    content.replaceChildren(secHeader(t("admin.redirects.title"), t("admin.redirects.intro")), loadingRows(3));
    Promise.all([import("./redirects/index"), loadArea("redirects")]).then(
      ([m]) => m.mountRedirects(content, api, { offline: o.offline }),
      (e: unknown) => content.replaceChildren(chunkFailed("redirects", e, load, o.offline)),
    );
  };
  load();
}

/** Appearance and Plugins draw forms from declarations: a chunk of their own, loaded when asked for. */
function options(content: HTMLElement, api: Api, offline: () => boolean, which: "appearance" | "plugins", role: Role): void {
  const load = (): void => {
    // The heading and intro are the page's largest paint: draw them now, not once the chunk is in.
    const top = which === "appearance" ? secHeader(t("admin.settings.appearance"), t("admin.options.appearance_hint")) : secHeader(t("admin.settings.plugins"), t("admin.options.plugins_hint"));
    content.replaceChildren(top, loadingRows(3));
    const mount =
      which === "appearance"
        ? Promise.all([import("./options/index"), loadArea("options")]).then(([m]) => m.mountAppearance(content, api, offline, (status) => icons(api, status)))
        : Promise.all([import("./options/plugins"), loadArea("options")]).then(([m]) => m.mountPlugins(content, api, offline, PERMISSION_ROLES["plugin.manage"].includes(role)));
    mount.catch((e: unknown) => content.replaceChildren(chunkFailed("options", e, load, offline)));
  };
  load();
}

/**
 * Draws the PNG home screen icons of the owner's `site_icon` again when stale (it sits on the
 * theme's background), quietly: only a failure shows, in `status`, the form's status line.
 */
function icons(api: Api, status: HTMLElement, beside?: (msg: string | undefined) => void): void {
  // Its own lazy chunk: it runs after the form is drawn, so it stays off the settings chunk that
  // the page's first paint waits for (one TCP window).
  void import("./settings-icons").then(
    (m) =>
      m.syncIcons(api).then((why) => {
        if (!status.isConnected) return;
        const msg = why === undefined ? undefined : "cross" in why ? t("admin.settings.icons_cross_origin") : ((why.err && limitText(why.err)) ?? t("admin.settings.icons_failed", { code: why.code }));
        // The Save line can sit below the fold on a phone, and the icon field is the likely cause;
        // a later success clears what an earlier failure put there.
        beside?.(msg);
        if (msg === undefined) return;
        status.className = "err";
        status.textContent = msg;
      }),
    // The next visit to Settings tries again; nothing on the page depends on it.
    (e: unknown) => console.error("admin settings: the icon code failed to load", e),
  );
}

// --- General ---

const KEYS = ["site_title", "site_description", "site_footer", "site_icon", "site_image", "site_lang", "site_languages", "multilang", "site_per_page", "site_timezone", "site_comments", "anonymity", "upload_daily_bytes", "media_file_max_bytes", "cloudflare_plan"] as const;
type Key = (typeof KEYS)[number];
type Values = Record<Key, string>;

/** What the Worker reads when `site_lang` is absent. */
const DEFAULT_LANG = "en";
const MAX_PER_PAGE = 50;
const OFF = "off";
const BY_LANG = "by_lang";
const GIB = 2 ** 30;
/** The API takes 0 to 2^40 bytes: 1024 GiB. */
const MAX_GIB = 1024;
const MIB = 2 ** 20;
/** The largest file the API takes as a setting: 20 MB (the single upload) to 5 GB, in MB. */
const FILE_MIN_MB = 20;
const FILE_MAX_MB = 5120;

/** The form's text for each key, from the stored JSON values; absent keys read as empty. */
function toText(stored: Record<string, unknown>): Values {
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
type PlanLimits = { d1_daily_rows: number; write_daily_rows: number; upload_daily_bytes: number; write_per_minute: number; search_per_minute: number; prerender_posts: number };
type Plans = { free: PlanLimits; paid: PlanLimits };
/** The plan block's inputs: what Cloudflare said (absent: nobody could tell) and the table (absent: an older Worker). */
type PlanInfo = { detected: "free" | "paid" | undefined; plans: Plans | undefined };
const FREE_LIMITS_URL = "https://developers.cloudflare.com/workers/platform/limits/";
const PRICING_URL = "https://developers.cloudflare.com/workers/platform/pricing/";

/**
 * The stored cap as the field shows it, in GB. A value the Worker ignores for the default (not
 * whole bytes from 0 to 2^40) reads as empty, as absent does. One decimal from 0.1 GB; below
 * that two significant digits, so a small cap never reads as 0 (uploads off).
 */
function capText(b: unknown): string {
  if (typeof b !== "number" || !Number.isInteger(b) || b < 0 || b > MAX_GIB * GIB) return "";
  const v = b / GIB;
  return String(v === 0 || v >= 0.1 ? Math.round(v * 10) / 10 : Number(v.toPrecision(2)));
}

/** The stored largest file as the field shows it, in MB; a value the Worker ignores for the default reads as empty. */
function fileMaxText(b: unknown): string {
  if (typeof b !== "number" || !Number.isInteger(b) || b < FILE_MIN_MB * MIB || b > FILE_MAX_MB * MIB) return "";
  return String(Math.round(b / MIB));
}

/** Empty (the default applies), or a whole number of MB the Worker takes. */
const fileMaxOk = (v: string): boolean => {
  const s = v.trim();
  return s === "" || (/^\d+$/.test(s) && Number(s) >= FILE_MIN_MB && Number(s) <= FILE_MAX_MB);
};

const same = (a: string, b: string): boolean => a.trim() === b.trim();

/** An empty number is valid (the default applies); anything else must be a whole 1 to 50. */
const perPageOk = (v: string): boolean => {
  const s = v.trim();
  if (s === "") return true;
  const n = Number(s);
  return /^\d+$/.test(s) && n >= 1 && n <= MAX_PER_PAGE;
};

type ImageParts = typeof import("./settings-image");

/** Empty (the default applies), or GiB with at most one decimal, 0 to 1024. */
const gibOk = (v: string): boolean => {
  const s = v.trim();
  return s === "" || (/^\d+(\.\d)?$/.test(s) && Number(s) <= MAX_GIB);
};

/** Today's use of the upload cap; null when it could not be read (the field still works). */
async function loadUsage(api: Api): Promise<UploadUsage | null> {
  const r = await api.call<UploadUsage>("GET", "/api/v1/media/usage");
  if (!r.ok) console.warn(`admin settings: upload usage unavailable: ${r.error.code} (${r.error.status})`);
  return r.ok ? r.value : null;
}

function general(content: HTMLElement, api: Api, offline: () => boolean, role: Role): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    // The image fields (rule, picker, previews) are a second lazy chunk fetched beside the values,
    // so the form still appears whole and this chunk stays within one TCP window.
    const parts = import("./settings-image").then(
      (m) => ({ m }),
      (e: unknown) => ({ e }),
    );
    // The one list of zones the Worker accepts: a zone it lacks can never be picked and refused.
    // The browser's zone is not sent with it: anonymity mode must not hand it to the server.
    type Zones = { timezones: string[]; resolved: string | null };
    const zones = api.call<Zones>("GET", "/api/v1/timezones");
    void Promise.all([getOnce<{ settings: Record<string, unknown>; plans?: Plans }>(api, "/api/v1/settings"), parts, zones])
      .then(async ([r, p, z]) => {
      if (!r.ok) {
        content.replaceChildren(failed(r.error, load));
        return;
      }
      if (!("m" in p)) {
        content.replaceChildren(chunkFailed("settings images", p.e, load, offline));
        return;
      }
      const names = z.ok && Array.isArray(z.value?.timezones) ? z.value.timezones : [];
      const mine = browserZone();
      let here = names.includes(mine) ? mine : undefined;
      // An alias ("Asia/Saigon") needs the Worker to name its zone: asked only while the mode is off.
      if (!here && names.length > 0 && r.value.settings?.["anonymity"] !== true) {
        const a = await api.call<Zones>("GET", `/api/v1/timezones?resolve=${encodeURIComponent(mine)}`);
        if (a.ok && typeof a.value?.resolved === "string" && names.includes(a.value.resolved)) here = a.value.resolved;
      }
      content.replaceChildren(generalForm(api, toText(r.value.settings ?? {}), offline, p.m, PERMISSION_ROLES["settings.manage"].includes(role), { names, here }, { detected: r.value.settings?.["cloudflare_plan_detected"] === "free" ? "free" : r.value.settings?.["cloudflare_plan_detected"] === "paid" ? "paid" : undefined, plans: r.value.plans }));
      })
      .catch((e: unknown) => {
        // Whatever throws while the form is built must not leave the skeleton up for good.
        console.error("admin: the general settings failed to load", e);
        content.replaceChildren(failed({ code: "network", status: 0 }, load));
      });
  };
  load();
}

/** The one plain message for a failed write. */
function explain(e: ApiError, image = false, key?: Key, turningOff = false): string {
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
function clashLine(a: number, b: number, known: NonNullable<ApiError["clash_posts"]>): (HTMLElement | string)[] {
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
function languagesText(e: ApiError, off = false): string {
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
function rich(text: string): (HTMLElement | string)[] {
  return text.split("`").map((p, i) => (i % 2 ? h("code", {}, p) : p)).filter((p) => p !== "");
}

function generalForm(api: Api, initial: Values, offline: () => boolean, img: ImageParts, canEdit: boolean, zones: { names: readonly string[]; here: string | undefined }, plan: PlanInfo): HTMLElement {
  const base: Values = { ...initial };
  const cur: Values = { ...initial };
  let saving = false;

  const fields = {} as Record<Key, { input: HTMLElement; err: HTMLElement; hintId: string }>;

  const field = (key: Key, label: string, hint: string, control: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, extra: { help?: Help; beside?: HTMLElement; below?: HTMLElement } = {}): HTMLElement => {
    const id = `set-${key}`;
    const err = h("span", { class: "err", id: `${id}-err` });
    err.hidden = true;
    control.id = id;
    control.name = key;
    const help = extra.help && helpPair(id, label, extra.help);
    // The help text is part of what a screen reader says for the control, after the hint.
    const described = help ? `${id}-hint ${id}-help` : `${id}-hint`;
    control.setAttribute("aria-describedby", described);
    fields[key] = { input: control, err, hintId: described };
    control.addEventListener(control.tagName === "SELECT" ? "change" : "input", () => {
      cur[key] = control.value;
      if (!saving) idle();
      setError(key, undefined);
      refresh();
    });
    control.disabled = !canEdit;
    return h(
      "div",
      { class: "field" },
      help ? labelRow(h("label", { for: id }, label), help.btn) : h("label", { for: id }, label),
      extra.beside ? h("div", { class: "btn-row img-row" }, control, extra.beside) : control,
      h("span", { class: "hint", id: `${id}-hint` }, ...rich(hint)),
      help?.panel,
      err,
      ...(extra.below ? [extra.below] : []),
    );
  };

  /** `clashes`: pairs of post ids sharing an address, each post a link to its edit page; `known` says who they are, when the server did. */
  const setError = (key: Key, msg: string | undefined, clashes: readonly (readonly number[])[] = [], known: NonNullable<ApiError["clash_posts"]> = []): void => {
    const f = fields[key];
    f.err.hidden = msg === undefined;
    f.err.replaceChildren(msg ?? "", ...clashes.flatMap(([a, b]) => [h("br"), ...clashLine(a ?? 0, b ?? 0, known)]));
    if (msg === undefined) {
      f.input.removeAttribute("aria-invalid");
      f.input.setAttribute("aria-describedby", f.hintId);
    } else {
      f.input.setAttribute("aria-invalid", "true");
      f.input.setAttribute("aria-describedby", `${f.hintId} ${f.err.id}`);
    }
  };
  // The icon sync's own message beside the site_icon field: replaced or cleared by the next
  // sync, never a validation error the owner is fixing there.
  let iconMsg: string | undefined;
  const iconBeside = (msg: string | undefined): void => {
    if (msg !== undefined) setError("site_icon", (iconMsg = msg));
    else if (iconMsg !== undefined && fields.site_icon.err.textContent === iconMsg) {
      setError("site_icon", undefined);
      iconMsg = undefined;
    }
  };

  const text = (key: Key, placeholder: string): HTMLInputElement =>
    h("input", { class: "input", type: "text", value: initial[key], placeholder, autocomplete: "off", maxlength: 200 });
  const area = (key: Key, placeholder: string): HTMLTextAreaElement => {
    const el = h("textarea", { class: "textarea", rows: 3, placeholder, maxlength: 500 });
    el.value = initial[key];
    return el;
  };

  // The admin's own languages, and any stored one (the main language or in the list), so a stored language is never silently changed.
  const kept = new Set(initial.site_languages.split(",").filter(Boolean));
  const codes = [...new Set([...langs(), initial.site_lang, ...kept])];
  const select = h(
    "select",
    { class: "select" },
    ...codes.map((c) => h("option", { value: c, selected: c === initial.site_lang }, langName(c))),
  );
  // An address typed or picked: the rule is checked when the field settles (and again on Save), not at each key.
  // The previews' pictures start once the form has painted (below, with the usage line and the icons).
  let paint = (): void => undefined;
  const painted = new Promise<void>((r) => (paint = r));
  const image = (key: "site_icon" | "site_image"): { input: HTMLInputElement; choose: HTMLButtonElement | undefined; below: HTMLElement } => {
    const input = h("input", { class: canEdit ? "input fill" : "input", type: "text", value: initial[key], placeholder: t("admin.settings.image_placeholder"), autocomplete: "off", spellcheck: false, maxlength: 2100 });
    input.addEventListener("change", () => setError(key, img.imageError(input.value)));
    return { input, choose: canEdit ? img.chooseButton(api, input, offline) : undefined, below: img.preview(key === "site_icon" ? "icon" : "image", input, painted) };
  };
  const icon = image("site_icon");
  const social = image("site_image");
  // The zone: no row is UTC for readers. Only the Worker's own list is offered, plus a stored name that is not in it.
  const here = zones.here;
  const tzNames = [...new Set([...zones.names, ...(initial.site_timezone ? [initial.site_timezone] : [])])];
  // As people read a zone ("Ho Chi Minh (UTC+7)", the way the schedule picker names it), the IANA name after it.
  const now = Date.now();
  const tzOptions = tzNames.map((n) => ({ n, label: `${zoneNice(n, now)} \u00b7 ${n}`, key: zoneCity(n) })).sort((a, b) => a.key.localeCompare(b.key, lang()) || a.n.localeCompare(b.n));
  const tz = h(
    "select",
    { class: "select" },
    h("option", { value: "", selected: initial.site_timezone === "" }, t("admin.settings.timezone_unset")),
    ...tzOptions.map((o) => h("option", { value: o.n, selected: o.n === initial.site_timezone }, o.label)),
  );
  tz.value = initial.site_timezone;
  // While none is stored: say what that means here, and offer this browser's zone in one click (never set for them).
  // Stacked: the text across the whole field and the button under it, never squeezed beside it.
  const tzNote = h("div", { class: "tzhint" }, h("p", { class: "hint" }, t("admin.settings.timezone_unset_note", { zone: here ? zoneNice(here) : zoneCity(browserZone()) })));
  if (here) {
    const useBtn = h("button", { class: "btn", type: "button" }, t("admin.settings.timezone_use", { zone: zoneNice(here) }));
    useBtn.addEventListener("click", () => {
      tz.value = here;
      tz.dispatchEvent(new Event("change"));
      tz.focus();
    });
    tzNote.append(useBtn);
  }
  // Anonymity mode (saved value): the site is on UTC, the zone cannot be set, and this admin uses the browser's own.
  const anonOn = (): boolean => base.anonymity === "true";
  // A switch-on whose answer and re-read were both lost: the mode may be on, so the zone stays locked until a reload tells.
  let anonUnknown = false;
  const tzAnon = h("p", { class: "hint" }, t("admin.settings.timezone_anon_hint"));
  const showTzNote = (): void => {
    tzNote.hidden = anonOn() || anonUnknown || tz.value !== "" || base.site_timezone !== "";
    tzAnon.hidden = !anonOn();
    tz.disabled = !canEdit || anonOn() || anonUnknown;
  };
  tz.addEventListener("change", showTzNote);
  const per = h("input", { class: "input", type: "number", inputmode: "numeric", min: 1, max: MAX_PER_PAGE, step: 1, value: initial.site_per_page, placeholder: "10" });

  // No placeholder: a grey "2" read as a value. Empty means the default, and the help line says so.
  const cap = h("input", { class: "input", type: "number", inputmode: "decimal", min: 0, max: MAX_GIB, step: 0.1, value: initial.upload_daily_bytes });
  // It keeps room for its longest text while loading, so the Save button below never moves.
  const usageLine = h("span", { class: "hint hold", id: "set-upload-usage" }, t("admin.settings.upload_usage_loading"));
  // One decimal from 0.1 GB; below that two significant digits, so a small use or cap still shows.
  const digits = (v: number): Intl.NumberFormatOptions => (v > 0 && v < 0.1 ? { maximumSignificantDigits: 2 } : { maximumFractionDigits: 1 });
  const gib = (bytes: number): string => new Intl.NumberFormat(lang(), digits(bytes / GIB)).format(bytes / GIB);
  // The limit with its unit ("2 GB"), number and unit on one line.
  // The number formats (units.ts) load with the usage, after the form's first paint: imported
  // statically, they were one more request between this chunk and that paint (Lighthouse LCP).
  type Units = typeof import("./units");
  const gibUnit = (un: Units, bytes: number): string => un.unitText(bytes / GIB, "gigabyte", lang(), digits(bytes / GIB));
  let usageSeq = 0;
  let usageFailed = false;
  // When the limit starts over: the reader's time, then UTC, as the media screen says it.
  const reset = (un: Units, at: number): { time: string } => ({ time: un.resetPhrase(at, lang()) });
  /** A failed read (or number formats that did not load): `text`, then Try again beside it, in the kept room. */
  const usageRetry = (text: string): void => {
    usageFailed = true;
    usageLine.classList.add("act");
    usageLine.replaceChildren(
      h("span", {}, text),
      h("button", { class: "linkbtn", type: "button", onclick: () => ((usageLine.textContent = t("admin.settings.upload_usage_loading")), usageLine.classList.remove("act"), showUsage(loadUsage(api))) }, t("admin.state.retry")),
    );
  };
  const paintUsage = (u: UploadUsage | null, un: Units): void => {
    usageFailed = !u;
    usageLine.classList.toggle("act", !u);
    // A failed read gets Try again beside its text (online, a 500 would otherwise stay until a reload).
    if (!u) usageRetry(t("admin.settings.upload_usage_unavailable", reset(un, (Math.floor(Date.now() / 86_400_000) + 1) * 86_400_000)));
    else if (u.limit_bytes === 0) usageLine.textContent = t("admin.settings.upload_usage_off");
    // A small use still shows: 0.04 and not 0.
    else usageLine.textContent = t("admin.settings.upload_usage", { used: gib(u.used_bytes), limit: gibUnit(un, u.limit_bytes), ...reset(un, u.resets_at) });
  };
  // Reads can overlap (the first one, one after a save, one when the connection returns): the latest wins.
  const showUsage = (read: Promise<UploadUsage | null>): void => {
    const n = ++usageSeq;
    void Promise.all([read, import("./units")]).then(
      ([u, un]) => n === usageSeq && paintUsage(u, un),
      // The rest of the form works without it; the line says so and offers Try again (the import is retried then).
      (e: unknown) => {
        console.error("admin settings: the number formats failed to load", e);
        if (n === usageSeq) usageRetry(t("admin.state.network_title"));
      },
    );
  };
  const upload = plan.plans ? t("admin.settings.upload_limit_hint", { free: String(plan.plans.free.upload_daily_bytes / GIB), paid: String(plan.plans.paid.upload_daily_bytes / GIB) }) : t("admin.settings.upload_limit_hint_plain");
  const capField = field("upload_daily_bytes", t("admin.settings.upload_limit"), upload, cap, { help: { text: t("admin.settings.help_upload_daily_bytes") } });
  // Between the help line and the error, so an error stays last, under everything.
  fields.upload_daily_bytes.err.before(usageLine);
  // The unit right after the number, in the admin's language (Intl's short "gigabyte").
  const unitRow = h("div", { class: "with-unit" });
  cap.replaceWith(unitRow);
  unitRow.append(cap, h("span", { class: "unit" }, new Intl.NumberFormat(lang(), { style: "unit", unit: "gigabyte" }).formatToParts(1).find((p) => p.type === "unit")?.value ?? ""));
  // The largest file (uploaded in parts above 20 MB): empty is the plan's default.
  const fileMax = h("input", { class: "input", type: "number", inputmode: "numeric", min: FILE_MIN_MB, max: FILE_MAX_MB, step: 1, value: initial.media_file_max_bytes });
  const fileMaxField = field("media_file_max_bytes", t("admin.settings.file_max"), t("admin.settings.file_max_hint"), fileMax, { help: { text: t("admin.settings.help_file_max_bytes") } });
  const fileRow = h("div", { class: "with-unit" });
  fileMax.replaceWith(fileRow);
  fileRow.append(fileMax, h("span", { class: "unit" }, new Intl.NumberFormat(lang(), { style: "unit", unit: "megabyte" }).formatToParts(1).find((p) => p.type === "unit")?.value ?? ""));


  // The Cloudflare plan: Free or Paid. Paid is not offered while Cloudflare says the account is free. The numbers below are the Worker's own table.
  const lockedPaid = plan.detected === "free";
  const planSel = h(
    "select",
    { class: "select" },
    h("option", { value: "free", selected: initial.cloudflare_plan === "free" }, t("admin.settings.plan_free")),
    h("option", { value: "paid", selected: initial.cloudflare_plan === "paid", disabled: lockedPaid }, t("admin.settings.plan_paid")),
  );
  planSel.value = initial.cloudflare_plan;
  const planNotes = h("div", { class: "field" });
  const planTable = (() => {
    const p = plan.plans;
    if (!p) return h("span", { hidden: true });
    const n = (v: number): string => v.toLocaleString(lang());
    const gb = (v: number): string => `${(v / GIB).toLocaleString(lang())} GB`;
    const rowsOf: [string, (l: PlanLimits) => string][] = [
      [t("admin.settings.plan_row_d1"), (l) => n(l.d1_daily_rows)],
      [t("admin.settings.plan_row_token"), (l) => n(l.write_daily_rows)],
      [t("admin.settings.plan_row_upload"), (l) => gb(l.upload_daily_bytes)],
      [t("admin.settings.plan_row_write_rate"), (l) => n(l.write_per_minute)],
      [t("admin.settings.plan_row_search_rate"), (l) => n(l.search_per_minute)],
      [t("admin.settings.plan_row_prerender"), (l) => n(l.prerender_posts)],
    ];
    return h(
      "table",
      { class: "plan-table", id: "set-plan-table" },
      h("caption", { class: "hint" }, t("admin.settings.plan_changes")),
      h("thead", {}, h("tr", {}, h("td", {}), h("th", { scope: "col", "data-plan": "free" }, t("admin.settings.plan_col_free")), h("th", { scope: "col", "data-plan": "paid" }, t("admin.settings.plan_col_paid")))),
      h("tbody", {}, ...rowsOf.map(([k, f]) => h("tr", {}, h("th", { scope: "row" }, k), h("td", { "data-plan": "free" }, f(p.free)), h("td", { "data-plan": "paid" }, f(p.paid))))),
    );
  })();
  /** The text with its two link words made into links (the Cloudflare pages the owner needs to move up). */
  const lockedNote = (): (HTMLElement | string)[] => {
    const [a = "", rest = ""] = t("admin.settings.plan_locked", { limits: "\u0001", pricing: "\u0002" }).split("\u0001");
    const [b = "", c = ""] = rest.split("\u0002");
    const link = (href: string, text: string): HTMLElement => h("a", { href, target: "_blank", rel: "noopener" }, text);
    return [...rich(a), link(FREE_LIMITS_URL, t("admin.settings.plan_link_limits")), ...rich(b), link(PRICING_URL, t("admin.settings.plan_link_pricing")), ...rich(c)];
  };
  const paintPlan = (): void => {
    const notes: HTMLElement[] = [];
    if (plan.detected === "free") notes.push(h("p", { class: "hint", id: "set-plan-note" }, ...lockedNote()));
    else if (plan.detected === "paid") notes.push(h("p", { class: "hint", id: "set-plan-note" }, cur.cloudflare_plan === "free" ? t("admin.settings.plan_override") : t("admin.settings.plan_detected_paid")));
    else notes.push(h("p", { class: "hint", id: "set-plan-note" }, ...rich(t("admin.settings.plan_unknown"))));
    if (anonOn() && cur.cloudflare_plan === "paid") notes.push(h("p", { class: "hint", id: "set-plan-anon" }, t("admin.settings.plan_anon")));
    planNotes.replaceChildren(...notes);
    for (const el of planTable.querySelectorAll("[data-plan]")) el.classList.toggle("now", el.getAttribute("data-plan") === cur.cloudflare_plan);
  };
  const planField = field("cloudflare_plan", t("admin.settings.plan"), t("admin.settings.plan_hint"), planSel, { help: { text: t("admin.settings.help_cloudflare_plan") }, below: h("div", { class: "field" }, planNotes, planTable) });
  planSel.addEventListener("change", paintPlan);
  paintPlan();

  /** A switch row (label left, switch right, hint under it): its value is `on` or `off` in `cur`, like the other keys. */
  const toggle = (key: Key, label: string, hint: string, help: Help | undefined, on: string, off: string, after: () => void = () => undefined): { box: HTMLInputElement; hint: HTMLElement; field: HTMLElement } => {
    const id = `set-${key}`;
    const box = h("input", { class: "sw", type: "checkbox", role: "switch", id, name: key, checked: initial[key] === on });
    box.checked = initial[key] === on;
    const pair = help && helpPair(id, label, help);
    const described = pair ? `${id}-hint ${id}-help` : `${id}-hint`;
    box.setAttribute("aria-describedby", described);
    const err = h("span", { class: "err", id: `${id}-err` });
    err.hidden = true;
    fields[key] = { input: box, err, hintId: described };
    box.addEventListener("change", () => {
      cur[key] = box.checked ? on : off;
      if (!saving) idle();
      setError(key, undefined);
      after();
      refresh();
    });
    const note = h("span", { class: "hint", id: `${id}-hint` }, hint);
    return { box, hint: note, field: h("div", { class: "field" }, h("div", { class: "lab between" }, h("div", { class: "lab" }, h("label", { class: "opt", for: id }, label), pair?.btn), h("label", { class: "sw-hit", for: id }, box)), note, pair?.panel, err) };
  };
  // The Comments switch holds "true"/"false" in the same map as the text fields.
  const commentsSw = toggle("site_comments", t("admin.settings.comments"), t("admin.settings.comments_hint"), undefined, "true", "false");
  const comments = commentsSw.box;
  const commentsField = commentsSw.field;

  // Anonymity mode: its own block after Language. Not a pending edit like the others: flipping it asks at once, the
  // switch keeps the saved mode meanwhile, and only "Turn on" / "Turn off" saves it, alone (askAnon below).
  const anon = toggle("anonymity", t("admin.settings.anonymity"), t("admin.settings.anonymity_hint"), undefined, "true", "false", () => askAnon());

  // Under the switch, while it is on: images uploaded before the mode still hold their hidden data until `blog media clean`
  // runs. Read without `cost`: the cheap form of the status route. A failed read shows nothing and never blocks the switch.
  const anonClean = h("span", { class: "hint", id: "set-anonymity-clean" });
  anonClean.hidden = true;
  anon.hint.after(anonClean);
  let cleanRead = 0;
  // The switch is described by the count line only while it shows; `hintId` is what `setError` keeps.
  const describeClean = (shown: boolean): void => {
    const f = fields.anonymity;
    f.hintId = shown ? "set-anonymity-hint set-anonymity-clean" : "set-anonymity-hint";
    f.input.setAttribute("aria-describedby", f.err.hidden ? f.hintId : `${f.hintId} ${f.err.id}`);
  };
  const paintClean = async (): Promise<void> => {
    const mine = ++cleanRead;
    anonClean.hidden = true;
    describeClean(false);
    if (!anonOn() || !canEdit) return;
    let left = 0;
    try {
      const r = await api.call<MediaCleanStatus>("GET", "/api/v1/media/clean/status");
      if (!r.ok) {
        console.error(`settings: GET /api/v1/media/clean/status failed: ${r.error.code} (${r.error.status})`);
        return;
      }
      left = r.value.left;
    } catch (e) {
      console.error("settings: GET /api/v1/media/clean/status threw", e);
      return;
    }
    if (mine !== cleanRead || !anonOn() || !(left > 0)) return;
    anonClean.replaceChildren(...rich(t("admin.settings.anonymity_clean", { count: left })));
    anonClean.hidden = false;
    describeClean(true);
  };

  // Multiple languages: off lists every post once in the main language; on, each language has its own pages.
  const hintFor = (): string => cur.multilang === BY_LANG ? t("admin.settings.multilang_on_hint") : t("admin.settings.multilang_off_hint");
  const multi = toggle("multilang", t("admin.settings.multilang"), hintFor(), { text: t("admin.settings.help_multilang"), guide: "translate" }, BY_LANG, OFF, () => showOthers());
  // One row per language but the main one: a stored set stays as stored (the main language too, hidden) until a box is changed.
  const rows = codes.map((c) => {
    const cb = h("input", { class: "cb", type: "checkbox", value: c, checked: kept.has(c) });
    cb.checked = kept.has(c);
    cb.addEventListener("change", () => {
      if (cb.checked) kept.add(c);
      else kept.delete(c);
      cur.site_languages = [...kept].sort().join(",");
      if (!saving) idle();
      setError("site_languages", undefined);
      refresh();
    });
    return { code: c, cb, row: h("label", { class: "opt" }, cb, h("span", {}, langName(c))) };
  });
  const othersErr = h("span", { class: "err", id: "set-site_languages-err" });
  othersErr.hidden = true;
  const othersNone = h("span", { class: "hint" }, t("admin.settings.other_langs_none"));
  const othersList = h("div", { role: "group", "aria-labelledby": "set-site_languages-label", "aria-describedby": "set-site_languages-hint set-site_languages-help" }, ...rows.map((r) => r.row), othersNone);
  const othersHelp = helpPair("set-site_languages", t("admin.settings.other_langs"), { text: t("admin.settings.help_site_languages"), guide: "translate" });
  const others = h(
    "div",
    { class: "field" },
    labelRow(h("span", { class: "label", id: "set-site_languages-label" }, t("admin.settings.other_langs")), othersHelp.btn),
    othersList,
    h("span", { class: "hint", id: "set-site_languages-hint" }, t("admin.settings.other_langs_hint")),
    othersHelp.panel,
    othersErr,
  );
  fields.site_languages = { input: othersList, err: othersErr, hintId: "set-site_languages-hint set-site_languages-help" };
  /** The list shows only while the switch is on, and never the main language. */
  const showOthers = (): void => {
    multi.hint.textContent = hintFor();
    others.hidden = cur.multilang !== BY_LANG;
    for (const r of rows) r.row.hidden = r.code === select.value;
    othersNone.hidden = rows.some((r) => !r.row.hidden);
  };
  select.addEventListener("change", showOthers);

  const status = h("span", { class: "hint", role: "status" });
  const idle = (): void => {
    status.className = "hint";
    status.textContent = offline() ? t("admin.settings.offline") : "";
  };
  const save = h("button", { class: "btn primary", type: "submit" }, t("admin.settings.save"));
  const saveRow = h("div", { class: "btn-row" }, save, status);
  // Unreadable text in the cap field reads as "" like an empty field; it still counts as an edit, so Save can say why it refuses.
  const dirty = (): Key[] => KEYS.filter((k) => !same(cur[k], base[k]) || (k === "upload_daily_bytes" && cap.validity.badInput) || (k === "media_file_max_bytes" && fileMax.validity.badInput));
  const refresh = (): void => {
    save.disabled = saving || offline() || !canEdit || dirty().length === 0;
    comments.disabled = saving || offline() || !canEdit;
    multi.box.disabled = comments.disabled;
    anon.box.disabled = comments.disabled;
    for (const r of rows) r.cb.disabled = comments.disabled;
    for (const b of [icon.choose, social.choose]) if (b) b.disabled = saving || offline();
    for (const b of askButtons) b.disabled = saving;
  };
  // The open question's buttons: nothing to press while a save runs.
  let askButtons: HTMLButtonElement[] = [];

  const form = h(
    "form",
    { class: "opts", novalidate: true, "aria-labelledby": "set-general" },
    h(
      "section",
      { class: "sec" },
      h("h2", { id: "set-general" }, t("admin.settings.general")),
      field("site_title", t("admin.settings.title"), t("admin.settings.title_hint"), text("site_title", t("admin.settings.title_default")), { help: { text: t("admin.settings.help_site_title"), guide: "site" } }),
      field("site_description", t("admin.settings.description"), t("admin.settings.description_hint"), area("site_description", ""), { help: { text: t("admin.settings.help_site_description"), guide: "site" } }),
      field("site_footer", t("admin.settings.footer"), t("admin.settings.footer_hint"), area("site_footer", "")),
      field("site_icon", t("admin.settings.icon"), t("admin.settings.icon_hint"), icon.input, { help: { text: t("admin.settings.help_site_icon"), guide: "site" }, ...(icon.choose && { beside: icon.choose }), below: icon.below }),
      field("site_image", t("admin.settings.image"), t("admin.settings.image_hint"), social.input, { help: { text: t("admin.settings.help_site_image"), guide: "site" }, ...(social.choose && { beside: social.choose }), below: social.below }),
      field("site_per_page", t("admin.settings.per_page"), t("admin.settings.per_page_hint", { max: MAX_PER_PAGE }), per, { help: { text: t("admin.settings.help_site_per_page"), guide: "site" } }),
      field("site_timezone", t("admin.settings.timezone"), t("admin.settings.timezone_hint"), tz, { below: h("div", {}, tzAnon, tzNote) }),
      commentsField,
      capField,
      fileMaxField,
    ),
    h(
      "section",
      { class: "sec", "aria-labelledby": "set-language" },
      h("h3", { class: "grp", id: "set-language" }, t("admin.settings.section_lang")),
      field("site_lang", t("admin.settings.lang"), t("admin.settings.lang_hint"), select, { help: { text: t("admin.settings.help_site_lang"), guide: "translate" } }),
      multi.field,
      others,
    ),
    h("section", { class: "sec", "aria-labelledby": "set-cf" }, h("h3", { class: "grp", id: "set-cf" }, t("admin.settings.section_cf")), planField),
    h("section", { class: "sec", "aria-labelledby": "set-privacy" }, h("h3", { class: "grp", id: "set-privacy" }, t("admin.settings.section_privacy")), anon.field),
    h("div", { class: "sec" }, saveRow),
  );
  showOthers();
  showTzNote();
  void paintClean();
  idle();
  // A value stored before the rule existed (an old dump) is named at once, so the owner sees why
  // the site ignores it; Save still works for every other field.
  for (const k of ["site_icon", "site_image"] as const) setError(k, img.imageError(initial[k]));

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    // An open question is answered first: Enter in a field must not start a second save beside it.
    if (saving || offline() || asking) return;
    void submit();
  });

  /**
   * Turning the switch off changes what every reader sees: ask first, once, in place of the Save row. Inline,
   * not a popover: a popover above Save covered the very switch it asks about on phones and tablets.
   */
  let asking = false;
  const closeAsk = (refocus = true): void => {
    if (asking) closePop(refocus);
  };
  const confirmOff = (q = { title: t("admin.settings.multilang_off_title"), text: t("admin.settings.multilang_off_text", { lang: langName(cur.site_lang) }), yes: t("admin.settings.multilang_off_yes") }): void => {
    // Enter in a field submits again while the question is open (no input event withdraws it): one question at a time.
    if (asking) return;
    const go = h("button", { class: "btn primary", type: "button" }, q.yes);
    go.addEventListener("click", () => {
      closeAsk(false);
      void submit(true);
    });
    asking = true;
    openPop(
      save,
      h(
        "div",
        { class: "confirm" },
        h("div", { class: "confirm-q" }, h("strong", {}, q.title), h("p", { class: "hint" }, q.text)),
        h("div", { class: "btn-row end" }, h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel")), go),
      ),
      q.title,
      { onClose: () => (asking = false) },
    );
  };
  // The question is about the form as it was: any further edit withdraws it (the anonymity switch opens its own).
  for (const ev of ["input", "change"]) form.addEventListener(ev, (e) => e.target !== anon.box && closeAsk(false));

  /** The anonymity switch was flipped: put it back to the saved mode and ask; nothing is pending until the answer. */
  const askAnon = (): void => {
    const want = anon.box.checked;
    anon.box.checked = base.anonymity === "true";
    cur.anonymity = base.anonymity;
    closeAsk(false);
    const q = want
      ? { title: t("admin.settings.anonymity_title"), text: t("admin.settings.anonymity_text"), yes: t("admin.settings.anonymity_yes") }
      : { title: t("admin.settings.anonymity_off_title"), text: t("admin.settings.anonymity_off_text"), yes: t("admin.settings.anonymity_off_yes") };
    // Turning on deletes for good: the danger style, as for removing a passkey.
    const go = h("button", { class: want ? "btn danger" : "btn primary", type: "button" }, q.yes);
    go.addEventListener("click", () => {
      if (saving) return;
      closeAsk(false);
      void saveAnon(want);
    });
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    askButtons = [cancel, go];
    asking = true;
    openPop(
      save,
      h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, q.title), h("p", { class: "hint" }, q.text)), h("div", { class: "btn-row end" }, cancel, go)),
      q.title,
      {
        onClose: () => {
          asking = false;
          askButtons = [];
        },
      },
    );
    refresh();
  };

  /** Saves the anonymity switch alone; other unsaved edits stay as they are. */
  const saveAnon = async (want: boolean): Promise<void> => {
    saving = true;
    status.className = "hint";
    status.textContent = t("admin.settings.saving");
    refresh();
    const r = await api.call<undefined>("PUT", "/api/v1/settings/anonymity", { value: want }, true);
    let on = r.ok ? want : base.anonymity === "true";
    let unknown = false;
    // The server saves the switch before it clears the old data, so a failed or lost answer may still mean on: ask it.
    if (!r.ok && want && (r.error.status === 0 || r.error.status >= 500)) {
      const again = await api.call<{ settings?: Record<string, unknown> }>("GET", "/api/v1/settings");
      if (again.ok && again.value.settings?.["anonymity"] === true) on = true;
      unknown = !again.ok;
    }
    anonUnknown ||= unknown;
    saving = false;
    cur.anonymity = base.anonymity = on ? "true" : "false";
    paintPlan();
    anon.box.checked = on;
    if (on) {
      // The server deleted the zone: the field is empty and locked, and this admin follows the browser's zone.
      cur.site_timezone = base.site_timezone = "";
      tz.value = "";
      setSiteZone("");
    }
    showTzNote();
    void paintClean();
    setError("anonymity", r.ok ? undefined : unknown ? t("admin.settings.err_anonymity_unknown") : want && on ? t("admin.settings.err_anonymity_unfinished") : explain(r.error, false, "anonymity"));
    status.className = "hint";
    status.textContent = r.ok && dirty().length === 0 ? t("admin.settings.saved") : "";
    refresh();
    if (!r.ok) anon.box.focus();
  };

  const submit = async (confirmed = false): Promise<void> => {
    const todo = dirty();
    if (todo.length === 0) return;
    if (!perPageOk(cur.site_per_page)) {
      setError("site_per_page", t("admin.settings.err_per_page", { max: MAX_PER_PAGE }));
      fields.site_per_page.input.focus();
      return;
    }
    // Only what is being saved: a bad value stored before the rule (an old dump) shows its
    // message on the field but never blocks saving the title or anything else.
    for (const k of ["site_icon", "site_image"] as const) {
      if (!todo.includes(k)) continue;
      const bad = img.imageError(cur[k]);
      if (bad) {
        setError(k, bad);
        fields[k].input.focus();
        return;
      }
    }
    // A number field with text it cannot read ("1e", "abc") reports an empty value: saving that
    // would delete the key and quietly bring the 2 GB default back, so it is refused instead.
    if (todo.includes("upload_daily_bytes") && (cap.validity.badInput || !gibOk(cur.upload_daily_bytes))) {
      setError("upload_daily_bytes", t("admin.settings.err_upload_limit"));
      fields.upload_daily_bytes.input.focus();
      return;
    }
    if (todo.includes("media_file_max_bytes") && (fileMax.validity.badInput || !fileMaxOk(cur.media_file_max_bytes))) {
      setError("media_file_max_bytes", t("admin.settings.err_file_max"));
      fields.media_file_max_bytes.input.focus();
      return;
    }
    if (todo.includes("multilang") && cur.multilang === OFF && !confirmed) return confirmOff();
    saving = true;
    status.className = "hint";
    status.textContent = t("admin.settings.saving");
    refresh();
    let firstBad: Key | undefined;
    let drawn = false;
    for (const key of todo) {
      const path = `/api/v1/settings/${key}`;
      const v = cur[key].trim();
      const r =
        key === "site_comments"
          ? await api.call<undefined>("PUT", path, { value: v === "true" }, true)
          : key === "site_languages" && v !== ""
            ? await api.call<undefined>("PUT", path, { value: v.split(",") }, true)
            : key !== "site_lang" && v === ""
            ? await api.call<undefined>("DELETE", path, undefined, true)
            : await api.call<undefined>("PUT", path, { value: key === "site_per_page" ? Number(v) : key === "site_lang" ? cur[key] : key === "upload_daily_bytes" ? Math.round(Number(v) * GIB) : key === "media_file_max_bytes" ? Number(v) * MIB : v }, true);
      if (r.ok) {
        base[key] = cur[key];
        if (key === "site_timezone") {
          setSiteZone(cur[key]);
          showTzNote();
        }
        drawn ||= key === "site_title" || key === "site_icon";
      } else {
        setError(key, explain(r.error, key === "site_icon" || key === "site_image", key, key === "multilang" && cur.multilang === OFF), r.error.code === "settings.multilang_slug_clash" ? (r.error.clashes ?? []).filter((p) => Array.isArray(p) && p.length === 2 && p.every((n) => typeof n === "number")) : undefined, (r.error.clash_posts ?? []).filter((p) => typeof p?.id === "number" && typeof p.slug === "string"));
        firstBad ??= key;
        // Another session switched the mode on: the server has no zone and refuses one, so the form shows that state.
        if (key === "site_timezone" && r.error.code === "settings.anonymity_on") {
          cur.anonymity = base.anonymity = "true";
          paintPlan();
          anon.box.checked = true;
          cur.site_timezone = base.site_timezone = "";
          tz.value = "";
          setSiteZone("");
          showTzNote();
        }
        if (key === "cloudflare_plan") {
          if (r.error.code === "input.invalid") {
            // The Worker refused the choice: its answer is the stored value.
            cur.cloudflare_plan = base.cloudflare_plan;
            planSel.value = base.cloudflare_plan;
          } else if (r.error.code === "network" || r.error.code === "bad_response") {
            // Nobody knows whether it was saved: show what the Worker holds.
            const again = await api.call<{ settings: Record<string, unknown> }>("GET", "/api/v1/settings", undefined, true);
            if (again.ok) {
              base.cloudflare_plan = cur.cloudflare_plan = again.value.settings["cloudflare_plan"] === "paid" ? "paid" : "free";
              planSel.value = cur.cloudflare_plan;
            }
          }
          // Any other error (a rate limit, say) keeps the owner's choice, with the error beside it.
          paintPlan();
        }
        if (key === "multilang") {
          cur.multilang = base.multilang;
          multi.box.checked = base.multilang === BY_LANG;
          showOthers();
        }
      }
    }
    saving = false;
    // The limit changed: today's line follows it.
    if (todo.includes("upload_daily_bytes") && !fields.upload_daily_bytes.err.textContent) showUsage(loadUsage(api));
    if (firstBad) {
      // A refused switch shows its saved mode again; with nothing else left unsaved the field's own
      // message says it all, and "not saved" next to a disabled Save would read as a contradiction.
      if (dirty().length > 0) {
        status.className = "err";
        status.textContent = t("admin.settings.not_saved");
      } else status.textContent = "";
      fields[firstBad].input.focus();
    } else {
      status.textContent = t("admin.settings.saved");
    }
    refresh();
    if (drawn) icons(api, status, iconBeside);
  };

  // Unsaved edits ask before the page is closed (as the editor does); a screen left by a link just drops them.
  const hold = (e: Event): void => {
    if (!form.isConnected) removeEventListener("beforeunload", hold);
    else if (dirty().length > 0) e.preventDefault();
  };
  addEventListener("beforeunload", hold);

  // The connection can drop or return while the form is open: the button and the message follow it.
  const link = (): void => {
    if (!form.isConnected) {
      removeEventListener("online", link);
      removeEventListener("offline", link);
      return;
    }
    if (!saving) idle();
    refresh();
    if (!offline() && usageFailed) showUsage(loadUsage(api));
  };
  addEventListener("online", link);
  addEventListener("offline", link);

  refresh();
  // Nobody waits for these (the preview pictures, the usage line, the icon sync); the line keeps its room meanwhile.
  afterPaint(form, () => {
    paint();
    showUsage(loadUsage(api));
    if (!offline()) icons(api, status, iconBeside);
  });
  return form;
}

/**
 * Runs `fn` once the browser reports the form's largest paint (or after 1 s, where it reports
 * none; at once where it has no paint timing): a request that starts before the page's LCP counts
 * toward it in Lighthouse's estimate.
 */
function afterPaint(form: HTMLElement, fn: () => void): void {
  let done = false;
  let seen: PerformanceObserver | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const go = (): void => {
    if (done) return;
    done = true;
    seen?.disconnect();
    clearTimeout(timer);
    fn();
  };
  // A browser without paint timing (Safari, Firefox) has no LCP to keep clear: go on at once. Nor
  // has a screen opened from inside the admin: Chrome stops reporting largest paints at the first
  // click or key, so the observer would only ever meet the timer.
  if (navigator.userActivation?.hasBeenActive || typeof PerformanceObserver === "undefined" || !PerformanceObserver.supportedEntryTypes?.includes("largest-contentful-paint")) return void setTimeout(go);
  timer = setTimeout(go, 1000);
  seen = new PerformanceObserver((list) => {
    if (list.getEntries().some((e) => form.contains((e as LargestContentfulPaint).element))) setTimeout(go);
  });
  seen.observe({ type: "largest-contentful-paint", buffered: true });
}

/** A language in its own name: the admin's text for its own, else the browser's (a stored language the admin has no text for), else the code. */
function langName(code: string): string {
  // i18n: admin.lang.en admin.lang.vi
  if ((langs() as readonly string[]).includes(code)) return t(`admin.lang.${code}`);
  try {
    const own = new Intl.DisplayNames([code], { type: "language" }).of(code);
    return own ? own.charAt(0).toLocaleUpperCase(code) + own.slice(1) : code;
  } catch {
    // A tag the browser cannot name (not a language code): shown as stored.
    return code;
  }
}
