/** Settings > General: the upload limits and the Cloudflare plan. */

import { type UploadUsage } from "./api/model.gen";
import { h } from "./dom";
import { lang, t } from "./i18n";
import { type Ctx } from "./settings-general-ctx";
import type { PlanLimits } from "./settings-general-text";

/** The upload cap (with today's use) and the largest file: controls and the usage line. */
export function limitsPart(c: Ctx) {
  const { loadUsage, GIB, MAX_GIB, FILE_MIN_MB, FILE_MAX_MB } = c.tx;
  const { api, initial, plan, fields, field, save } = c;
  // No placeholder: a grey "2" read as a value. Empty means the default, and the help line says so.
  const cap = h("input", { class: "input num-f", type: "number", inputmode: "decimal", min: 0, max: MAX_GIB, step: 0.1, value: initial.upload_daily_bytes });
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
  // The plan's defaults sit in the help: the line under the field stays short.
  const upload = plan.plans ? t("admin.settings.upload_limit_hint") : t("admin.settings.upload_limit_hint_plain");
  const uploadHelp = plan.plans ? t("admin.settings.help_upload_daily_bytes", { free: String(plan.plans.free.upload_daily_bytes / GIB), paid: String(plan.plans.paid.upload_daily_bytes / GIB) }) : t("admin.settings.help_upload_daily_bytes_plain");
  const capField = field("upload_daily_bytes", t("admin.settings.upload_limit"), upload, cap, { help: { text: uploadHelp } });
  // Between the help line and the error, so an error stays last, under everything.
  fields.upload_daily_bytes.err.before(usageLine);
  // The unit right after the number, in the admin's language (Intl's short "gigabyte").
  const unitRow = h("div", { class: "with-unit" });
  cap.replaceWith(unitRow);
  unitRow.append(cap, h("span", { class: "unit" }, new Intl.NumberFormat(lang(), { style: "unit", unit: "gigabyte" }).formatToParts(1).find((p) => p.type === "unit")?.value ?? ""));
  // The largest file (uploaded in parts above 20 MB): empty is the plan's default.
  const fileMax = h("input", { class: "input num-f", type: "number", inputmode: "numeric", min: FILE_MIN_MB, max: FILE_MAX_MB, step: 1, value: initial.media_file_max_bytes });
  const fileMaxField = field("media_file_max_bytes", t("admin.settings.file_max"), t("admin.settings.file_max_hint"), fileMax, { help: { text: t("admin.settings.help_file_max_bytes") } });
  const fileRow = h("div", { class: "with-unit" });
  fileMax.replaceWith(fileRow);
  fileRow.append(fileMax, h("span", { class: "unit" }, new Intl.NumberFormat(lang(), { style: "unit", unit: "megabyte" }).formatToParts(1).find((p) => p.type === "unit")?.value ?? ""));
  return { cap, fileMax, capField, fileMaxField, showUsage, usageFailed: (): boolean => usageFailed };
}

/** The Cloudflare plan: the select, its notes and the table of limits. */
export function planPart(c: Ctx) {
  const { FREE_LIMITS_URL, PRICING_URL, rich, anonPlanNote, GIB } = c.tx;
  const { initial, plan, cur, field } = c;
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
    if (c.anonOn()) notes.push(anonPlanNote(cur.cloudflare_plan === "paid"));
    planNotes.replaceChildren(...notes);
    for (const el of planTable.querySelectorAll("[data-plan]")) el.classList.toggle("now", el.getAttribute("data-plan") === cur.cloudflare_plan);
  };
  const planField = field("cloudflare_plan", t("admin.settings.plan"), t("admin.settings.plan_hint"), planSel, { help: { text: t("admin.settings.help_cloudflare_plan") }, below: h("div", { class: "field" }, planNotes, planTable) });
  planSel.addEventListener("change", paintPlan);
  paintPlan();
  return { planSel, paintPlan, planField };
}
