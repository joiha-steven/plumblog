/** After the import: what was made, and what needs a look. */
import { h } from "../dom";
import { num, t } from "../i18n";
import { HREF } from "../router";
import { toast } from "../ui";
import { ask, button, groups, hint, section, type View } from "./parts";
import { table } from "./report";
import type { Session, Stage } from "./session";

export function endingView(s: Session, { end, report }: Extract<Stage, { at: "end" }>): View {
  const { made, here, left, sections, comments, cut, aside } = report;
  const sum = [t("admin.import.made", { count: made }), ...(here ? [t("admin.import.n_here", { count: num(here) })] : []), ...(left ? [t("admin.import.n_left", { count: num(left) })] : [])].join(" \u00b7 ");
  const copy = button(t("admin.import.copy"), async () => {
    try {
      await navigator.clipboard.writeText(table(end, false));
      s.taken();
      toast(t("admin.import.copied"));
    } catch (e) {
      console.error("import: the clipboard refused the list", e instanceof Error ? e.name : "");
      toast(t("admin.import.copy_failed"), 5000);
    }
  });
  const save = button(t("admin.import.download"), () => {
    const href = URL.createObjectURL(new Blob([table(end, true)], { type: "text/csv" }));
    const link = h("a", { href, download: "wordpress-import.csv" });
    link.click();
    // Not at once: Safari reads it a moment later.
    setTimeout(() => URL.revokeObjectURL(href), 60_000);
    s.taken();
  });
  const another = button(t("admin.import.another"), (at) => {
    if (sections.length && s.stage.at === "end" && !s.stage.taken) ask(at, t("admin.import.another"), t("admin.import.list_note"), t("admin.import.another"), () => s.back());
    else s.back();
  });
  const el = h(
    "div",
    {},
    section(
      "imp-end",
      t("admin.import.end"),
      h("p", { class: "imp-sum" }, sum),
      hint(t("admin.import.pictures")),
      ...(end.cleared ? [] : [hint(t("admin.import.not_cleared"))]),
      h("div", { class: "btn-row" }, h("a", { class: "btn primary", href: HREF.posts }, t("admin.import.see")), another),
    ),
    section(
      "imp-check",
      sections.length || cut ? t("admin.import.check") : comments || aside ? t("admin.import.stays") : t("admin.import.all_good"),
      ...(cut ? [h("p", { class: "imp-warn" }, t("admin.import.cut_note"))] : []),
      ...groups(report),
      ...(comments ? [hint(t("admin.import.comments", { count: comments }))] : []),
      ...(sections.length ? [hint(t("admin.import.list_note")), h("div", { class: "btn-row" }, copy, save)] : []),
    ),
  );
  return { el, update: () => undefined };
}
