/** What the import would do, before anything is written. */
import { h } from "../dom";
import { lang, t } from "../i18n";
import type { Keep, Plan } from "../import/plan.ts";
import { button, groups, hint, section, type View } from "./parts";
import { planReport } from "./report";
import type { Preview, Session } from "./session";

const languageName = (code: string): string => {
  try {
    const name = new Intl.DisplayNames([lang()], { type: "language" }).of(code) ?? code;
    // It stands inside a sentence. Only English writes a language with a capital there.
    return lang() === "en" ? name : name.charAt(0).toLocaleLowerCase(lang()) + name.slice(1);
  } catch {
    // Whatever the file claims to be written in.
    return code;
  }
};
const base = (code: string): string => (code.toLowerCase().split(/[-_]/)[0] ?? "");

/** The parts of a plan that can be left out, as far as this file has any. */
const has: Record<keyof Keep, (p: Plan) => boolean> = {
  drafts: (p) => p.items.some((i) => i.already === null && i.status === "draft"),
  pages: (p) => p.items.some((i) => i.already === null && i.kind === "page"),
  redirects: (p) => redirectsOf(p) > 0,
};
const redirectsOf = (p: Plan): number => p.redirects.length + p.items.reduce((n, i) => n + i.redirects.length, 0);

type Part = [number, (count: number) => string];
const said = (parts: Part[]): string => parts.flatMap(([n, say]) => (n ? [say(n)] : [])).join(" \u00b7 ");
/** Each post counts once: a draft is a draft, whatever else it is. */
function postsOf(p: Plan): Part[] {
  const fresh = p.items.filter((i) => i.already === null);
  const live = (kind: string): number => fresh.filter((i) => i.kind === kind && i.status !== "draft").length;
  return [
    [live("post"), (count) => t("admin.import.n_posts", { count })],
    [live("page"), (count) => t("admin.import.n_pages", { count })],
    [fresh.filter((i) => i.status === "draft").length, (count) => t("admin.import.n_drafts", { count })],
  ];
}
const contents = (p: Plan): string =>
  said([
    ...postsOf(p),
    [p.tags.filter((x) => x.id === null).length, (count) => t("admin.import.n_tags", { count })],
    [redirectsOf(p), (count) => t("admin.import.n_redirects", { count })],
  ]);

function notes({ facts, plan, whole }: Preview): HTMLElement[] {
  const free = facts.site.plan !== "paid";
  const other = whole.language && base(whole.language) !== base(facts.site.lang);
  return [
    ...(whole.end ? [h("p", { class: "imp-warn" }, t("admin.import.cut_note"))] : []),
    ...(other ? [h("p", { class: "imp-warn" }, t("admin.import.lang_note", { there: languageName(whole.language), here: languageName(facts.site.lang) }))] : []),
    ...(plan.counts.published ? [hint(t("admin.import.public"))] : []),
    ...(plan.events.webhook ? [hint(t("admin.import.webhooks", { count: plan.events.webhook }))] : []),
    ...(free && plan.rows.days > 1 ? [hint(t("admin.import.days", { count: plan.rows.days }))] : []),
    hint(t("admin.import.pictures")),
    hint(t("admin.import.lost")),
    ...(plan.counts.comments ? [hint(t("admin.import.comments", { count: plan.counts.comments }))] : []),
  ];
}

function choice(s: Session, key: keyof Keep, on: boolean, label: string, text: string): HTMLElement {
  const id = `imp-keep-${key}`;
  const box = h("input", { class: "sw", type: "checkbox", role: "switch", id, "aria-describedby": `${id}-hint` });
  box.checked = on;
  box.addEventListener("change", () => s.keep({ [key]: box.checked }));
  return h("div", { class: "field" }, h("div", { class: "lab between" }, h("div", { class: "lab" }, h("label", { class: "opt", for: id }, label)), h("label", { class: "sw-hit", for: id }, box)), h("span", { class: "hint", id: `${id}-hint` }, text));
}

export function previewView(s: Session, stage: Preview): View {
  const { whole, facts } = stage;
  const count = h("p", { class: "imp-sum", role: "status" });
  const note = h("div", { class: "imp-stack" });
  const go = h("button", { class: "btn primary", type: "button", onclick: () => void s.start() });
  const row = h("div", { class: "btn-row" }, go, button(t("admin.import.other_file"), () => s.back()));
  const first = section("imp-preview", t("admin.import.preview"), h("p", {}, facts.posts ? t("admin.import.safe_n", { count: facts.posts }) : t("admin.import.safe")), count, note);
  const texts: [keyof Keep, string, string][] = [
    ["drafts", t("admin.import.keep_drafts"), t("admin.import.keep_drafts_hint")],
    ["pages", t("admin.import.keep_pages"), t("admin.import.keep_pages_hint")],
    ["redirects", t("admin.import.keep_redirects"), t("admin.import.keep_redirects_hint")],
  ];
  const choices = texts.filter(([key]) => has[key](whole)).map(([key, label, text]) => choice(s, key, stage.keep[key], label, text));
  const differs = h("div", { class: "imp-stack" });
  const look = section("imp-differs", t("admin.import.differs"), differs);
  const el = h("div", {}, first, choices.length ? section("imp-keep", t("admin.import.keep"), ...choices, row) : null);
  // The button comes after everything it depends on.
  if (!choices.length) first.append(row);
  const all = said(postsOf(whole));
  let drawn: Plan | null = null;
  const update = (): void => {
    if (s.stage.at !== "preview" || s.stage.plan === drawn) return;
    const { plan } = s.stage;
    drawn = plan;
    const fresh = plan.items.filter((i) => i.already === null).length;
    count.textContent = fresh ? contents(plan) : all ? t("admin.import.all_off", { what: all }) : t("admin.import.nothing");
    note.replaceChildren(...(fresh ? notes(s.stage) : []));
    go.hidden = !fresh;
    go.textContent = t("admin.import.go", { count: fresh });
    const list = groups(planReport(plan));
    differs.replaceChildren(...list);
    // Out of the page, not hidden: the section before it then ends without a line.
    if (list.length) el.append(look);
    else look.remove();
  };
  update();
  return { el, update };
}
