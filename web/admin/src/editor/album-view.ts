/**
 * An album in the writing view: pictures alone on consecutive lines, a paragraph of their own,
 * which the page draws as a grid (crates/markdown gallery). One block of thumbnails with one note,
 * so it reads as one album and not as a stack of full-size pictures. Split out of cm.ts.
 */

import { WidgetType } from "@codemirror/view";
import type { EditorState } from "@codemirror/state";
import { t } from "../i18n";

/** A picture alone on its line, as cm.ts found it. */
export interface LinePic {
  src: string;
  alt: string;
}

/** Runs of 2+ picture lines that are a whole paragraph (a blank line or the text's edge on each
 * side), as [first line, last line]: the same rule the renderer uses for its grid. */
export function albumRuns(state: EditorState, pics: ReadonlyMap<number, LinePic>): [number, number][] {
  const blank = (n: number) => n < 1 || n > state.doc.lines || !state.doc.line(n).text.trim();
  const runs: [number, number][] = [];
  for (const n of [...pics.keys()].sort((a, b) => a - b)) {
    const last = runs.at(-1);
    if (last && last[1] === n - 1) last[1] = n;
    else runs.push([n, n]);
  }
  return runs.filter(([a, z]) => z > a && blank(a - 1) && blank(z + 1));
}

/** The note under an album: how many of its pictures still need a description, or nothing. */
export type AlbumNote = (missing: number, total: number) => string;

/** The admin's wording of that note. */
export const albumNote: AlbumNote = (count, total) => t("admin.editor.album_no_alt", { count, total });

export class Album extends WidgetType {
  constructor(
    readonly pics: readonly LinePic[],
    readonly current: boolean,
    readonly note: AlbumNote,
  ) {
    super();
  }
  override eq(o: Album): boolean {
    return o.current === this.current && o.pics.length === this.pics.length && o.pics.every((p, i) => p.src === this.pics[i]?.src && p.alt === this.pics[i]?.alt);
  }
  override toDOM(): HTMLElement {
    const box = document.createElement("div");
    box.className = this.current ? "cm-album cm-cur" : "cm-album";
    const grid = document.createElement("div");
    grid.className = "cm-album-grid";
    for (const p of this.pics) {
      // Same rule as a single picture (cm.ts `Picture`): only this site's own pictures load.
      if (p.src.startsWith("/") || p.src.startsWith("blob:")) {
        const img = document.createElement("img");
        img.src = p.src;
        img.alt = p.alt;
        img.loading = "lazy";
        grid.append(img);
      } else {
        const ph = document.createElement("span");
        ph.className = "cm-album-ph";
        grid.append(ph);
      }
    }
    box.append(grid);
    const missing = this.pics.filter((p) => !p.alt).length;
    if (missing) {
      const cap = document.createElement("div");
      cap.className = "cm-cap miss";
      cap.textContent = this.note(missing, this.pics.length);
      box.append(cap);
    }
    return box;
  }
  override ignoreEvent(): boolean {
    return false;
  }
}
