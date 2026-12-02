/**
 * Find and replace (Mod-f), its own lazy chunk: loaded on the first Mod-f, so the editor chunk
 * does not carry it. CodeMirror draws only the lines on screen, so the browser's own find misses
 * most of a long post; this one searches the whole text. The panel is the admin's own (fields,
 * keys, a match count), on CodeMirror's search state and commands.
 */

import {
  SearchQuery,
  closeSearchPanel,
  findNext,
  findPrevious,
  getSearchQuery,
  openSearchPanel,
  replaceAll,
  replaceNext,
  search,
  setSearchQuery,
} from "@codemirror/search";
import { EditorState, StateEffect } from "@codemirror/state";
import type { EditorView, Panel, ViewUpdate } from "@codemirror/view";
import { h } from "../dom";
import { icon } from "../icons";
import { num, t } from "../i18n";
import { findKey } from "./keys";

/** Counting stops here: past it the count says "1,000+", and a huge post stays quick. */
const COUNT_MAX = 1000;

/** CodeMirror's announcements for screen readers, in the UI language. */
const phrases = (): Record<string, string> => ({
  "current match": t("admin.editor.find.current"),
  "replaced $ matches": t("admin.editor.find.replaced_n"),
  "replaced match on line $": t("admin.editor.find.replaced_line"),
  "on line": t("admin.editor.find.on_line"),
});

/** The matches of `q` and which one the selection is on (0 when none), up to COUNT_MAX. */
function count(state: EditorState, q: SearchQuery): { total: number; at: number } {
  if (!q.search || !q.valid) return { total: 0, at: 0 };
  const sel = state.selection.main;
  const cur = q.getCursor(state);
  let total = 0;
  let at = 0;
  for (let r = cur.next(); !r.done && total < COUNT_MAX; r = cur.next()) {
    total++;
    if (r.value.from === sel.from && r.value.to === sel.to) at = total;
  }
  return { total, at };
}

function panel(view: EditorView): Panel {
  let q = getSearchQuery(view.state);
  const field = (name: string, label: string) =>
    h("input", { class: "input find-field", type: "text", name, placeholder: label, "aria-label": label, autocomplete: "off", spellcheck: "false", "main-field": name === "search" ? "true" : null });
  const find = field("search", t("admin.editor.find.find"));
  const repl = field("replace", t("admin.editor.find.replace"));
  const box = (name: string, label: string) => {
    const cb = h("input", { class: "cb", type: "checkbox", name });
    return [cb, h("label", { class: "opt" }, cb, h("span", {}, label))] as const;
  };
  const [cs, csL] = box("case", t("admin.editor.find.match_case"));
  const [word, wordL] = box("word", t("admin.editor.find.by_word"));
  const [re, reL] = box("re", t("admin.editor.find.regexp"));
  const status = h("span", { class: "find-count", role: "status" });
  const ib = (ic: Parameters<typeof icon>[0], label: string, run: () => void) =>
    h("button", { class: "ib", type: "button", "aria-label": label, title: label, onclick: run }, icon(ic));
  const btn = (label: string, run: () => void) => h("button", { class: "btn", type: "button", onclick: run }, label);

  const fill = () => {
    find.value = q.search;
    repl.value = q.replace;
    cs.checked = q.caseSensitive;
    word.checked = q.wholeWord;
    re.checked = q.regexp;
  };
  const say = (state: EditorState) => {
    const { total, at } = count(state, q);
    status.textContent = !q.search
      ? ""
      : !q.valid
        ? t("admin.editor.find.invalid")
        : total === 0
          ? t("admin.editor.find.none")
          : total >= COUNT_MAX
            ? t("admin.editor.find.over", { max: num(COUNT_MAX) })
            : at
              ? t("admin.editor.find.at_of", { at: num(at), total: num(total) })
              : t("admin.editor.find.total", { count: total });
  };
  const commit = () => {
    const next = new SearchQuery({ search: find.value, replace: repl.value, caseSensitive: cs.checked, wholeWord: word.checked, regexp: re.checked });
    if (next.eq(q)) return;
    q = next;
    view.dispatch({ effects: setSearchQuery.of(q) });
  };
  for (const el of [find, repl]) el.addEventListener("input", commit);
  for (const el of [cs, word, re]) el.addEventListener("change", commit);

  const dom = h(
    "div",
    { class: "findbar", role: "search" },
    // Two grid rows whose fields share one column, so both fields have the same width.
    find,
    h("div", { class: "find-acts" }, status, ib("chevup", t("admin.editor.find.previous"), () => findPrevious(view)), ib("chev", t("admin.editor.find.next"), () => findNext(view)), ib("close", t("admin.editor.find.close"), () => closeSearchPanel(view))),
    repl,
    h("div", { class: "find-acts find-repl" }, btn(t("admin.editor.find.replace_one"), () => replaceNext(view)), btn(t("admin.editor.find.replace_all"), () => replaceAll(view))),
    h("div", { class: "find-opts" }, csL, wordL, reL),
  );
  // The find keys (keys.ts: Mod-g, F3, Escape...) and the post keys (Mod-s, Mod-Enter...) work
  // here as in the text. Enter finds the next match (Shift: the previous); in the replace field it
  // replaces. Never during IME composition.
  dom.addEventListener("keydown", (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (findKey(view, e)) return e.preventDefault();
    if (e.key === "Enter" && e.target === find) {
      e.preventDefault();
      (e.shiftKey ? findPrevious : findNext)(view);
    } else if (e.key === "Enter" && e.target === repl) {
      e.preventDefault();
      replaceNext(view);
    }
  });
  fill();
  return {
    dom,
    top: true,
    mount: () => {
      find.focus();
      find.select();
      say(view.state);
    },
    update(u: ViewUpdate) {
      for (const tr of u.transactions) {
        for (const e of tr.effects) {
          if (e.is(setSearchQuery) && !e.value.eq(q)) {
            q = e.value;
            fill();
          }
        }
      }
      if (u.docChanged || u.selectionSet || u.transactions.some((tr) => tr.effects.some((e) => e.is(setSearchQuery)))) say(u.state);
    },
  };
}

const added = new WeakSet<EditorView>();

/**
 * Adds search to this editor the first time. Only the panel and its state: no keymap of
 * CodeMirror's own (it would add "Go to line" and rebind Mod-d); the keys are keys.ts's.
 */
function ready(view: EditorView): void {
  if (added.has(view)) return;
  added.add(view);
  view.dispatch({ effects: StateEffect.appendConfig.of([search({ top: true, createPanel: panel }), EditorState.phrases.of(phrases())]) });
}

/** Opens the find panel with the find field focused. */
export function openFind(view: EditorView): void {
  ready(view);
  openSearchPanel(view);
}

/** Opens the find panel with the replace field focused. */
export function openReplace(view: EditorView): void {
  openFind(view);
  view.dom.querySelector<HTMLInputElement>('.findbar input[name="replace"]')?.focus();
}

/** The next match (`back`: the previous); with nothing to find yet, opens the panel. */
export function step(view: EditorView, back: boolean): void {
  ready(view);
  (back ? findPrevious : findNext)(view);
}

/** Closes the panel; focus goes back to the text. */
export function close(view: EditorView): void {
  closeSearchPanel(view);
  view.focus();
}
