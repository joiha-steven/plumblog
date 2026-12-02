/** The post's headings, for "Jump to heading" (jump.ts). No DOM here: admin-test runs it in Node. */

import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import type { EditorState } from "@codemirror/state";
import type { Tree } from "@lezer/common";

export interface Heading {
  level: number;
  text: string;
  /** Where its text starts, after the marks. */
  pos: number;
}

/** The ATX headings (`# ...`) in order; code blocks are not searched. `parsed`: a tree to read instead of parsing to the end. */
export function headingsOf(state: EditorState, parsed?: Tree): Heading[] {
  const out: Heading[] = [];
  const tree = parsed ?? ensureSyntaxTree(state, state.doc.length, 200) ?? syntaxTree(state);
  tree.iterate({
    enter(node) {
      const m = /^ATXHeading([1-6])$/.exec(node.name);
      if (!m) return node.name === "Document" ? undefined : false;
      const line = state.doc.lineAt(node.from);
      const mark = /^#{1,6}\s*/.exec(line.text)?.[0].length ?? 0;
      const text = line.text.slice(mark).replace(/\s+#+\s*$/, "").trim();
      if (text) out.push({ level: Number(m[1]), text, pos: line.from + mark });
      return false;
    },
  });
  return out;
}
