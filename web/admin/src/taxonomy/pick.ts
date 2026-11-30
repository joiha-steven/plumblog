/**
 * The merge target: type to filter, accent-insensitive, the source left out. A seam for the
 * editor's tag combobox (editor-fields work): when that lands, `picker` becomes a call to it with
 * the same contract (an element, the chosen item, a change callback).
 */

import type { Api } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";

export interface Item {
  id: number;
  slug: string;
  label: string;
}

/** Lowercase, marks dropped, d-stroke as d: "Da Lat" with its marks matches "da lat". */
export const fold = (s: string): string =>
  s
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[\u0111\u0110]/g, "d")
    .toLowerCase();

const SHOW = 8;

/**
 * Every item, a page at a time, read only as far as the typing needs: the first 8 matches, or
 * the end of the list. The pages stay for the popover's life.
 */
function source(api: Api, base: string, key: "tags" | "series", toItem: (r: Record<string, unknown>) => Item) {
  const all: Item[] = [];
  let cursor: string | null | undefined;
  return async (q: string, skip: number): Promise<{ hits: Item[]; failed: boolean }> => {
    const want = fold(q.trim());
    const hits = (): Item[] => all.filter((x) => x.id !== skip && fold(x.label).includes(want)).slice(0, SHOW);
    while (hits().length < SHOW && cursor !== null) {
      const qs = new URLSearchParams({ limit: "100" });
      if (cursor) qs.set("cursor", cursor);
      const r = await api.call<Record<string, unknown> & { next_cursor: string | null }>("GET", `${base}?${qs}`);
      if (!r.ok) {
        console.error(`admin ${key}: merge targets failed: ${r.error.code} (${r.error.status})`);
        return { hits: hits(), failed: true };
      }
      all.push(...(r.value[key] as Record<string, unknown>[]).map(toItem));
      cursor = r.value.next_cursor;
    }
    return { hits: hits(), failed: false };
  };
}

export function picker(api: Api, key: "tags" | "series", skip: number, show: (x: Item) => string, toItem: (r: Record<string, unknown>) => Item, change: (x: Item | null) => void): HTMLElement {
  const find = source(api, `/api/v1/${key}`, key, toItem);
  const list = h("div", { class: "nav", role: "listbox", id: "tx-into-list" });
  const note = h("p", { class: "hint", role: "status" });
  const input = h("input", { class: "input", id: "tx-into", role: "combobox", autocomplete: "off", "aria-autocomplete": "list", "aria-controls": "tx-into-list", "aria-expanded": "false" });
  let hits: Item[] = [];
  let at = -1;
  let seq = 0;
  const mark = (): void => {
    [...list.children].forEach((el, i) => el.setAttribute("aria-selected", String(i === at)));
    if (at >= 0) input.setAttribute("aria-activedescendant", `tx-opt-${at}`);
    else input.removeAttribute("aria-activedescendant");
  };
  const choose = (x: Item): void => {
    input.value = show(x);
    hits = [];
    list.replaceChildren();
    input.setAttribute("aria-expanded", "false");
    change(x);
  };
  const run = async (): Promise<void> => {
    const mine = ++seq;
    change(null);
    const r = await find(input.value, skip);
    if (mine !== seq) return;
    hits = r.hits;
    at = hits.length ? 0 : -1;
    list.replaceChildren(...hits.map((x, i) => h("a", { id: `tx-opt-${i}`, role: "option", href: "#", onclick: (e: Event) => (e.preventDefault(), choose(x)) }, h("span", { class: "lbl" }, show(x)))));
    input.setAttribute("aria-expanded", String(hits.length > 0));
    note.textContent = r.failed ? t("admin.state.network_title") : hits.length ? "" : t("admin.taxa.pick_none");
    mark();
  };
  input.addEventListener("input", () => void run());
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (hits.length) at = (at + (e.key === "ArrowDown" ? 1 : hits.length - 1)) % hits.length;
      mark();
    } else if (e.key === "Enter" && at >= 0 && hits[at]) {
      e.preventDefault();
      choose(hits[at] as Item);
    }
  });
  void run();
  return h("div", { class: "field" }, h("label", { for: "tx-into" }, t("admin.taxa.merge_into")), input, list, note);
}
