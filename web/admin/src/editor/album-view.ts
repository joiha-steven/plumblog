/**
 * An album in the writing view: pictures alone on consecutive lines, a paragraph of their own,
 * which the page draws as a grid (crates/markdown gallery). One block of thumbnails with one note,
 * so it reads as one album and not as a stack of full-size pictures. Split out of cm.ts.
 */

import { WidgetType } from "@codemirror/view";
import { t } from "../i18n";

/** A picture alone on its line, as cm.ts found it. */
export interface LinePic {
  src: string;
  alt: string;
}

/** Whether the renderer would put this picture in a grid tile (crates/markdown: `gallery.rs`,
 * `link::safe_url`): an http(s) or same-site address, not a video. `blob:` is the mock's own
 * just-uploaded picture (api/mock-media.ts), never in a real post. */
export function gridPic(src: string): boolean {
  const url = src.trim();
  const head = (/^[^/?#]*/.exec(url)?.[0] ?? "").replace(/[\s\x00-\x1f\x7f]/g, "");
  const colon = head.indexOf(":");
  if (colon >= 0 && !["http", "https", "blob"].includes(head.slice(0, colon).toLowerCase())) return false;
  const bare = url.replace(/#(wide|full)$/, "").toLowerCase();
  return !bare.endsWith(".mp4") && !bare.endsWith(".webm");
}

/** Paragraphs (first and last line, from the syntax tree, so a heading, fence, rule or table
 * ends one as it does for the renderer) of 2+ lines that are each one grid picture: the albums. */
export function albumRuns(paragraphs: readonly [number, number][], pics: ReadonlyMap<number, LinePic>): [number, number][] {
  return paragraphs.filter(([a, z]) => {
    if (z <= a) return false;
    for (let n = a; n <= z; n++) {
      const p = pics.get(n);
      if (!p || !gridPic(p.src)) return false;
    }
    return true;
  });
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
    // Blank or spaces only is no description, as for the renderer (`alt.trim().is_empty()`).
    const missing = this.pics.filter((p) => !p.alt.trim()).length;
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
