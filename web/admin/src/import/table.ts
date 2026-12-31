/** Tables as GFM: a header row, one line a cell. What does not fit keeps its text and is reported. */
import { BLOCK, type Walk } from "../editor/paste-md.ts";
import { peek } from "./clean.ts";
import { BREAK, EDGE, type Writer } from "./inline.ts";
import type { Issues } from "./issues.ts";

/** Empty cells written to stand for merged ones, in all: `colspan="1000"` a thousand times over is an attack. */
const MAX_FILLERS = 5000;

const childrenOf = (el: Element, ...tags: string[]): Element[] => Array.from(el.children).filter((c) => tags.includes(c.tagName));
const span = (cell: Element, name: string): number => Math.max(1, Math.min(1000, Math.trunc(Number(cell.getAttribute(name) ?? 1)) || 1));

function alignOf(cell: Element | undefined): string {
  const css = `${cell?.getAttribute("style") ?? ""};${cell?.getAttribute("class") ?? ""};text-align-${cell?.getAttribute("align") ?? ""}`.toLowerCase();
  const to = /text-align[:-]\s*(center|right)/.exec(css)?.[1];
  return to === "center" ? ":---:" : to === "right" ? "---:" : "---";
}

/** `carry`: puts a run in the styles of the elements around the table and the cell. */
export function table(el: Element, walk: Walk, out: Writer, issues: Issues, carry: (run: string, ...from: Element[]) => string): string {
  const rows = Array.from(el.children).flatMap((c) => (c.tagName === "TR" ? [c] : /^T(HEAD|BODY|FOOT)$/.test(c.tagName) ? childrenOf(c, "TR") : []));
  const caption = childrenOf(el, "CAPTION").map((c) => out.paragraph(carry(walk.inline(c), c)));
  const cells = rows.map((r) => childrenOf(r, "TD", "TH")).filter((r) => r.length);
  // One cell is a frame around content, not a table.
  if (cells.length === 1 && cells[0]?.length === 1) return [...caption, ...walk.blocks(cells[0][0] as Element)].filter(Boolean).join("\n\n");
  let fillers = 0;
  const fill = (n: number): string[] => {
    const k = Math.min(n, MAX_FILLERS - fillers);
    fillers += k;
    return new Array<string>(k).fill("");
  };
  const write = (cell: Element): string => {
    if (cell.querySelector("table")) issues.add("table_nested", peek(cell));
    const run = walk.inline(cell);
    const kids = Array.from(cell.children).filter((c) => BLOCK.has(c.tagName));
    const alone = kids.length === 1 && (kids[0]?.tagName === "P" || kids[0]?.tagName === "DIV") && !kids[0].querySelector("p,ul,ol,pre,blockquote,h1,h2,h3,h4,h5,h6");
    if ((kids.length && !alone) || run.replace(/\s/g, "").replace(/\ufdda+$/, "").includes(BREAK) || run.includes(EDGE)) issues.add("table_blocks", peek(cell));
    return out.line(carry(run, cell, cell.parentElement as Element, cell.parentElement?.parentElement as Element)).replace(/\|/g, "\\|");
  };
  /** Rows still covered from above, by column. */
  let covered = new Map<number, number>();
  const lines = cells.map((row) => {
    const line: string[] = [];
    const below = new Map<number, number>();
    const pass = (): void => {
      for (let left = covered.get(line.length); left; left = covered.get(line.length)) {
        if (left > 1) below.set(line.length, left - 1);
        covered.delete(line.length);
        const filled = fill(1);
        if (!filled.length) return;
        line.push("");
      }
    };
    for (const cell of row) {
      pass();
      const [wide, tall] = [span(cell, "colspan"), span(cell, "rowspan")];
      if (wide > 1 || tall > 1) issues.add("table_merged", peek(cell));
      const at = line.length;
      line.push(write(cell), ...fill(wide - 1));
      if (tall > 1) for (let c = at; c < line.length; c++) below.set(c, tall - 1);
    }
    pass();
    covered = below;
    return line;
  });
  if (!lines.some((l) => l.some(Boolean))) return caption.filter(Boolean).join("\n\n");
  const width = lines.reduce((w, l) => Math.max(w, l.length), 1);
  const [head = [], ...body] = lines;
  const bar = (l: string[]): string => `| ${l.join(" | ")} |`;
  const heading = Array.from({ length: width }, (_, i) => head[i] ?? "");
  // A body row may be shorter than the header; padding each would square a hostile table's size.
  const md = [bar(heading), bar(heading.map((_, i) => alignOf(cells[0]?.[i]))), ...body.map(bar)].join("\n");
  return [...caption, md].filter(Boolean).join("\n\n");
}
