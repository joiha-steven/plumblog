/** Settings > General: the form. Its own lazy chunk, loaded by settings.ts. */

import { type Api, type Me } from "./api/client";
import { PERMISSION_ROLES, type Role } from "./api/model.gen";
import { h } from "./dom";
import { lang, loadArea, t } from "./i18n";
import { getOnce } from "./early";
import { followDiscard, saveBar } from "./settings-savebar";
import { type ImageParts, type Key, type PlanInfo, type Plans, type Values, MAX_PER_PAGE, toText, loadUsage, same, KEYS, IMAGE_KEYS } from "./settings-general-text";
import { chunkFailed, failed, loadingRows } from "./ui";

import { type Icons, type Parts, makeCtx } from "./settings-general-ctx";
import { sitePart } from "./settings-general-site";

type More = typeof import("./settings-general-more");

export function general(content: HTMLElement, api: Api, offline: () => boolean, me: Me, role: Role, icons: Icons): void {
  const load = (): void => {
    content.replaceChildren(loadingRows(3));
    // The one list of zones the Worker accepts: a zone it lacks can never be picked and refused.
    // The browser's zone is not sent with it: anonymity mode must not hand it to the server.
    // Read after the first paint (settings-zone.ts), once for the form and every redraw.
    type Zones = { timezones: string[] };
    let list: Promise<readonly string[]> | undefined;
    const names = (): Promise<readonly string[]> =>
      (list ??= getOnce<Zones>(api, "/api/v1/timezones").then((z) => (z.ok && Array.isArray(z.value?.timezones) ? z.value.timezones : [])));
    // The form's second chunk (images, plan, languages, anonymity, saving, the jump links), fetched beside the values.
    const more = Promise.all([import("./settings-general-more"), loadArea("general"), loadArea("genmore")]).then(
      ([m]) => ({ m }),
      (e: unknown) => ({ e }),
    );
    void Promise.all([getOnce<{ settings: Record<string, unknown>; plans?: Plans }>(api, "/api/v1/settings"), more])
      .then(([r, mo]) => {
      if (!r.ok) {
        content.replaceChildren(failed(r.error, load));
        return;
      }
      if (!("m" in mo)) {
        content.replaceChildren(chunkFailed("settings general", mo.e, load, offline));
        return;
      }
      const plan: PlanInfo = { detected: r.value.settings?.["cloudflare_plan_detected"] === "free" ? "free" : r.value.settings?.["cloudflare_plan_detected"] === "paid" ? "paid" : undefined, plans: r.value.plans };
      const canEdit = PERMISSION_ROLES["settings.manage"].includes(role);
      // Discard draws the form again from the saved values (settings-savebar.ts).
      const draw = (v: Values): void => {
        content.replaceChildren(generalForm(api, me, v, offline, mo.m.image, canEdit, names, plan, icons, mo.m));
        mo.m.mountJump(content.firstElementChild as HTMLElement, content.parentElement);
      };
      followDiscard(content, draw);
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

function generalForm(api: Api, me: Me, initial: Values, offline: () => boolean, img: ImageParts, canEdit: boolean, zones: () => Promise<readonly string[]>, plan: PlanInfo, icons: Icons, m: More): HTMLElement {
  const c = makeCtx(api, me, initial, offline, img, canEdit, plan, icons);
  const { base, cur, field, toggle, setError, status, save } = c;
  const s = sitePart(c);
  const { icon, logo, logoDark, social, tz, tzNote, showTzNote, tzAnon, per, text, area } = s;
  const lim = m.limitsPart(c);
  const { capField, fileMaxField } = lim;
  const pl = m.planPart(c);
  // The Comments switch lives in Settings > Comments; General points there.
  const commentsLink = h("div", { class: "field" }, h("a", { class: "linkbtn", href: "/admin/settings/comments" }, t("admin.settings.comments_link")));
  const { anon, paintClean } = m.anonPart(c);
  const lg = m.langPart(c);
  const { select, multi, others, rows, showOthers } = lg;
  const p: Parts = { cap: lim.cap, fileMax: lim.fileMax, planSel: pl.planSel, paintPlan: pl.paintPlan, multi, showOthers, anon, tz, showTzNote, showUsage: lim.showUsage, iconBeside: s.iconBeside, paintClean };
  m.anonAsk(c, p);
  const bar = saveBar(save, status, () => base);
  // Unreadable text in the cap field reads as "" like an empty field; it still counts as an edit, so Save can say why it refuses.
  c.dirty = (): Key[] => KEYS.filter((k) => !same(cur[k], base[k]) || (k === "upload_daily_bytes" && lim.cap.validity.badInput) || (k === "media_file_max_bytes" && lim.fileMax.validity.badInput));
  c.refresh = (): void => {
    save.disabled = c.saving || offline() || !canEdit || c.dirty().length === 0;
    bar.sync(c.dirty().length > 0, c.saving);
    const locked = c.saving || offline() || !canEdit;
    multi.box.disabled = locked;
    anon.box.disabled = locked;
    for (const r of rows) r.cb.disabled = locked;
    for (const b of [icon.choose, logo.choose, logoDark.choose, social.choose]) if (b) b.disabled = c.saving || offline();
    for (const b of c.askButtons) b.disabled = c.saving;
  };

  // Fields that pair in two columns on wide screens (docs/design.md, "Admin settings layout").
  const half = (el: HTMLElement): HTMLElement => {
    el.classList.add("half");
    return el;
  };
  const form = h(
    "form",
    { class: "opts", novalidate: true, "aria-labelledby": "set-general", "data-hold": "" },
    h(
      "section",
      { class: "sec cols" },
      h("h2", { id: "set-general" }, t("admin.settings.general")),
      field("site_title", t("admin.settings.title"), t("admin.settings.title_hint"), text("site_title", t("admin.settings.title_default")), { help: { text: t("admin.settings.help_site_title"), guide: "site" } }),
      field("site_description", t("admin.settings.description"), t("admin.settings.description_hint"), area("site_description", ""), { help: { text: t("admin.settings.help_site_description"), guide: "site" } }),
      field("site_footer", t("admin.settings.footer"), t("admin.settings.footer_hint"), area("site_footer", "")),
      field("site_icon", t("admin.settings.icon"), t("admin.settings.icon_hint"), icon.input, { help: { text: t("admin.settings.help_site_icon"), guide: "site" }, ...(icon.choose && { beside: icon.choose }), below: icon.below }),
      field("site_logo", t("admin.settings.logo"), t("admin.settings.logo_hint"), logo.input, { help: { text: t("admin.settings.help_site_logo"), guide: "site" }, ...(logo.choose && { beside: logo.choose }), below: logo.below }),
      field("site_logo_dark", t("admin.settings.logo_dark"), t("admin.settings.logo_dark_hint"), logoDark.input, { ...(logoDark.choose && { beside: logoDark.choose }), below: logoDark.below }),
      field("site_image", t("admin.settings.image"), t("admin.settings.image_hint"), social.input, { help: { text: t("admin.settings.help_site_image"), guide: "site" }, ...(social.choose && { beside: social.choose }), below: social.below }),
      half(field("site_per_page", t("admin.settings.per_page"), t("admin.settings.per_page_hint", { max: MAX_PER_PAGE }), per, { help: { text: t("admin.settings.help_site_per_page"), guide: "site" } })),
      half(field("site_timezone", t("admin.settings.timezone"), t("admin.settings.timezone_hint"), tz, { help: { text: t("admin.settings.help_site_timezone") }, below: h("div", {}, tzAnon, tzNote) })),
      commentsLink,
      half(capField),
      half(fileMaxField),
    ),
    h(
      "section",
      { class: "sec cols", "aria-labelledby": "set-language" },
      h("h3", { class: "grp", id: "set-language" }, t("admin.settings.section_lang")),
      half(field("site_lang", t("admin.settings.lang"), t("admin.settings.lang_hint"), select, { help: { text: t("admin.settings.help_site_lang"), guide: "translate" } })),
      multi.field,
      others,
    ),
    h("section", { class: "sec cols", "aria-labelledby": "set-cf" }, h("h3", { class: "grp", id: "set-cf" }, t("admin.settings.section_cf")), pl.planField),
    h("section", { class: "sec cols", "aria-labelledby": "set-privacy" }, h("h3", { class: "grp", id: "set-privacy" }, t("admin.settings.section_privacy")), anon.field),
    bar.el,
  );
  showOthers();
  showTzNote();
  void paintClean();
  c.idle();
  // A value stored before the rule existed (an old dump) is named at once, so the owner sees why
  // the site ignores it; Save still works for every other field.
  for (const k of IMAGE_KEYS) setError(k, img.imageError(initial[k]));

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    // The anonymity question is a form of its own inside this one.
    if (e.target !== form) return;
    // An open question is answered first: Enter in a field must not start a second save beside it.
    if (c.saving || offline() || c.asking) return;
    void submit();
  });

  const submit = m.savePart(c, p);
  // The question is about the form as it was: any further edit withdraws it (the anonymity switch opens its own).
  // A text field's `change` is no new edit: it comes as the focus leaves, also when the question takes it to show a refusal.
  const again = (e: Event): boolean => e.type === "change" && (e.target as Element).matches("textarea, input:not([type=checkbox])");
  for (const ev of ["input", "change"]) form.addEventListener(ev, (e) => e.target !== anon.box && !again(e) && !(e.target as Element).closest(".confirm") && c.closeAsk(false));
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
    // A list that cannot be drawn leaves the stored zone alone in the field; the form stays.
    void zones().then((n) => s.fill(n)).catch((e: unknown) => console.error("admin: the time zone list failed to draw", e));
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
