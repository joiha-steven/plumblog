/** Pictures, figures and galleries, and the addresses they and links lead to. */
import { BLOCK } from "../editor/paste-md.ts";
import { VIDEO, hasText, peek, stylesOf, type Surroundings } from "./clean.ts";
import type { Issues } from "./issues.ts";
import { EDGE, STAND_INS, quoted, target, type Writer } from "./inline.ts";
import type { Nesting } from "./lists.ts";
import { addresses, resolve, sameFile } from "./urls.ts";

export interface Env {
  out: Writer;
  issues: Issues;
  around: Surroundings;
  nesting: Nesting;
  /** What relative addresses are relative to. */
  base: string;
  isOwn: (url: string) => boolean;
  pictures: Set<string>;
  links: Set<string>;
  /** The `[^n]` for a note's id, or null when the item does not carry its text. */
  note: (id: string) => string | null;
  shift: number;
  /** A paragraph in the styles of the blocks around it (`Nesting.style`). */
  carry: (run: string) => string;
}

/** Boxes HTML draws on lines of their own that the shared converter takes for inline ones. */
export const BOXES = new Set(["CENTER", "DETAILS", "SUMMARY", "NAV", "FIELDSET", "LEGEND", "HGROUP", "MENU", "DIALOG", "SEARCH", "NOFRAMES", "OPTGROUP", "CAPTION"]);
export const CELLS = new Set(["TR", "TD", "TH", "THEAD", "TBODY", "TFOOT", "CAPTION"]);

export const textOf = (env: Env, node: Node): string => {
  const s = (node.nodeValue ?? "").replace(STAND_INS, "");
  return env.around.wrapped.has(node) ? s : s.replace(/\n/g, " ");
};

/** A subtree's text without recursion, its blocks kept apart. */
export const flat = (root: Node): string => {
  let s = "";
  for (const todo: (Node | string)[] = [root]; todo.length; ) {
    const n = todo.pop() as Node | string;
    if (typeof n === "string") s += n;
    else if (n.nodeType === 3) s += (n.nodeValue ?? "").replace(STAND_INS, "").replace(/\n/g, " ");
    else if (n.nodeType === 1) {
      const { tagName } = n as Element;
      const apart = BLOCK.has(tagName) || CELLS.has(tagName) || BOXES.has(tagName) || tagName === "BR";
      if (apart) todo.push(" ");
      const kids = n.childNodes;
      for (let i = kids.length - 1; i >= 0; i--) todo.push(kids[i] as Node);
      if (apart) s += " ";
    }
  }
  return s;
};

/** A picture as Markdown, or null when its address cannot be used (reported). */
const image = (env: Env, el: Element, caption: string): { md: string; inline: string } | null => {
  const attrs = addresses(el);
  const urls = attrs.map((u) => resolve(u, env.base, true)).filter((u) => u !== null);
  // Lazy loading leaves a placeholder in `src` and the picture in a data attribute.
  const src = urls.find((u) => !/(?:blank|placeholder|spacer|1x1)[\w-]*\.(?:gif|png|svg)$/i.test(u)) ?? urls[0];
  if (!src) {
    if (attrs.length) env.issues.add("picture_unsafe", attrs[0] ?? "");
    else env.issues.add("picture_missing", el.getAttribute("alt") ?? "");
    return null;
  }
  const url = target(src);
  env.pictures.add(url);
  const alt = `![${env.out.escape((el.getAttribute("alt") ?? "").replace(STAND_INS, "").replace(/\s+/g, " ").trim())}](${url}`;
  return { md: `${alt}${caption.trim() ? quoted(caption) : ""})`, inline: `${alt})${caption.trim() ? ` ${env.out.escape(caption)}` : ""}` };
};

/** Whether a link around a picture only opens it: WordPress's page for it, or the same picture in any size. */
const opens = (env: Env, link: Element, raw: string, img: Element): boolean => {
  if (/(?:^|\s)attachment(?:\s|$)/.test(link.getAttribute("rel") ?? "")) return true;
  const url = resolve(raw, env.base);
  if (url === null) return false;
  if (env.isOwn(url) && /[?&]attachment_id=\d|\/attachment\/[^/]/.test(url)) return true;
  const file = sameFile(url);
  return addresses(img).some((a) => sameFile(resolve(a, env.base, true) ?? "") === file);
};

/** The address a link leads to, or null when the link goes (reported, unless it only opens the picture `img`). */
export const href = (env: Env, link: Element | undefined, img?: Element): string | null => {
  const raw = link?.getAttribute("href")?.trim();
  if (!link || !raw || (img && opens(env, link, raw, img))) return null;
  if (raw.startsWith("#")) {
    env.issues.add("link_anchor", raw);
    return null;
  }
  const url = resolve(raw, env.base);
  if (url === null) {
    env.issues.add("link_unsafe", raw);
    return null;
  }
  const written = target(url);
  if (env.isOwn(url)) env.links.add(written);
  return written;
};

export const picture = (env: Env, el: Element, link: Element | undefined, caption: string): string => {
  const alt = (el.getAttribute("alt") ?? "").replace(STAND_INS, "");
  const src = el.getAttribute("src") ?? "";
  if (el.getAttribute("width") === "1" && el.getAttribute("height") === "1") {
    env.issues.add("dropped", src, "pixel");
    return "";
  }
  const pic = image(env, el, caption);
  const to = href(env, link, el);
  if (to && (!pic || caption.trim())) env.issues.add("link_lost", to);
  if (!pic) return [alt, caption].filter(Boolean).join(EDGE);
  const linked = to && !caption.trim() ? `[${pic.inline}](${to})` : "";
  const width = Number(el.getAttribute("width") ?? 0);
  // An icon in a sentence stays in it: the renderer keeps such a picture small.
  if (width > 0 && width <= 64) return env.out.atom({ md: linked || pic.inline });
  return env.out.atom({ md: linked || pic.md, inline: linked || pic.inline });
};

/** Figures and galleries: each picture alone with its caption, or a grid when none has one. */
export const figure = (env: Env, el: Element): string | undefined => {
  if (!el.querySelector(`img,${VIDEO.toLowerCase()}`) || el.querySelector("pre,table,blockquote")) return undefined;
  const pics: { el: Element; fig: Element; link: Element | undefined }[] = [];
  const inCaption: Element[] = [];
  const captions = new Map<Element, string>();
  let rest = "";
  // A caption is plain text (crates/markdown/src/html.rs), and so is what stands loose in a figure.
  const flattened = (e: Element): void => {
    const to = e.tagName === "A" ? (e.getAttribute("href") ?? "") : "";
    const styles = stylesOf(e);
    if (!(to || styles) || !hasText(e)) return;
    if (to) env.issues.add("link_lost", to);
    env.out.lose(styles, peek(e));
  };
  const todo: { n: Node; fig: Element; link: Element | undefined }[] = [{ n: el, fig: el, link: undefined }];
  for (let at = todo.pop(); at; at = todo.pop()) {
    const { n, fig, link } = at;
    if (n.nodeType === 3) rest += textOf(env, n);
    if (n.nodeType !== 1) continue;
    const e = n as Element;
    if (e.tagName === "IMG" || e.tagName === VIDEO) pics.push({ el: e, fig, link });
    else if (e.tagName === "FIGCAPTION") {
      captions.set(fig, `${captions.get(fig) ?? ""} ${flat(e)}`.trim());
      for (const c of [e, ...Array.from(e.querySelectorAll("*"))]) {
        if (c.tagName === "IMG" || c.tagName === VIDEO) inCaption.push(c);
        const to = c.tagName === "A" && !hasText(c) && c.querySelector("img") ? c.getAttribute("href")?.trim() : "";
        if (to) env.issues.add("link_lost", to);
        flattened(c);
      }
    } else {
      if (e !== el) flattened(e);
      const inside = { fig: e.tagName === "FIGURE" || e.tagName === "LI" ? e : fig, link: e.tagName === "A" ? e : link };
      const kids = Array.from(e.childNodes);
      for (let i = kids.length - 1; i >= 0; i--) todo.push({ n: kids[i] as Node, ...inside });
      if (e !== el && (BLOCK.has(e.tagName) || e.tagName === "BR")) rest += " ";
    }
  }
  // `[caption]` holds its caption as loose text after the picture.
  if (rest.trim() && pics.length === 1 && /\bwp-caption\b/.test(el.getAttribute("class") ?? "") && !captions.has(el)) {
    captions.set(el, rest);
    rest = "";
  }
  const own = (fig: Element): string => (fig !== el || pics.length === 1 ? (captions.get(fig) ?? "") : "");
  // The renderer draws no caption in a list whose items have no blank line between them: there it is a paragraph.
  const apart = env.nesting.lists > 0;
  const written = pics
    .flatMap((p) => (apart ? [picture(env, p.el, p.link, ""), own(p.fig)] : [picture(env, p.el, p.link, own(p.fig))]))
    .map(env.out.paragraph)
    .filter(Boolean);
  const grid = written.length > 1 && !pics.some((p) => p.el.tagName === VIDEO) && written.every((md) => /^!\[(?:[^\]\\]|\\.)*\]\([^\s)]*\)$/.test(md));
  for (const img of inCaption) written.push(env.out.paragraph(picture(env, img, undefined, "")));
  const after = pics.length > 1 && captions.has(el) ? (captions.get(el) ?? "") : "";
  env.nesting.written++;
  if (captions.size) env.out.lose(env.nesting.style, Array.from(captions.values()).join(" "));
  return [written.join(grid ? "\n" : "\n\n"), env.carry(after), env.carry(rest)].filter(Boolean).join("\n\n");
};
