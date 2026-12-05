/**
 * The behaviour of the lists' search field and the texts of a search, loaded the first time the
 * field is used (or a search is in the address): the field itself is drawn by lists.ts, so the
 * shell carries only the box. Draws `admin.find.*` text, which `loadArea("find")` brings with it.
 */

import type { PostKind } from "./api/model.gen";
import { h } from "./dom";
import { icon } from "./icons";
import { t } from "./i18n";
import { empty } from "./ui";

/** Typing waits this long before it asks again. */
const DEBOUNCE_MS = 300;
/** Typing asks only from this many characters: one or two letters expand to every word they
 * start (near a second at 15k posts), so they are searched on Enter only (Vietnamese has many
 * two-letter words). Typing back under it shows the whole list again, as clearing does. */
const MIN_TYPED = 3;
/** Below this width the header shows a search key that opens the field across it (the CSS
 * breakpoint of `.q-toggle`). */
const NARROW = "(max-width: 599px)";

/** The field's parts, drawn by lists.ts. */
export interface Field {
  find: HTMLElement;
  input: HTMLInputElement;
  key: HTMLElement;
  /** Most characters of a search. */
  max: number;
}

/**
 * Brings the field to life: typing asks again once it pauses (from MIN_TYPED characters) and
 * keeps the text in `?q=` (same history entry; Enter or Clear adds one, as the system log
 * does); `/` anywhere outside a field focuses it. Nothing acts during IME composition (Telex,
 * Japanese): the text is not the user's yet, and Enter and Esc belong to the input method; the
 * search runs when the composition ends. On phones a search key stands in for the field and
 * opens it across the header; Esc or Clear closes it again and focus returns to the key. `run`
 * draws the list for the address. `want`: the key (or `/`) was used before this loaded.
 */
export function wire(f: Field, run: () => void, want: boolean): () => void {
  const { find, input, key, max } = f;
  // What the box needs only once it works: the clear key, and the attributes of a search field.
  const wipe = h("button", { class: "ib", type: "button", "aria-label": t("admin.find.clear"), hidden: input.value === "" }, icon("close"));
  (input.parentElement as HTMLElement).append(wipe);
  input.maxLength = max;
  input.setAttribute("autocomplete", "off");
  input.setAttribute("enterkeyhint", "search");
  key.setAttribute("aria-controls", "list-q-field");
  let q = (new URLSearchParams(location.search).get("q") ?? "").trim();
  const narrow = (): boolean => typeof matchMedia === "function" && matchMedia(NARROW).matches;
  const open = (on: boolean): void => {
    find.closest(".head")?.classList.toggle("q-open", on);
    key.setAttribute("aria-expanded", String(on));
  };
  let timer: ReturnType<typeof setTimeout> | undefined;
  // `typing`: the debounced search of what is typed, which under MIN_TYPED means the whole list.
  const commit = (how: "push" | "replace", typing = false): void => {
    clearTimeout(timer);
    if (!input.isConnected) return; // the screen is gone (a timer fired late)
    wipe.hidden = input.value === "";
    const next = typing && [...input.value.trim()].length < MIN_TYPED ? "" : input.value.trim();
    if (next === q) return;
    q = next;
    const url = new URL(location.href);
    if (q === "") url.searchParams.delete("q");
    else url.searchParams.set("q", q);
    const path = url.pathname + url.search;
    // The router reads the same address on popstate and draws the list from it.
    if (path !== location.pathname + location.search) {
      if (how === "push") history.pushState(null, "", path);
      else history.replaceState(null, "", path);
    }
    run();
  };
  const clear = (): void => {
    input.value = "";
    commit("push");
    if (narrow()) {
      open(false);
      key.focus();
    } else input.focus();
  };
  const typed = (e?: Event): void => {
    if ((e as InputEvent | undefined)?.isComposing) return;
    wipe.hidden = input.value === "";
    clearTimeout(timer);
    timer = setTimeout(() => commit("replace", true), DEBOUNCE_MS);
  };
  input.addEventListener("input", typed);
  input.addEventListener("compositionend", () => typed());
  input.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Enter") {
      e.preventDefault();
      commit("push");
    } else if (e.key === "Escape" && (input.value !== "" || narrow())) {
      e.preventDefault();
      clear();
    }
  });
  wipe.addEventListener("click", clear);
  const focus = (select: boolean): void => {
    open(true);
    input.focus();
    if (select) input.select();
  };
  key.addEventListener("click", () => focus(false));
  const slash = (e: KeyboardEvent): void => {
    if (!input.isConnected) return document.removeEventListener("keydown", slash);
    if (e.key !== "/" || e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey) return;
    if ((e.target as Element | null)?.closest?.("input, textarea, select, [contenteditable]")) return;
    e.preventDefault();
    focus(true);
  };
  document.addEventListener("keydown", slash);
  // A search in the address opens the field (the screen puts `find` in its header first).
  open(q !== "");
  if (want) focus(false);
  // Typing began before this loaded: its input events went unheard.
  else if (input.value.trim() !== q && document.activeElement === input) typed();
  return clear;
}

/**
 * The line under the header while a search is on: how many rows match, in a polite live region
 * so a screen reader hears each new result. With none it is only heard: the empty state shows
 * it. No count yet (a new search is loading): the line empties rather than show the old number.
 */
export function note(el: HTMLElement, kind: PostKind, q: string, n?: number, more = false): void {
  const page = kind === "page";
  el.hidden = q === "";
  el.classList.toggle("sr", n === 0);
  el.textContent =
    n === undefined
      ? ""
      : n === 0
        ? page
          ? t("admin.find.pages_no_match", { q })
          : t("admin.find.list_no_match", { q })
        : more
          ? page
            ? t("admin.find.pages_matches_more", { count: n, q })
            : t("admin.find.list_matches_more", { count: n, q })
          : page
            ? t("admin.find.pages_matches", { count: n, q })
            : t("admin.find.list_matches", { count: n, q });
}

/** The empty state of a search: nothing matched, and a way back to the whole list. */
export const noMatch = (kind: PostKind, q: string, clear: () => void): HTMLElement =>
  empty({
    icon: "posts",
    title: kind === "page" ? t("admin.find.pages_no_match", { q }) : t("admin.find.list_no_match", { q }),
    hint: t("admin.find.list_no_match_hint"),
    action: h("button", { class: "btn", type: "button", onclick: clear }, t("admin.find.clear")),
  });
