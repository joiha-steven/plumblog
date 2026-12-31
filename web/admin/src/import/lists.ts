/** Lists and quotes: blocks inside blocks, each line set in by its marker. */
import type { Walk } from "../editor/paste-md.ts";
import { peek } from "./clean.ts";
import type { Issues } from "./issues.ts";

/** Each level sets every line below it in, so a hostile body could make its size grow with its depth. */
const MAX_NESTED = 24;

export interface Nesting {
  lists: number;
  quotes: number;
  /** The styles of the elements around the block being written: Markdown styles lines, so each line gets them. */
  style: number;
  /** Goes up with each block written, to tell whether two lists touch. */
  written: number;
  last?: { ordered: boolean; mark: string; at: number };
}

const setIn = (md: string, by: string): string => md.split("\n").map((l) => (l ? by + l : l)).join("\n");

export function quote(el: Element, walk: Walk, nesting: Nesting, issues: Issues): string {
  if (nesting.quotes >= MAX_NESTED) {
    issues.add("nested_too_deep", peek(el));
    return walk.blocks(el).join("\n\n");
  }
  nesting.quotes++;
  const inner = walk.blocks(el).join("\n\n");
  nesting.quotes--;
  nesting.written++;
  return inner && inner.split("\n").map((l) => (l ? `> ${l}` : ">")).join("\n");
}

export function list(el: Element, walk: Walk, nesting: Nesting, issues: Issues): string {
  if (nesting.lists >= MAX_NESTED) {
    issues.add("nested_too_deep", peek(el));
    return Array.from(el.children, (li) => walk.blocks(li).join("\n\n")).filter(Boolean).join("\n\n");
  }
  const ordered = el.tagName === "OL";
  // Two lists in a row would be read as one, numbered on; another marker starts a new one.
  const { last } = nesting;
  const touches = last?.ordered === ordered && last.at === nesting.written;
  const mark = ordered ? (touches && last?.mark === "." ? ")" : ".") : touches && last?.mark === "-" ? "*" : "-";
  nesting.lists++;
  const items: string[][] = [];
  for (const child of Array.from(el.children)) {
    const parts = child.tagName === "LI" ? walk.blocks(child) : walk.blocks(wrap(child));
    // A list straight inside a list belongs to the item before it.
    if (child.tagName !== "LI" && items.length) for (const p of parts) items[items.length - 1]?.push(p);
    else if (parts.length) items.push(parts);
  }
  nesting.lists--;
  const start = /^\d{1,9}$/.exec(el.getAttribute("start") ?? "")?.[0];
  let n = Number(start ?? 1);
  if (ordered && items.length && (el.hasAttribute("reversed") || !/^1?$/.test(el.getAttribute("type") ?? "") || el.querySelector("li[value]"))) {
    issues.add("list_numbering", peek(el));
  }
  const written = items.map((parts) => {
    const marker = ordered ? `${n++}${mark} ` : `${mark} `;
    const [first = "", ...rest] = parts;
    // Only a list that starts at 1 may follow its item's text without a blank line.
    const tight = rest.length === 1 && !first.includes("\n\n") && /^(?:[-*] |1[.)] )/.test(rest[0] ?? "");
    // `* ***` is one rule, not an item that holds one; `* ---` is.
    const start = mark === "*" ? first.replace(/^\*\*\*(?=\n|$)/, "---") : first;
    const body = [start, ...rest].join(tight ? "\n" : "\n\n");
    return marker + setIn(body, " ".repeat(marker.length)).trimStart();
  });
  nesting.last = { ordered, mark, at: nesting.written };
  return written.join("\n");
}

function wrap(el: Element): Element {
  const box = el.ownerDocument.createElement("div");
  el.replaceWith(box);
  box.appendChild(el);
  return box;
}
