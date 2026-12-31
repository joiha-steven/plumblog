/** Choosing the file, and reading it. */
import { h } from "../dom";
import { num, t } from "../i18n";
import { failed } from "../ui";
import { askOver, bar, button, fileButton, heading, hint, section, type View } from "./parts";
import type { Session, Stage } from "./session";

/** Stops the last `takeDrops`: a screen that is left without a word is not told. */
let letGo = (): void => undefined;
/** Files dropped anywhere on the screen, and none that would make the browser leave it. Returns what stops it. */
function takeDrops(el: HTMLElement, chosen: (file: File) => void): () => void {
  letGo();
  const claim = (e: DragEvent): void => {
    if (!el.isConnected) return stop();
    if (!e.dataTransfer?.types.includes("Files")) return;
    e.preventDefault();
    const file = e.type === "drop" ? e.dataTransfer.files[0] : undefined;
    if (file) chosen(file);
  };
  const stop = (): void => {
    document.removeEventListener("dragover", claim);
    document.removeEventListener("drop", claim);
  };
  document.addEventListener("dragover", claim);
  document.addEventListener("drop", claim);
  return (letGo = stop);
}

export function chooseView(s: Session): View {
  const chosen = (file: File): void => void s.choose(file);
  const fault = h("div", { class: "imp-stack", role: "alert" });
  const lead = h("div", { class: "imp-stack" });
  const row = h("div", { class: "btn-row" });
  const el = section("imp-file", t("admin.import.choose"), fault, lead, row, h("p", { class: "hint imp-drop" }, t("admin.import.drop")), hint(t("admin.import.private")));
  let drawn: unknown;
  const update = (): void => {
    if (s.stage.at !== "choose") return;
    const why = s.stage.fault;
    fault.replaceChildren(...(why === null ? [] : ["api" in why ? failed(why.api, () => s.back()) : h("p", { class: "err" }, why.text)]));
    const now = s.saved ? `${s.saved.done} ${s.saved.total}` : "";
    if (now === drawn) return;
    drawn = now;
    const pick = fileButton(s.saved ? t("admin.import.choose_same") : t("admin.import.choose"), chosen);
    lead.replaceChildren(...(s.saved ? [h("p", {}, t("admin.import.saved", { done: num(s.saved.done), total: num(s.saved.total) })), hint(t("admin.import.saved_hint"))] : [h("p", {}, t("admin.import.how"))]));
    row.replaceChildren(pick.button, pick.input, ...(s.saved ? [button(t("admin.import.over"), (at) => askOver(at, () => void s.startOver()))] : []));
    // Start over was pressed in this very row.
    if (s.forgot && el.isConnected) el.querySelector<HTMLElement>("h3")?.focus();
  };
  update();
  return { el, update, say: () => (s.forgot ? t("admin.import.forgot") : ""), gone: takeDrops(el, chosen) };
}

const PARTS: Record<Extract<Stage, { at: "reading" }>["part"], () => string> = {
  look: () => t("admin.import.looking"),
  read: () => t("admin.import.reading"),
  convert: () => t("admin.import.checking"),
};

export function readingView(s: Session): View {
  const title = heading("imp-reading", "");
  const track = bar(t("admin.import.reading"));
  const el = h("section", { class: "sec cols", "aria-labelledby": "imp-reading" }, title, track.el, h("div", { class: "btn-row" }, button(t("admin.common.cancel"), () => s.back())));
  const update = (): void => {
    if (s.stage.at !== "reading") return;
    const { part, done, total } = s.stage;
    const text = PARTS[part]();
    if (title.textContent !== text) title.textContent = text;
    // Two passes over the file, one after the other: one bar for both, so it never goes back.
    track.set(((part === "convert" ? 1 : 0) + (part === "look" || !total ? 0 : done / total)) / 2);
  };
  update();
  return { el, update };
}
