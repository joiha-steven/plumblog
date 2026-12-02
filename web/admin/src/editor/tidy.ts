/**
 * Tidying on save: trailing spaces nobody sees (every save), and a list whose bullet changes
 * mid-way (`- a` then `* b` is two lists in Markdown, so it renders split; on Mod-s only). The line
 * being typed is left alone, and so are code and HTML, where spaces mean something.
 */

import { ensureSyntaxTree } from "@codemirror/language";
import type { ChangeSpec, EditorState } from "@codemirror/state";

/** Where every space is the writer's. */
const LEAVE = new Set(["FencedCode", "CodeBlock", "HTMLBlock", "CommentBlock", "ProcessingInstructionBlock", "InlineCode"]);
/** Inline code: only the lines it runs on past; a line that just ends after it is tidied. */
const INLINE = new Set(["InlineCode"]);
/** A divider (thematic break): a bullet swap must never make one. */
const DIVIDER = /^ {0,3}([-*_])(?:[ \x09]*\1){2,}[ \x09]*$/;
/** Ends in a backslash that is not itself escaped: a line break if the line ended there. */
const LONE_BACKSLASH = /(?:^|[^\\])(?:\\\\)*\\$/;
const TRAIL = /[ \x09]+$/; // a space or a tab
/** Two or more spaces at the end of a line of text, before another line of text, break the line. */
const HARD_BREAK = /\S {2,}$/;

/**
 * The changes that tidy `state`, none when it is tidy or not parsed yet (a huge post on a slow
 * device: the next save tries again). Lines holding a position in `keep` are not touched. Only
 * deletions unless `lists`: a change kept out of the undo history must be a deletion, since undoing
 * an edit around a replaced character would leave that character behind.
 */
export function tidyChanges(state: EditorState, keep: readonly number[], lists: boolean): ChangeSpec[] {
  const tree = ensureSyntaxTree(state, state.doc.length, 50);
  if (!tree) return [];
  const { doc } = state;
  const kept = new Set(keep.map((p) => doc.lineAt(p).number));
  const leave = new Set<number>();
  const changes: ChangeSpec[] = [];
  /** The last list seen under each parent (its type and start), so nested lists do not hide it. */
  const prevList = new Map<string, { to: number; mark: string }>();
  tree.iterate({
    enter: (n) => {
      if (LEAVE.has(n.name)) {
        const last = doc.lineAt(n.to).number - (INLINE.has(n.name) ? 1 : 0);
        for (let l = doc.lineAt(n.from).number; l <= last; l++) leave.add(l);
        return false;
      }
      if (!lists || n.name !== "BulletList") return;
      const items = n.node.getChildren("ListItem");
      const first = items[0]?.getChild("ListMark");
      const up = n.node.parent;
      const parent = up ? `${up.name}:${up.from}` : "";
      // Right after a list of the same parent, on the next line: the writer meant one list.
      const prev = prevList.get(parent);
      const glued = prev && doc.lineAt(n.from).number === doc.lineAt(prev.to).number + 1;
      const mark = glued ? prev.mark : first ? doc.sliceString(first.from, first.to) : "-";
      for (const it of items) {
        const lm = it.getChild("ListMark");
        if (!lm || doc.sliceString(lm.from, lm.to) === mark) continue;
        const line = doc.lineAt(lm.from);
        const swapped = line.text.slice(0, lm.from - line.from) + mark + line.text.slice(lm.to - line.from);
        if (!kept.has(line.number) && !DIVIDER.test(swapped)) changes.push({ from: lm.from, to: lm.to, insert: mark });
      }
      prevList.set(parent, { to: n.to, mark });
    },
  });
  for (let l = 1; l <= doc.lines; l++) {
    if (kept.has(l) || leave.has(l)) continue;
    const line = doc.line(l);
    const m = TRAIL.exec(line.text);
    if (!m) continue;
    const next = l < doc.lines ? doc.line(l + 1).text : "";
    if (HARD_BREAK.test(line.text) && next.trim()) continue;
    // "a\ " trimmed to "a\" would turn the backslash into a line break.
    if (LONE_BACKSLASH.test(line.text.slice(0, m.index))) continue;
    changes.push({ from: line.from + m.index, to: line.to });
  }
  return changes;
}
