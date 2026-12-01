/**
 * The Settings screen: a list of sections on the left (a strip of tabs on phones) and the
 * current section on the right. Its own lazy chunk, loaded by screens.ts on first use.
 * Adding a section: one line in `ENTRIES` (and a renderer in `SECTIONS` when this file draws it).
 */

import { type Api, type ApiError, waitSecs } from "./api/client";
import { PERMISSION_ROLES, type Permission, type Role, type UploadUsage } from "./api/model.gen";
import { h } from "./dom";
import { lang, langs, loadArea, t } from "./i18n";
import { HREF } from "./router";
import { resetPhrase, unitText } from "./units";
import { chunkFailed, failed, limitText, loadingRows, secHeader } from "./ui";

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
  else if (active === "appearance" || active === "plugins") options(content, api, o.offline, active, o.role);
}

/** People is its own chunk: the General form never carries it. */
function usersSection(content: HTMLElement, api: Api, o: SettingsOptions): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    Promise.all([import("./users"), loadArea("users")]).then(
      ([m]) => m.mountUsers(content, api, { me: o.userId, offline: o.offline }),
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
      ([m]) => m.mountWebhooks(content, api, { offline: o.offline }),
      (e: unknown) => content.replaceChildren(chunkFailed("webhooks", e, load, o.offline)),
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
 * Draws the reader's PNG home screen icons again when stale (they show the title's first letter
 * in the theme's colors), quietly: only a failure shows, in `status`, the form's status line.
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

const KEYS = ["site_title", "site_description", "site_footer", "site_icon", "site_image", "site_lang", "site_per_page", "site_comments", "upload_daily_bytes"] as const;
type Key = (typeof KEYS)[number];
type Values = Record<Key, string>;

/** What the Worker reads when `site_lang` is absent. */
const DEFAULT_LANG = "en";
const MAX_PER_PAGE = 50;
const GIB = 2 ** 30;
/** The API takes 0 to 2^40 bytes: 1024 GiB. */
const MAX_GIB = 1024;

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
    site_per_page: typeof per === "number" || typeof per === "string" ? String(per) : "",
    // On unless stored as `false`, as the Worker reads it.
    site_comments: stored["site_comments"] === false ? "false" : "true",
    upload_daily_bytes: capText(stored["upload_daily_bytes"]),
  };
}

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
    void Promise.all([api.call<{ settings: Record<string, unknown> }>("GET", "/api/v1/settings"), parts]).then(([r, p]) => {
      if (!r.ok) {
        content.replaceChildren(failed(r.error, load));
        return;
      }
      if (!("m" in p)) {
        content.replaceChildren(chunkFailed("settings images", p.e, load, offline));
        return;
      }
      content.replaceChildren(generalForm(api, toText(r.value.settings ?? {}), offline, p.m, PERMISSION_ROLES["settings.manage"].includes(role)));
    });
  };
  load();
}

/** The one plain message for a failed write. */
function explain(e: ApiError, image = false): string {
  switch (e.code) {
    case "network":
      return t("admin.settings.err_network");
    case "auth.forbidden":
      return t("admin.settings.err_forbidden");
    case "input.invalid":
      return e.field === "value" && image ? t("admin.settings.err_image") : t("admin.settings.err_invalid");
    case "api.rate_limited":
      return t("admin.settings.err_rate_limited", { secs: String(waitSecs(e.retry_after)) });
    case "settings.languages_over_d1":
    case "settings.languages_over_budget":
      return languagesText(e);
    case "settings.languages_over_save":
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

/** A refused change of site languages, with its numbers; without `resets_at` the change needs more than a whole free day. */
function languagesText(e: ApiError): string {
  const n = (v: number | undefined): string => (v ?? 0).toLocaleString(lang());
  const args = { rows: n(e.estimated_rows), limit: n(e.limit_rows), left: n(e.left_rows) };
  if (e.resets_at === undefined) return t("admin.settings.err_languages_over_d1_never", args);
  const time = new Date(e.resets_at).toLocaleTimeString(lang(), { hour: "numeric", minute: "2-digit" });
  return e.code === "settings.languages_over_d1" ? t("admin.settings.err_languages_over_d1", { ...args, time }) : t("admin.settings.err_languages_over_budget", { ...args, time });
}

function generalForm(api: Api, initial: Values, offline: () => boolean, img: ImageParts, canEdit: boolean): HTMLElement {
  const base: Values = { ...initial };
  const cur: Values = { ...initial };
  let saving = false;

  const fields = {} as Record<Key, { input: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement; err: HTMLElement; hintId: string }>;

  const field = (key: Key, label: string, hint: string, control: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement, extra: { beside?: HTMLElement; below?: HTMLElement } = {}): HTMLElement => {
    const id = `set-${key}`;
    const err = h("span", { class: "err", id: `${id}-err` });
    err.hidden = true;
    control.id = id;
    control.name = key;
    control.setAttribute("aria-describedby", `${id}-hint`);
    fields[key] = { input: control, err, hintId: `${id}-hint` };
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
      h("label", { for: id }, label),
      extra.beside ? h("div", { class: "btn-row img-row" }, control, extra.beside) : control,
      h("span", { class: "hint", id: `${id}-hint` }, hint),
      err,
      ...(extra.below ? [extra.below] : []),
    );
  };

  const setError = (key: Key, msg: string | undefined): void => {
    const f = fields[key];
    f.err.hidden = msg === undefined;
    f.err.textContent = msg ?? "";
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

  // A language stored but not among the admin's own is still offered, so it is never silently changed.
  const codes = [...new Set([...langs(), initial.site_lang])];
  const select = h(
    "select",
    { class: "select" },
    ...codes.map((c) => h("option", { value: c, selected: c === initial.site_lang }, langName(c))),
  );
  // An address typed or picked: the rule is checked when the field settles (and again on Save), not at each key.
  const image = (key: "site_icon" | "site_image"): { input: HTMLInputElement; choose: HTMLButtonElement | undefined; below: HTMLElement } => {
    const input = h("input", { class: canEdit ? "input fill" : "input", type: "text", value: initial[key], placeholder: t("admin.settings.image_placeholder"), autocomplete: "off", spellcheck: false, maxlength: 2100 });
    input.addEventListener("change", () => setError(key, img.imageError(input.value)));
    return { input, choose: canEdit ? img.chooseButton(api, input, offline) : undefined, below: img.preview(key === "site_icon" ? "icon" : "image", input) };
  };
  const icon = image("site_icon");
  const social = image("site_image");
  const per = h("input", { class: "input", type: "number", inputmode: "numeric", min: 1, max: MAX_PER_PAGE, step: 1, value: initial.site_per_page, placeholder: "10" });

  // No placeholder: a grey "2" read as a value. Empty means the default, and the help line says so.
  const cap = h("input", { class: "input", type: "number", inputmode: "decimal", min: 0, max: MAX_GIB, step: 0.1, value: initial.upload_daily_bytes });
  // It keeps room for its longest text while loading, so the Save button below never moves.
  const usageLine = h("span", { class: "hint hold", id: "set-upload-usage" }, t("admin.settings.upload_usage_loading"));
  // One decimal from 0.1 GB; below that two significant digits, so a small use or cap still shows.
  const digits = (v: number): Intl.NumberFormatOptions => (v > 0 && v < 0.1 ? { maximumSignificantDigits: 2 } : { maximumFractionDigits: 1 });
  const gib = (bytes: number): string => new Intl.NumberFormat(lang(), digits(bytes / GIB)).format(bytes / GIB);
  // The limit with its unit ("2 GB"), number and unit on one line.
  const gibUnit = (bytes: number): string => unitText(bytes / GIB, "gigabyte", lang(), digits(bytes / GIB));
  let usageSeq = 0;
  let usageFailed = false;
  // When the limit starts over: the reader's time, then UTC, as the media screen says it.
  const reset = (at: number): { time: string } => ({ time: resetPhrase(at, lang()) });
  const paintUsage = (u: UploadUsage | null): void => {
    usageFailed = !u;
    usageLine.classList.toggle("act", !u);
    // A failed read gets Try again beside its text (online, a 500 would otherwise stay until a reload); it fits the kept room.
    if (!u)
      usageLine.replaceChildren(
        h("span", {}, t("admin.settings.upload_usage_unavailable", reset((Math.floor(Date.now() / 86_400_000) + 1) * 86_400_000))),
        h("button", { class: "linkbtn", type: "button", onclick: () => ((usageLine.textContent = t("admin.settings.upload_usage_loading")), usageLine.classList.remove("act"), showUsage(loadUsage(api))) }, t("admin.state.retry")),
      );
    else if (u.limit_bytes === 0) usageLine.textContent = t("admin.settings.upload_usage_off");
    // A small use still shows: 0.04 and not 0.
    else usageLine.textContent = t("admin.settings.upload_usage", { used: gib(u.used_bytes), limit: gibUnit(u.limit_bytes), ...reset(u.resets_at) });
  };
  // Reads can overlap (the first one, one after a save, one when the connection returns): the latest wins.
  const showUsage = (read: Promise<UploadUsage | null>): void => {
    const n = ++usageSeq;
    void read.then((u) => n === usageSeq && paintUsage(u));
  };
  const capField = field("upload_daily_bytes", t("admin.settings.upload_limit"), t("admin.settings.upload_limit_hint"), cap);
  // Between the help line and the error, so an error stays last, under everything.
  fields.upload_daily_bytes.err.before(usageLine);
  // The unit right after the number, in the admin's language (Intl's short "gigabyte").
  const unitRow = h("div", { class: "with-unit" });
  cap.replaceWith(unitRow);
  unitRow.append(cap, h("span", { class: "unit" }, new Intl.NumberFormat(lang(), { style: "unit", unit: "gigabyte" }).formatToParts(1).find((p) => p.type === "unit")?.value ?? ""));

  // The Comments switch holds "true"/"false" in the same map as the text fields.
  const comments = h("input", { class: "sw", type: "checkbox", role: "switch", id: "set-site_comments", name: "site_comments", checked: initial.site_comments === "true" });
  comments.checked = initial.site_comments === "true";
  comments.setAttribute("aria-describedby", "set-site_comments-hint");
  const commentsErr = h("span", { class: "err", id: "set-site_comments-err" });
  commentsErr.hidden = true;
  fields.site_comments = { input: comments, err: commentsErr, hintId: "set-site_comments-hint" };
  comments.addEventListener("change", () => {
    cur.site_comments = comments.checked ? "true" : "false";
    if (!saving) idle();
    setError("site_comments", undefined);
    refresh();
  });
  const commentsField = h(
    "div",
    { class: "field" },
    h("label", { class: "opt between", for: "set-site_comments" }, h("span", {}, t("admin.settings.comments")), h("span", { class: "sw-hit" }, comments)),
    h("span", { class: "hint", id: "set-site_comments-hint" }, t("admin.settings.comments_hint")),
    commentsErr,
  );

  const status = h("span", { class: "hint", role: "status" });
  const idle = (): void => {
    status.className = "hint";
    status.textContent = offline() ? t("admin.settings.offline") : "";
  };
  const save = h("button", { class: "btn primary", type: "submit" }, t("admin.settings.save"));
  // Unreadable text in the cap field reads as "" like an empty field; it still counts as an edit, so Save can say why it refuses.
  const dirty = (): Key[] => KEYS.filter((k) => !same(cur[k], base[k]) || (k === "upload_daily_bytes" && cap.validity.badInput));
  const refresh = (): void => {
    save.disabled = saving || offline() || !canEdit || dirty().length === 0;
    comments.disabled = saving || offline() || !canEdit;
    for (const b of [icon.choose, social.choose]) if (b) b.disabled = saving || offline();
  };

  const form = h(
    "form",
    { class: "sec", novalidate: true, "aria-labelledby": "set-general" },
    h("h2", { id: "set-general" }, t("admin.settings.general")),
    field("site_title", t("admin.settings.title"), t("admin.settings.title_hint"), text("site_title", t("admin.settings.title_default"))),
    field("site_description", t("admin.settings.description"), t("admin.settings.description_hint"), area("site_description", "")),
    field("site_footer", t("admin.settings.footer"), t("admin.settings.footer_hint"), area("site_footer", "")),
    field("site_icon", t("admin.settings.icon"), t("admin.settings.icon_hint"), icon.input, { ...(icon.choose && { beside: icon.choose }), below: icon.below }),
    field("site_image", t("admin.settings.image"), t("admin.settings.image_hint"), social.input, { ...(social.choose && { beside: social.choose }), below: social.below }),
    field("site_lang", t("admin.settings.lang"), t("admin.settings.lang_hint"), select),
    field("site_per_page", t("admin.settings.per_page"), t("admin.settings.per_page_hint", { max: MAX_PER_PAGE }), per),
    commentsField,
    capField,
    h("div", { class: "btn-row" }, save, status),
  );
  idle();
  // A value stored before the rule existed (an old dump) is named at once, so the owner sees why
  // the site ignores it; Save still works for every other field.
  for (const k of ["site_icon", "site_image"] as const) setError(k, img.imageError(initial[k]));

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    if (saving || offline()) return;
    void submit();
  });

  const submit = async (): Promise<void> => {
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
          : key !== "site_lang" && v === ""
            ? await api.call<undefined>("DELETE", path, undefined, true)
            : await api.call<undefined>("PUT", path, { value: key === "site_per_page" ? Number(v) : key === "site_lang" ? cur[key] : key === "upload_daily_bytes" ? Math.round(Number(v) * GIB) : v }, true);
      if (r.ok) {
        base[key] = cur[key];
        drawn ||= key === "site_title" || key === "site_icon";
      } else {
        setError(key, explain(r.error, key === "site_icon" || key === "site_image"));
        firstBad ??= key;
      }
    }
    saving = false;
    // The limit changed: today's line follows it.
    if (todo.includes("upload_daily_bytes") && !fields.upload_daily_bytes.err.textContent) showUsage(loadUsage(api));
    if (firstBad) {
      status.className = "err";
      status.textContent = t("admin.settings.not_saved");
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
  // Nobody waits for these two, and the line keeps its room meanwhile.
  afterPaint(form, () => {
    showUsage(loadUsage(api));
    if (!offline()) icons(api, status, iconBeside);
  });
  return form;
}

/**
 * Runs `fn` once the browser reports the form's largest paint (or after 1 s, where it reports
 * none): a request that ends before the page's LCP counts toward it in Lighthouse's estimate.
 */
function afterPaint(form: HTMLElement, fn: () => void): void {
  let done = false;
  let seen: PerformanceObserver | undefined;
  const go = (): void => {
    if (done) return;
    done = true;
    seen?.disconnect();
    clearTimeout(timer);
    fn();
  };
  const timer = setTimeout(go, 1000);
  try {
    seen = new PerformanceObserver((list) => {
      if (list.getEntries().some((e) => form.contains((e as LargestContentfulPaint).element))) setTimeout(go);
    });
    seen.observe({ type: "largest-contentful-paint", buffered: true });
  } catch (e) {
    // No LCP entries in this browser: the timer runs it.
    console.warn("admin settings: no paint timing here, waiting 1 s", e);
  }
}

function langName(code: string): string {
  // i18n: admin.lang.en admin.lang.vi
  return (langs() as readonly string[]).includes(code) ? t(`admin.lang.${code}`) : code;
}
