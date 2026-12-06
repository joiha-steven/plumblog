import type { Api } from "./api/client";
import { h } from "./dom";
import { getOnce } from "./early";
import { icon } from "./icons";
import { t } from "./i18n";
import { HREF } from "./router";
import { type Step, readSaved, writeSaved } from "./onboarding-state";
// The sidebar data comes in as `nav` (the Posts list already holds it): importing sidenav here would
// split it into a shell chunk of its own (+~900 B gzip on every page).
import type { currentCounts, onNavData } from "./sidenav";

/** Where the guides live: the repo's `guides/` folder on GitHub (the Worker serves no docs pages). */
const GUIDES = "https://github.com/joiha-steven/plumblog/blob/main/guides/";

/** Text where `...` marks code (`blog backup`), as the locale files write it for the terminal too. */
const rich = (text: string): (HTMLElement | string)[] => text.split("`").map((p, i) => (i % 2 ? h("code", {}, p) : p)).filter((p) => p !== "");

/**
 * What a new owner sees first, on the Posts screen: six steps to get going. The first three are
 * done by what the site already holds (a title, a language, a post); the rest cannot be seen from
 * here, so they stay until the owner dismisses them. Each step can be dismissed, and the list goes
 * away once every step is done or dismissed, or when the owner hides it.
 */
export function onboarding(api: Api, o: { user: number; newPost: () => HTMLElement; nav: { counts: typeof currentCounts; onData: typeof onNavData }; afterHide: () => void }): { el: HTMLElement; ready: Promise<void>; live: () => void } {
  const root = h("section", { class: "onb", "aria-labelledby": "onb-h" });
  root.hidden = true;
  let saved = readSaved(o.user);
  let site = false;
  let lang = false;
  let known = false;

  /** The control that has focus, named so the rebuilt card can give it back. */
  const focusKey = (): string | null => {
    const a = document.activeElement;
    return a && root.contains(a) ? (a as HTMLElement).dataset["fk"] ?? null : null;
  };
  const refocus = (key: string | null): void => {
    if (key === null) return;
    root.querySelector<HTMLElement>(`[data-fk="${key}"]`)?.focus();
  };

  const paint = (focus: string | null = focusKey()): void => {
    if (!known || saved.hidden) {
      root.hidden = true;
      return;
    }
    const counts = o.nav.counts();
    const post = counts ? counts.draft + counts.scheduled + counts.published > 0 : false;
    const done: Record<Step, boolean> = { site, lang, post, domain: false, mcp: false, backup: false };
    const rows: { step: Step; title: string; hint: (HTMLElement | string)[]; act: HTMLElement }[] = [
      { step: "site", title: t("admin.onboarding.site"), hint: [t("admin.onboarding.site_hint")], act: link(HREF.settings, t("admin.onboarding.site_act")) },
      { step: "lang", title: t("admin.onboarding.lang"), hint: [t("admin.onboarding.lang_hint")], act: link(HREF.settings, t("admin.onboarding.lang_act")) },
      { step: "post", title: t("admin.onboarding.post"), hint: [t("admin.onboarding.post_hint")], act: o.newPost() },
      { step: "domain", title: t("admin.onboarding.domain"), hint: [t("admin.onboarding.domain_hint")], act: guide("setup", t("admin.onboarding.guide")) },
      { step: "mcp", title: t("admin.onboarding.mcp"), hint: [t("admin.onboarding.mcp_hint")], act: guide("connect", t("admin.onboarding.guide")) },
      { step: "backup", title: t("admin.onboarding.backup"), hint: rich(t("admin.onboarding.backup_hint")), act: guide("backup", t("admin.onboarding.guide")) },
    ];
    const open = rows.filter((r) => !done[r.step] && !saved.skipped.includes(r.step));
    if (open.length === 0) {
      // Everything is done or dismissed: stop for good, so Posts no longer loads this chunk or reads settings for it.
      saved = { ...saved, hidden: true };
      writeSaved(o.user, saved);
      root.hidden = true;
      return;
    }
    const finished = rows.filter((r) => done[r.step]).length;
    const list = h(
      "ol",
      { class: "onb-list" },
      ...rows
        .filter((r) => done[r.step] || !saved.skipped.includes(r.step))
        .map((r) => {
          const ok = done[r.step];
          return h(
            "li",
            { class: ok ? "onb-step done" : "onb-step" },
            h("span", { class: "onb-mark", "aria-hidden": "true" }, ok ? icon("check") : null),
            h("div", { class: "onb-text" }, h("strong", {}, r.title, ok ? h("span", { class: "sr" }, " ") : null, ok ? h("span", { class: "sr" }, t("admin.onboarding.done")) : null), h("span", { class: "hint" }, ...r.hint)),
            ok
              ? null
              : h(
                  "div",
                  { class: "onb-act" },
                  r.act,
                  h("button", { class: "ib sm", type: "button", "aria-label": t("admin.onboarding.skip_step", { step: r.title }), title: t("admin.onboarding.skip"), onclick: () => skip(r.step), "data-fk": `skip:${r.step}` }, icon("close")),
                ),
          );
        }),
    );
    root.replaceChildren(
      h(
        "div",
        { class: "onb-head" },
        h("h2", { id: "onb-h", tabindex: "-1", "data-fk": "title" }, t("admin.onboarding.title")),
        h("span", { class: "hint" }, t("admin.onboarding.count", { done: String(finished), total: String(rows.length) })),
        h("button", { class: "linkbtn", type: "button", onclick: hide, "data-fk": "hide" }, t("admin.onboarding.hide")),
      ),
      h("p", { class: "hint" }, t("admin.onboarding.intro")),
      list,
    );
    root.hidden = false;
    refocus(focus);
  };

  const link = (href: string, text: string): HTMLElement => h("a", { class: "btn", href }, text);
  const guide = (name: string, text: string): HTMLElement => h("a", { class: "btn", href: `${GUIDES}${name}.md`, target: "_blank", rel: "noopener" }, text);
  const skip = (step: Step): void => {
    // Focus moves to the next step's dismiss button, else the title: the button it was on is gone.
    const next = root.querySelectorAll<HTMLElement>(".onb-act button.ib");
    const at = [...next].findIndex((b) => b.dataset["fk"] === `skip:${step}`);
    const after = next[at + 1]?.dataset["fk"] ?? "title";
    saved = { ...saved, skipped: [...new Set([...saved.skipped, step])] };
    writeSaved(o.user, saved);
    paint(after);
    if (root.hidden) o.afterHide();
  };
  const hide = (): void => {
    saved = { ...saved, hidden: true };
    writeSaved(o.user, saved);
    paint();
    o.afterHide();
  };

  // `ready`: the card is drawn as it will first show (settings read, post count known), so the list can
  // place it in the same frame as its first rows and nothing moves. It settles on a failed read too.
  let settle = (): void => undefined;
  const ready = new Promise<void>((r) => (settle = r));
  void getOnce<{ settings: Record<string, unknown> }>(api, "/api/v1/settings").then((r) => {
    // A writer cannot read settings: no list for them, it is the owner's first-run help.
    if (!r.ok) return settle();
    const s = r.value.settings ?? {};
    site = typeof s["site_title"] === "string" && s["site_title"].trim() !== "";
    // No row means the default language is in use (Settings shows it chosen), so the step is done.
    lang = s["site_lang"] !== "";
    known = true;
    const first = (): void => {
      paint();
      settle();
    };
    if (o.nav.counts()) first();
    else {
      // The post count arrives with the list's first page; the "post" step is drawn right from the start.
      let waiting = true;
      o.nav.onData(() => {
        if (!waiting || !o.nav.counts()) return;
        waiting = false;
        first();
      }, () => waiting);
    }
  }).catch((e: unknown) => {
    console.error("admin: reading settings for the first-run checklist failed", e);
    settle();
  });
  let living = false;
  /** Called once the card is on the page: from then on it redraws with the sidebar data. */
  const live = (): void => {
    if (living) return;
    living = true;
    o.nav.onData(() => paint(), () => root.isConnected, true);
  };
  return { el: root, ready, live };
}
