/**
 * The bar between writing and preview in split: drag it, or move it with the arrow keys; a double
 * click makes the halves even. The writing column's share is remembered per user.
 */
import { h } from "../dom";
import { t } from "../i18n";
import { splitWidth } from "./preview-logic";
import { loadPrefs, savePrefs } from "./preview";

/** How far one arrow key moves the bar, as a share of the screen; with Shift, five times that. */
const STEP = 0.02;

export function createDivider(body: () => HTMLElement, user: number) {
  let share = loadPrefs(user).split;
  const el = h("div", { class: "ed-divider", role: "separator", tabindex: "0", "aria-orientation": "vertical", "aria-label": t("admin.editor.divider"), title: t("admin.editor.divider_tip") });
  const total = () => body().clientWidth;
  /** Right to left, the writing column is on the right: the bar and its arrows are mirrored. */
  const rtl = () => body().closest("[dir]")?.getAttribute("dir") === "rtl";
  const percent = (px: number) => String(Math.round((px / total()) * 100));
  /** Lays the columns out for the share, inside both minimums, and says where the bar is. */
  const apply = () => {
    const w = total();
    if (!w) return;
    const px = splitWidth(share, w);
    body().style.setProperty("--ed-w", `${px}px`);
    el.setAttribute("aria-valuenow", percent(px));
    el.setAttribute("aria-valuemin", percent(splitWidth(0, w)));
    el.setAttribute("aria-valuemax", percent(splitWidth(1, w)));
  };
  /** Moves the bar; what a minimum refused is not remembered. */
  const move = (next: number) => {
    const w = total();
    share = w ? splitWidth(next, w) / w : next;
    apply();
  };
  const keep = () => savePrefs(user, { split: share });

  el.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    el.focus({ preventScroll: true });
    el.setPointerCapture?.(e.pointerId);
    const box = body().getBoundingClientRect();
    body().classList.add("dragging");
    const drag = (m: PointerEvent) => move((rtl() ? box.right - m.clientX : m.clientX - box.left) / total());
    const stop = () => {
      body().classList.remove("dragging");
      el.removeEventListener("pointermove", drag);
      el.removeEventListener("lostpointercapture", stop);
      el.removeEventListener("pointerup", stop);
      keep();
    };
    el.addEventListener("pointermove", drag);
    el.addEventListener("pointerup", stop);
    el.addEventListener("lostpointercapture", stop);
  });
  el.addEventListener("dblclick", () => {
    share = 0.5;
    apply();
    keep();
  });
  el.addEventListener("keydown", (e) => {
    const step = e.shiftKey ? STEP * 5 : STEP;
    const [less, more] = rtl() ? ["ArrowRight", "ArrowLeft"] : ["ArrowLeft", "ArrowRight"];
    const next = e.key === less ? share - step : e.key === more ? share + step : e.key === "Home" ? 0 : e.key === "End" ? 1 : undefined;
    if (next === undefined) return;
    e.preventDefault();
    move(next);
    keep();
  });
  return { el, apply };
}
