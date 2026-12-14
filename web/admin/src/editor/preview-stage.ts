/** The preview's stage: the frames laid out for the chosen size, and the note that replaces them. */
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { type Device, type Place, WIDTH, scaleFor } from "./preview-logic";

/** The plain note that stands in for the page: offline, or a failure with Try again. */
function previewNote(k: "offline" | "error", retry: () => void): HTMLElement {
  const off = k === "offline";
  return h(
    "div",
    { class: "pv-note" },
    h(
      "div",
      { class: "empty full", role: off ? "status" : "alert" },
      icon(off ? "offline" : "eye"),
      h("strong", {}, off ? t("admin.editor.preview_offline_title") : t("admin.editor.preview_error_title")),
      h("span", {}, off ? t("admin.editor.preview_offline_hint") : t("admin.editor.preview_error_hint")),
      off ? null : h("button", { type: "button", class: "btn", onclick: retry }, t("admin.state.retry")),
    ),
  );
}

export function createStage() {
  const view = h("div", { class: "pv-view" });
  /** The scale of a device shown smaller than it is, in the corner. */
  const zoom = h("span", { class: "pv-zoom", hidden: true });
  const el = h("div", { class: "pv-stage" }, view, zoom);
  let scale = 1;
  const note = () => el.querySelector<HTMLElement>(":scope > .pv-note");
  const noteHasFocus = () => note()?.contains(document.activeElement) ?? false;
  /** Lays the stage out for the size: the frame's width and the scale that fits the pane. */
  const fit = (device: Device) => {
    const avail = el.clientWidth;
    scale = scaleFor(avail, device);
    el.style.setProperty("--pv-w", device === "fit" ? (avail ? `${avail}px` : "100%") : `${WIDTH[device]}px`);
    el.style.setProperty("--pv-s", String(scale));
    zoom.hidden = scale >= 1;
    zoom.textContent = t("admin.editor.preview_zoom", { n: Math.round(scale * 100) });
  };
  /** Puts the note where the page was; focus in an older note (its Try again) goes to the new one. */
  const showNote = (k: "offline" | "error", retry: () => void, fallback: () => HTMLElement | null | undefined) => {
    const focused = noteHasFocus();
    const n = previewNote(k, retry);
    note()?.remove();
    view.hidden = true;
    el.append(n);
    // Try again pressed and failed again: focus goes to the new note's button (the offline note
    // has none: the pressed mode button), never to the page.
    if (focused) (n.querySelector("button") ?? fallback())?.focus();
  };
  /** The page is back: the note goes, and focus in it moves to the frame, never drops to the body. */
  const showPage = (frame: HTMLElement) => {
    const focused = noteHasFocus();
    note()?.remove();
    view.hidden = false;
    if (focused) frame.focus();
  };
  /** A screen height, in the frame's own pixels from its top. */
  const toFrame = (p: Place) => ({ line: p.line, at: Math.max(0, (p.y - view.getBoundingClientRect().top) / scale), see: p.see });
  return { el, view, fit, showNote, showPage, toFrame };
}
