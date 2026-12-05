/**
 * Every editor shortcut, in one table: the keymap, the shortcut sheet (Mod-/) and the tooltips
 * all read it, so every key shown works and every key that works (beyond moving the caret and
 * deleting) is shown. Mod is Cmd on Apple systems, Ctrl elsewhere. Browser keys that pages
 * cannot or should not take (Mod-t, w, n, l, r, q) are never used.
 */

import { copyLineDown, moveLineDown, moveLineUp, redo, undo } from "@codemirror/commands";
import { type Command, type EditorView, type KeyBinding, runScopeHandlers } from "@codemirror/view";
import { t } from "../i18n";
import { HIGHLIGHTS, codeBlock, heading, highlight, linePrefixes, listIndent, wrap } from "./commands";
import { tableKey } from "./table";

export const MAC = /Mac|iPhone|iPad/.test(globalThis.navigator?.platform ?? "");
/** Firefox keeps Mod-Shift-p for a private window: its preview key there is Mod-Alt-p. */
export const FIREFOX = /Firefox\//.test(globalThis.navigator?.userAgent ?? "");

export type Group = "text" | "blocks" | "lines" | "find" | "post";

/** What the screen around the text provides; the keymap only calls these. */
export interface ScreenActions {
  link(v: EditorView): void;
  save(): void;
  publish(): void;
  preview(): void;
  find(v: EditorView): void;
  replace(v: EditorView): void;
  findNext(v: EditorView, back: boolean): void;
  /** Closes the find panel; false when it is not open, so Escape keeps its other uses. */
  closeFind(v: EditorView): boolean;
  headings(v: EditorView): void;
  focus(): void;
  sheet(): void;
}

/**
 * Where a key works besides the text: "app" also in the title, the preview and the find panel;
 * "find" also in the find panel.
 */
type Where = "app" | "find";

export interface Shortcut {
  /** Toolbar tool id or sheet row id; its label is `admin.editor.key.<id>`. */
  id: string;
  group: Group;
  /** CodeMirror key names, all shown in the sheet; the first one in tooltips. */
  keys: string[];
  where?: Where;
  run(v: EditorView, a: ScreenActions): boolean;
}

const did = (f: () => unknown): boolean => (f(), true);

export const SHORTCUTS: readonly Shortcut[] = [
  { id: "bold", group: "text", keys: ["Mod-b"], run: (v) => did(() => wrap(v, "**")) },
  { id: "italic", group: "text", keys: ["Mod-i"], run: (v) => did(() => wrap(v, "*")) },
  { id: "underline", group: "text", keys: ["Mod-u"], run: (v) => did(() => wrap(v, "++")) },
  { id: "strike", group: "text", keys: ["Mod-Shift-x"], run: (v) => did(() => wrap(v, "~~")) },
  { id: "code", group: "text", keys: ["Mod-e"], run: (v) => did(() => wrap(v, "`")) },
  { id: "highlight", group: "text", keys: ["Mod-Shift-h"], run: (v) => did(() => highlight(v, HIGHLIGHTS[0])) },
  { id: "link", group: "text", keys: ["Mod-k"], run: (v, a) => did(() => a.link(v)) },

  { id: "paragraph", group: "blocks", keys: ["Mod-Alt-0"], run: (v) => did(() => heading(v, 0)) },
  { id: "h1", group: "blocks", keys: ["Mod-Alt-1"], run: (v) => did(() => heading(v, 1, true)) },
  { id: "h2", group: "blocks", keys: ["Mod-Alt-2"], run: (v) => did(() => heading(v, 2, true)) },
  { id: "h3", group: "blocks", keys: ["Mod-Alt-3"], run: (v) => did(() => heading(v, 3, true)) },
  { id: "h4", group: "blocks", keys: ["Mod-Alt-4"], run: (v) => did(() => heading(v, 4, true)) },
  { id: "list", group: "blocks", keys: ["Mod-Shift-8"], run: (v) => did(() => linePrefixes(v, "- ")) },
  { id: "numbered", group: "blocks", keys: ["Mod-Shift-7"], run: (v) => did(() => linePrefixes(v, "1. ")) },
  { id: "task", group: "blocks", keys: ["Mod-Shift-9"], run: (v) => did(() => linePrefixes(v, "- [ ] ")) },
  { id: "quote", group: "blocks", keys: ["Mod-Shift-."], run: (v) => did(() => linePrefixes(v, "> ")) },
  { id: "codeblock", group: "blocks", keys: ["Mod-Shift-k"], run: (v) => did(() => codeBlock(v)) },

  { id: "undo", group: "lines", keys: ["Mod-z"], run: (v) => undo(v) },
  { id: "redo", group: "lines", keys: ["Mod-Shift-z", "Mod-y"], run: (v) => redo(v) },
  { id: "move_up", group: "lines", keys: ["Alt-ArrowUp"], run: (v) => moveLineUp(v) },
  { id: "move_down", group: "lines", keys: ["Alt-ArrowDown"], run: (v) => moveLineDown(v) },
  { id: "duplicate", group: "lines", keys: ["Mod-Shift-d"], run: (v) => copyLineDown(v) },
  // In a table the next or previous cell (table.ts), in a list the item's depth: elsewhere Tab
  // keeps CodeMirror's own handling (cm.ts).
  { id: "indent", group: "lines", keys: ["Tab"], run: (v) => tableKey(v, 1) || listIndent(v, 1) }, // key name, not text
  { id: "outdent", group: "lines", keys: ["Shift-Tab"], run: (v) => tableKey(v, -1) || listIndent(v, -1) },

  // Mod-h hides the browser on a Mac, so replace is Mod-Alt-f everywhere.
  { id: "find", group: "find", keys: ["Mod-f"], where: "find", run: (v, a) => did(() => a.find(v)) },
  { id: "replace", group: "find", keys: ["Mod-Alt-f"], where: "find", run: (v, a) => did(() => a.replace(v)) },
  { id: "find_next", group: "find", keys: ["Mod-g", "F3"], where: "find", run: (v, a) => did(() => a.findNext(v, false)) },
  { id: "find_prev", group: "find", keys: ["Mod-Shift-g", "Shift-F3"], where: "find", run: (v, a) => did(() => a.findNext(v, true)) },
  { id: "find_close", group: "find", keys: ["Escape"], where: "find", run: (v, a) => a.closeFind(v) }, // key name, not text

  { id: "save", group: "post", keys: ["Mod-s"], where: "app", run: (_v, a) => did(a.save) },
  { id: "publish", group: "post", keys: ["Mod-Enter"], where: "app", run: (_v, a) => did(a.publish) },
  { id: "preview", group: "post", keys: FIREFOX ? ["Mod-Alt-p"] : ["Mod-Shift-p", "Mod-Alt-p"], where: "app", run: (_v, a) => did(a.preview) },
  { id: "headings", group: "post", keys: ["Mod-Shift-o"], where: "app", run: (v, a) => did(() => a.headings(v)) },
  { id: "focus", group: "post", keys: ["Mod-."], where: "app", run: (_v, a) => did(a.focus) },
  { id: "sheet", group: "post", keys: ["Mod-/"], where: "app", run: (_v, a) => did(a.sheet) },
  // Listed so it is found and so no editor key can take it; the toast's own listener (ui-extra.ts) does the work.
  { id: "toast", group: "post", keys: ["Alt-Shift-t"], where: "app", run: () => false },
];

/** Keys run by the screen's own listener outside the text (title, preview, toolbar). */
const APP_SCOPE = "pb-editor-app";
/** Keys run by the find panel's own listener. */
const FIND_SCOPE = "pb-editor-find";

/**
 * The keymap. No key acts during IME composition (Telex, VNI, Android keyboards): the input
 * method owns those keys until it commits. Post keys always keep the browser's own meaning off
 * (Mod-s would open "Save page"); the others only when they acted.
 */
export function editorKeys(a: ScreenActions): KeyBinding[] {
  return SHORTCUTS.flatMap((s) =>
    s.keys.map((key) => {
      const run: Command = (v) => !v.composing && s.run(v, a);
      const scope = s.where === "app" ? `editor ${APP_SCOPE} ${FIND_SCOPE}` : s.where === "find" ? `editor ${FIND_SCOPE}` : "editor";
      return { key, run, scope, preventDefault: s.where === "app" };
    }),
  );
}

const composing = (e: KeyboardEvent): boolean => e.isComposing || e.keyCode === 229;

/** Runs a post key pressed outside the text (title, preview, toolbar). */
export const appKey = (view: EditorView, e: KeyboardEvent): boolean => !composing(e) && runScopeHandlers(view, e, APP_SCOPE);

/** Runs a find or post key pressed in the find panel. */
export const findKey = (view: EditorView, e: KeyboardEvent): boolean => !composing(e) && runScopeHandlers(view, e, FIND_SCOPE);

/** Apple's symbols, in Apple's order: Control, Option, Shift, Command. */
const MAC_MODS: [string, string][] = [
  ["ctrl", "\u2303"],
  ["alt", "\u2325"],
  ["shift", "\u21e7"],
  ["mod", "\u2318"],
];
const SYMBOLS: Record<string, string> = { arrowup: "\u2191", arrowdown: "\u2193" };
const MAC_SYMBOLS: Record<string, string> = { enter: "\u21a9", tab: "\u21e5" };

/** A modifier or a named key in the UI language ("Ctrl", "Enter", "Esc"). */
const keyName = (name: string): string =>
  // i18n: admin.editor.keys.name_ctrl admin.editor.keys.name_alt admin.editor.keys.name_shift admin.editor.keys.name_enter admin.editor.keys.name_tab admin.editor.keys.name_escape
  t(`admin.editor.keys.name_${name}`);
const NAMED = new Set(["enter", "tab", "escape"]);

/** "Mod-Alt-1" as this system writes it: Apple's symbols on a Mac, Ctrl+Alt+1 elsewhere. */
export function keyLabel(key: string, mac = MAC): string {
  const parts = key.split("-");
  const last = parts.pop() ?? "";
  const mods = new Set(parts.map((p) => p.toLowerCase()));
  const low = last.toLowerCase();
  const base = SYMBOLS[low] ?? (mac ? MAC_SYMBOLS[low] : undefined) ?? (NAMED.has(low) ? keyName(low) : last.length === 1 ? last.toUpperCase() : last);
  if (mac) return MAC_MODS.filter(([m]) => mods.has(m)).map(([, s]) => s).join("") + base;
  const named = ["mod", "alt", "shift"].filter((m) => mods.has(m)).map((m) => keyName(m === "mod" ? "ctrl" : m));
  return [...named, base].join(t("admin.editor.keys.join"));
}

/** The first key of a shortcut, written for this system, or undefined when it has none. */
export function shortcutOf(id: string): string | undefined {
  const k = SHORTCUTS.find((s) => s.id === id)?.keys[0];
  return k ? keyLabel(k) : undefined;
}

/** A control's name with its shortcut, for its tooltip: "Bold (Cmd-B)" in this system's writing. */
export function withKey(name: string, id: string): string {
  const key = shortcutOf(id);
  return key ? t("admin.editor.keys.with_key", { name, key }) : name;
}

/** A shortcut's name in the UI language. */
export const shortcutName = (id: string): string =>
  // i18n: admin.editor.key.bold admin.editor.key.italic admin.editor.key.underline admin.editor.key.strike admin.editor.key.code admin.editor.key.highlight admin.editor.key.link admin.editor.key.paragraph admin.editor.key.h1 admin.editor.key.h2 admin.editor.key.h3 admin.editor.key.h4 admin.editor.key.list admin.editor.key.numbered admin.editor.key.task admin.editor.key.quote admin.editor.key.codeblock admin.editor.key.undo admin.editor.key.redo admin.editor.key.move_up admin.editor.key.move_down admin.editor.key.duplicate admin.editor.key.indent admin.editor.key.outdent admin.editor.key.find admin.editor.key.replace admin.editor.key.find_next admin.editor.key.find_prev admin.editor.key.find_close admin.editor.key.save admin.editor.key.publish admin.editor.key.preview admin.editor.key.headings admin.editor.key.focus admin.editor.key.sheet admin.editor.key.toast
  t(`admin.editor.key.${id}`);
