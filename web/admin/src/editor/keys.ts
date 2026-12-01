/**
 * Every editor shortcut, in one table: the keymap, the shortcut sheet (Mod-/) and the tooltips
 * all read it, so a key shown is a key that works. Mod is Cmd on Apple systems, Ctrl elsewhere.
 * Browser keys that pages cannot or should not take (Mod-t, w, n, l, r, q, Tab) are never used.
 */

import { copyLineDown, moveLineDown, moveLineUp, redo, undo } from "@codemirror/commands";
import { type Command, type EditorView, type KeyBinding, runScopeHandlers } from "@codemirror/view";
import { t } from "../i18n";
import { HIGHLIGHTS, codeBlock, heading, highlight, linePrefixes, listIndent, wrap } from "./commands";

export const MAC = /Mac|iPhone|iPad/.test(globalThis.navigator?.platform ?? "");
/** Firefox keeps Mod-Shift-p for a private window: its preview key there is Mod-Alt-p. */
export const FIREFOX = /Firefox\//.test(globalThis.navigator?.userAgent ?? "");

export type Group = "text" | "blocks" | "lines" | "post";

/** What the screen around the text provides; the keymap only calls these. */
export interface ScreenActions {
  link(v: EditorView): void;
  save(): void;
  publish(): void;
  preview(): void;
  find(v: EditorView): void;
  headings(v: EditorView): void;
  focus(): void;
  sheet(): void;
}

export interface Shortcut {
  /** Toolbar tool id or sheet row id; its label is `admin.editor.key.<id>`. */
  id: string;
  group: Group;
  /** CodeMirror key names; the first one shown (the second is a fallback). */
  keys: string[];
  /** App-wide: works with focus in the title or the preview too, not only in the text. */
  app?: boolean;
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
  // Only in lists: elsewhere Tab keeps CodeMirror's own handling (cm.ts).
  { id: "indent", group: "lines", keys: ["Tab"], run: (v) => listIndent(v, 1) },
  { id: "outdent", group: "lines", keys: ["Shift-Tab"], run: (v) => listIndent(v, -1) },

  { id: "save", group: "post", keys: ["Mod-s"], app: true, run: (_v, a) => did(a.save) },
  { id: "publish", group: "post", keys: ["Mod-Enter"], app: true, run: (_v, a) => did(a.publish) },
  { id: "preview", group: "post", keys: FIREFOX ? ["Mod-Alt-p"] : ["Mod-Shift-p", "Mod-Alt-p"], app: true, run: (_v, a) => did(a.preview) },
  { id: "find", group: "post", keys: ["Mod-f"], run: (v, a) => did(() => a.find(v)) },
  { id: "headings", group: "post", keys: ["Mod-Shift-o"], app: true, run: (v, a) => did(() => a.headings(v)) },
  { id: "focus", group: "post", keys: ["Mod-."], app: true, run: (_v, a) => did(a.focus) },
  { id: "sheet", group: "post", keys: ["Mod-/"], app: true, run: (_v, a) => did(a.sheet) },
];

/** The scope of app-wide keys, run from the screen's own keydown listener outside the text. */
export const APP_SCOPE = "pb-editor-app";

/**
 * The keymap. No key acts during IME composition (Telex, VNI, Android keyboards): the input
 * method owns those keys until it commits.
 */
export function editorKeys(a: ScreenActions): KeyBinding[] {
  return SHORTCUTS.flatMap((s) =>
    s.keys.map((key) => {
      const run: Command = (v) => !v.composing && s.run(v, a);
      return { key, run, preventDefault: s.app === true, ...(s.app ? { scope: `editor ${APP_SCOPE}` } : {}) };
    }),
  );
}

/** Runs an app-wide key pressed outside the text (title, preview, toolbar). */
export function appKey(view: EditorView, e: KeyboardEvent): boolean {
  if (e.isComposing || e.keyCode === 229) return false;
  return runScopeHandlers(view, e, APP_SCOPE);
}

const MAC_MODS: Record<string, string> = { Mod: "\u2318", Ctrl: "\u2303", Alt: "\u2325", Shift: "\u21e7" };
const NAMES: Record<string, [string, string]> = {
  ArrowUp: ["\u2191", "\u2191"],
  ArrowDown: ["\u2193", "\u2193"],
  Enter: ["\u21a9", "Enter"],
  Tab: ["\u21e5", "Tab"],
};

/** "Mod-Alt-1" as this system writes it: Option-Cmd-1 (symbols) on a Mac, Ctrl+Alt+1 elsewhere. */
export function keyLabel(key: string, mac = MAC): string {
  const parts = key.split("-");
  const last = parts.pop() ?? "";
  const base = NAMES[last]?.[mac ? 0 : 1] ?? (last.length === 1 ? last.toUpperCase() : last);
  if (mac) {
    // Apple's order: Control, Option, Shift, Command.
    const order = ["Ctrl", "Alt", "Shift", "Mod"];
    return order.filter((m) => parts.includes(m)).map((m) => MAC_MODS[m]).join("") + base;
  }
  const order = ["Mod", "Alt", "Shift"];
  return [...order.filter((m) => parts.includes(m)).map((m) => (m === "Mod" ? "Ctrl" : m)), base].join("+");
}

/** The first key of a shortcut, written for this system, or undefined when it has none. */
export function shortcutOf(id: string): string | undefined {
  const k = SHORTCUTS.find((s) => s.id === id)?.keys[0];
  return k ? keyLabel(k) : undefined;
}

/** A shortcut's name in the UI language. */
export const shortcutName = (id: string): string =>
  // i18n: admin.editor.key.bold admin.editor.key.italic admin.editor.key.underline admin.editor.key.strike admin.editor.key.code admin.editor.key.highlight admin.editor.key.link admin.editor.key.paragraph admin.editor.key.h1 admin.editor.key.h2 admin.editor.key.h3 admin.editor.key.h4 admin.editor.key.list admin.editor.key.numbered admin.editor.key.task admin.editor.key.quote admin.editor.key.codeblock admin.editor.key.undo admin.editor.key.redo admin.editor.key.move_up admin.editor.key.move_down admin.editor.key.duplicate admin.editor.key.indent admin.editor.key.outdent admin.editor.key.save admin.editor.key.publish admin.editor.key.preview admin.editor.key.find admin.editor.key.headings admin.editor.key.focus admin.editor.key.sheet
  t(`admin.editor.key.${id}`);
