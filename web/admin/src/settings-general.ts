/** Settings > General: the form. Its own lazy chunk, loaded by settings.ts. */

import { type Api } from "./api/client";
import { PERMISSION_ROLES, type Role } from "./api/model.gen";
import { h } from "./dom";
import { lang, t } from "./i18n";
import { getOnce } from "./early";
import { browserZone } from "./zone-clock";
import { mountJump } from "./settings-jump";
import { saveBar } from "./settings-savebar";
import { type ImageParts, type Key, type PlanInfo, type Plans, type Values, MAX_PER_PAGE, toText, loadUsage, same, KEYS } from "./settings-general-text";
import { chunkFailed, failed, loadingRows } from "./ui";

import { type Icons, type Parts, makeCtx } from "./settings-general-ctx";
import { sitePart } from "./settings-general-site";
import { limitsPart, planPart } from "./settings-general-plan";
import { langPart } from "./settings-general-lang";
import { anonPart, anonAsk } from "./settings-general-anon";
import { savePart } from "./settings-general-save";

export function general(content: HTMLElement, api: Api, offline: () => boolean, role: Role, icons: Icons): void {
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
    const zones = getOnce<Zones>(api, "/api/v1/timezones");
    void Promise.all([getOnce<{ settings: Record<string, unknown>; plans?: Plans }>(api, "/api/v1/settings"), parts, zones])
      .then(([r, p, z]) => {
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
      // An alias ("Asia/Saigon") needs the Worker to name its zone: asked only while the mode is
      // off, and after the form has painted, since it only fills the note's button (#229).
      const alias = !names.includes(mine) && names.length > 0 && r.value.settings?.["anonymity"] !== true
        ? (): Promise<string | undefined> => api.call<Zones>("GET", `/api/v1/timezones?resolve=${encodeURIComponent(mine)}`).then((a) => (a.ok ? (a.value?.resolved ?? undefined) : undefined))
        : undefined;
      const plan: PlanInfo = { detected: r.value.settings?.["cloudflare_plan_detected"] === "free" ? "free" : r.value.settings?.["cloudflare_plan_detected"] === "paid" ? "paid" : undefined, plans: r.value.plans };
      const canEdit = PERMISSION_ROLES["settings.manage"].includes(role);
      // Discard draws the form again from the saved values (settings-savebar.ts).
      const draw = (v: Values): void => {
        content.replaceChildren(generalForm(api, v, offline, p.m, canEdit, { names, alias }, plan, icons));
        mountJump(content.firstElementChild as HTMLElement, content.parentElement);
      };
      content.addEventListener("pb-discard", (e) => {
        draw((e as CustomEvent<Values>).detail);
        const head = content.querySelector<HTMLElement>("#set-general");
        if (head) head.tabIndex = -1;
        head?.focus();
      });
      draw(toText(r.value.settings ?? {}));
      })
      .catch((e: unknown) => {
        // Whatever throws while the form is built must not leave the skeleton up for good.
        console.error("admin: the general settings failed to load", e);
        content.replaceChildren(failed({ code: "network", status: 0 }, load));
      });
  };
  load();
}

function generalForm(api: Api, initial: Values, offline: () => boolean, img: ImageParts, canEdit: boolean, zones: { names: readonly string[]; alias: (() => Promise<string | undefined>) | undefined }, plan: PlanInfo, icons: Icons): HTMLElement {
  const c = makeCtx(api, initial, offline, img, canEdit, plan, icons);
  const { base, cur, field, toggle, setError, status, save } = c;
  const s = sitePart(c, zones);
  const { icon, social, tz, tzNote, showTzNote, tzAnon, per, text, area } = s;
  const lim = limitsPart(c);
  const { capField, fileMaxField } = lim;
  const pl = planPart(c);
  // The Comments switch holds "true"/"false" in the same map as the text fields.
  const commentsSw = toggle("site_comments", t("admin.settings.comments"), t("admin.settings.comments_hint"), undefined, "true", "false");
  const comments = commentsSw.box;
  const commentsField = commentsSw.field;
  const { anon, paintClean } = anonPart(c);
  const lg = langPart(c);
  const { select, multi, others, rows, showOthers } = lg;
  const p: Parts = { cap: lim.cap, fileMax: lim.fileMax, planSel: pl.planSel, paintPlan: pl.paintPlan, multi, showOthers, anon, tz, showTzNote, showUsage: lim.showUsage, iconBeside: s.iconBeside, paintClean };
  anonAsk(c, p);
  const bar = saveBar(save, status, () => base);
  // Unreadable text in the cap field reads as "" like an empty field; it still counts as an edit, so Save can say why it refuses.
  c.dirty = (): Key[] => KEYS.filter((k) => !same(cur[k], base[k]) || (k === "upload_daily_bytes" && lim.cap.validity.badInput) || (k === "media_file_max_bytes" && lim.fileMax.validity.badInput));
  c.refresh = (): void => {
    save.disabled = c.saving || offline() || !canEdit || c.dirty().length === 0;
    bar.sync(c.dirty().length > 0, c.saving);
    comments.disabled = c.saving || offline() || !canEdit;
    multi.box.disabled = comments.disabled;
    anon.box.disabled = comments.disabled;
    for (const r of rows) r.cb.disabled = comments.disabled;
    for (const b of [icon.choose, social.choose]) if (b) b.disabled = c.saving || offline();
    for (const b of c.askButtons) b.disabled = c.saving;
  };

  const form = h(
    "form",
    { class: "opts", novalidate: true, "aria-labelledby": "set-general", "data-hold": "" },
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
    h("section", { class: "sec", "aria-labelledby": "set-cf" }, h("h3", { class: "grp", id: "set-cf" }, t("admin.settings.section_cf")), pl.planField),
    h("section", { class: "sec", "aria-labelledby": "set-privacy" }, h("h3", { class: "grp", id: "set-privacy" }, t("admin.settings.section_privacy")), anon.field),
    bar.el,
  );
  showOthers();
  showTzNote();
  void paintClean();
  c.idle();
  // A value stored before the rule existed (an old dump) is named at once, so the owner sees why
  // the site ignores it; Save still works for every other field.
  for (const k of ["site_icon", "site_image"] as const) setError(k, img.imageError(initial[k]));

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    // An open question is answered first: Enter in a field must not start a second save beside it.
    if (c.saving || offline() || c.asking) return;
    void submit();
  });

  const submit = savePart(c, p);
  // The question is about the form as it was: any further edit withdraws it (the anonymity switch opens its own).
  for (const ev of ["input", "change"]) form.addEventListener(ev, (e) => e.target !== anon.box && c.closeAsk(false));
  // Unsaved edits ask before the page is closed (as the editor does), and before a link leaves (settings-leave.ts).
  form.addEventListener("pb-leaving", (e) => void (c.dirty().length > 0 && e.preventDefault()));
  const hold = (e: Event): void => {
    if (!form.isConnected) removeEventListener("beforeunload", hold);
    else if (c.dirty().length > 0) e.preventDefault();
  };
  addEventListener("beforeunload", hold);

  // The connection can drop or return while the form is open: the button and the message follow it.
  const link = (): void => {
    if (!form.isConnected) {
      removeEventListener("online", link);
      removeEventListener("offline", link);
      return;
    }
    if (!c.saving) c.idle();
    c.refresh();
    if (!offline() && lim.usageFailed()) lim.showUsage(loadUsage(api));
  };
  addEventListener("online", link);
  addEventListener("offline", link);

  c.refresh();
  // Nobody waits for these (the preview pictures, the usage line, the icon sync); the line keeps its room meanwhile.
  afterPaint(form, () => {
    s.paint();
    lim.showUsage(loadUsage(api));
    void zones.alias?.().then(s.offer);
    if (!offline()) icons(api, status, s.iconBeside);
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
