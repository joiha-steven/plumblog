/**
 * The Tags screen's sections (docs/decisions: sections): the ordered "Sections" block with its
 * Up and Down keys (`GET|PUT /api/v1/tags/sections`) and the Section switch on each tag row
 * (`PATCH /api/v1/tags/{id}` with `section`). Moves and switches are announced in the live region;
 * a refused write puts the old state back and says why in words.
 */

import type { Api, ApiError } from "../api/client";
import { h } from "../dom";
import { icon } from "../icons";
import { t } from "../i18n";
import { announce, shift } from "../reorder";
import { errorHint } from "../ui";

/** crates/model MAX_SECTIONS. */
export const MAX_SECTIONS = 12;
const PATH = "/api/v1/tags/sections";

interface Sec {
  id: number;
  name: string;
}
type Wire = { sections: Sec[] };

/** What a refused sections write says. */
function words(e: ApiError): string {
  if (e.code === "network") return t("admin.state.network_title");
  if (e.code === "section.limit_reached") return t("admin.taxa.section_limit", { max: String(MAX_SECTIONS) });
  if (e.status === 403 && e.code !== "demo.read_only") return t("admin.taxa.section_denied");
  return errorHint(e);
}

/** `own`: this person may change sections (the owner); anyone else reads the list and is told so. */
export function sectionsBlock(api: Api, changed: () => void, own: boolean) {
  let list: Sec[] = [];
  let busy = false;
  const count = h("span", { class: "hint", id: "secs-count" });
  const help = h("p", { class: "hint" }, t("admin.taxa.sections_help"));
  const note = h("p", { class: "hint", id: "secs-note" });
  // In the page only while it has something to say, so the screen's own alert is the first one.
  const msg = h("p", { class: "err", role: "alert" });
  const show = (text: string): void => {
    msg.textContent = text;
    if (!msg.isConnected) note.after(msg);
  };
  // The same row system as the tag rows below (css: .rows, .row-act), so both blocks share their edges.
  const ol = h("div", { class: "rows secs-list", role: "list", "aria-labelledby": "secs-h" });
  const el = h("section", { class: "secs", "aria-labelledby": "secs-h" }, h("div", { class: "secs-head" }, h("h2", { class: "label", id: "secs-h" }, t("admin.taxa.sections")), count), help, note, ol);
  const full = (): boolean => list.length >= MAX_SECTIONS;
  const counted = (): string => t("admin.taxa.sections_count", { n: String(list.length), max: String(MAX_SECTIONS) });
  const fail = (what: string, e: ApiError): void => {
    console.error(`admin tags: ${what} failed: ${e.code} (${e.status})`);
    show(words(e));
  };

  function draw(focus?: [number, -1 | 1]): void {
    count.textContent = counted();
    note.textContent = !own ? t("admin.taxa.sections_owner") : !list.length ? t("admin.taxa.sections_empty") : full() ? t("admin.taxa.sections_full", { max: String(MAX_SECTIONS) }) : "";
    note.hidden = !note.textContent;
    ol.hidden = !list.length;
    ol.replaceChildren(
      ...list.map((s, i) => {
        const key = (d: -1 | 1) =>
          h("button", { type: "button", class: d < 0 ? "ib tall" : "ib tall edge", "data-d": String(d), disabled: !shift(list, i, d), "aria-label": d < 0 ? t("admin.taxa.section_up", { name: s.name }) : t("admin.taxa.section_down", { name: s.name }), onclick: () => void move(i, d) }, icon(d < 0 ? "chevup" : "chev"));
        const place = h("div", { class: "row-meta" }, h("span", { class: "row-date" }, String(i + 1)));
        return h("div", { class: "row-act secs-row", role: "listitem" }, h("div", { class: "row still duo tx flat" }, h("div", { class: "row-main" }, h("span", { class: "row-title" }, s.name)), place), ...(own ? [key(-1), key(1)] : []));
      }),
    );
    if (focus) {
      const li = ol.children[focus[0]];
      (li?.querySelector<HTMLElement>(`button[data-d="${focus[1]}"]:not(:disabled)`) ?? li?.querySelector<HTMLElement>("button:not(:disabled)"))?.focus();
    }
    changed();
  }

  async function move(i: number, d: -1 | 1): Promise<void> {
    const next = shift(list, i, d);
    const who = list[i];
    if (!next || !who || busy) return;
    if (!navigator.onLine) {
      show(t("admin.state.network_title"));
      return;
    }
    busy = true;
    const r = await api.call<Wire>("PUT", PATH, { ids: next.map((s) => s.id) });
    busy = false;
    if (!r.ok) return fail(`moving section ${who.id}`, r.error);
    msg.remove();
    list = r.value.sections;
    const at = list.findIndex((s) => s.id === who.id);
    draw([at, d]);
    announce(t("admin.taxa.section_moved", { name: who.name, n: String(at + 1), m: String(list.length) }));
  }

  /** Reads the sections again (after a switch, or on first draw). */
  async function load(): Promise<void> {
    const r = await api.call<Wire>("GET", PATH);
    if (!r.ok) return fail("reading sections", r.error);
    list = r.value.sections;
    draw();
  }

  /** Each tag row's Section switch: a label with visible text, so state never rests on position alone. */
  function toggle(id: number, name: string, on: boolean): HTMLLabelElement | null {
    if (!own) return null;
    const box = h("input", { class: "sw", type: "checkbox", role: "switch", "data-id": String(id), checked: on, "aria-label": t("admin.taxa.section_toggle_for", { name }) });
    box.addEventListener("change", () => {
      const want = box.checked;
      if (busy) {
        box.checked = !want;
        return;
      }
      busy = true;
      msg.remove();
      void api.call("PATCH", `/api/v1/tags/${id}`, { section: want }).then(async (r) => {
        busy = false;
        if (!r.ok) {
          box.checked = !want;
          fail(`turning section ${want ? "on" : "off"} for tag ${id}`, r.error);
          // Past the limit from another tab: show the real list again.
          if (r.error.code === "section.limit_reached") void load();
          return;
        }
        await load();
        announce(want ? t("admin.taxa.section_on", { name, count: counted() }) : t("admin.taxa.section_off", { name, count: counted() }));
      });
    });
    return h("label", { class: "sec-tog hint" }, h("span", {}, t("admin.taxa.section_toggle")), box);
  }

  /** Puts every switch under `root` in line with the list: on for sections, the rest off and locked at the limit. */
  function sync(root: ParentNode): void {
    for (const box of root.querySelectorAll<HTMLInputElement>("input.sw[data-id]")) {
      const on = list.some((s) => s.id === Number(box.dataset["id"]));
      box.checked = on;
      box.disabled = !on && full();
      if (box.disabled) box.setAttribute("aria-describedby", "secs-note");
      else box.removeAttribute("aria-describedby");
    }
  }

  // The list waits for this first read (index.ts), so the block never grows after the rows are drawn.
  const ready = load();
  return { el, toggle, sync, ready, ids: (): number[] => list.map((s) => s.id) };
}
