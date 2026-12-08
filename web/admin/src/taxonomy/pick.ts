/**
 * The merge target: type to filter, accent-insensitive, the source left out. A seam for the
 * editor's tag combobox (editor-fields work): when that lands, `picker` becomes a call to it with
 * the same contract (an element, the chosen item, a change callback).
 */

import type { Api, ApiError } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { limitText } from "../ui";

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
  // One page request at a time, shared by every search waiting on it, so no page is added twice.
  let page: Promise<ApiError | undefined> | undefined;
  const next = (): Promise<ApiError | undefined> =>
    (page ??= (async () => {
      const qs = new URLSearchParams({ limit: "100" });
      if (cursor) qs.set("cursor", cursor);
      const r = await api.call<Record<string, unknown> & { next_cursor: string | null }>("GET", `${base}?${qs}`);
      if (!r.ok) return r.error;
      all.push(...(r.value[key] as Record<string, unknown>[]).map(toItem));
      cursor = r.value.next_cursor;
      return undefined;
    })().finally(() => (page = undefined)));
  return async (q: string, skip: number): Promise<{ hits: Item[]; failed?: ApiError | undefined }> => {
    const want = fold(q.trim());
    const hits = (): Item[] => all.filter((x) => x.id !== skip && fold(x.label).includes(want)).slice(0, SHOW);
    while (hits().length < SHOW && cursor !== null) {
      const failed = await next();
      if (failed) {
        console.error(`admin ${key}: merge targets failed: ${failed.code} (${failed.status})`);
        return { hits: hits(), failed };
      }
    }
    return { hits: hits() };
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
    note.textContent = r.failed ? (r.failed.code === "network" || !r.failed.status ? t("admin.state.network_title") : r.failed.status === 403 ? t("admin.taxa.merge_denied") : (limitText(r.failed) ?? t("admin.state.error_title"))) : hits.length ? "" : t("admin.taxa.pick_none");
    mark();
  };
  input.addEventListener("input", () => void run());
  input.addEventListener("keydown", (e) => {
    // While an input method composes, Enter and the arrows work its candidates, not our list.
    if (e.isComposing || e.keyCode === 229) return;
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
