/**
 * One walk over the parsed body before it is converted: what cannot be kept is taken out and
 * reported, players become addresses, and what the converter needs to know about a node's
 * surroundings is written down. It changes the inert parsed copy only, never the page.
 */
import { BLOCK, marks } from "../editor/paste-md.ts";
import type { Issues } from "./issues.ts";
import { BOLD, ITALIC, MARK, STRIKE, UNDERLINE } from "./marks.ts";
import { NOSCRIPT, addresses, fileName, playerSettings, sameFile, videoPage } from "./urls.ts";

/** A video the reader can play: written with picture syntax (guides/media-files.md). */
export const VIDEO = "PLUMB-VIDEO";

export interface Surroundings {
  /** Text nodes whose newlines WordPress turns into breaks and paragraphs. */
  wrapped: WeakSet<Node>;
  /** The language a block's comment names, by its `<pre>`. */
  language: WeakMap<Element, string>;
  /** The highest heading level in the body, 0 for none, and the lowest. */
  highest: number;
  lowest: number;
}

const DROPPED = new Set(["SCRIPT", "STYLE", "TEMPLATE", "TITLE", "SVG", "CANVAS", "MATH", "FORM", "INPUT", "SELECT", "TEXTAREA", "OBJECT", "EMBED", "APPLET", "FRAME", "FRAMESET", "IFRAME", "NOSCRIPT", "MAP"]);
/** How html.ts renames elements that are slow to take out. */
export const RENAMED = /^GONE-/;
/** Lines are never broken in there. */
const QUIET = new Set(["PRE", "TABLE", "UL", "OL", "H1", "H2", "H3", "H4", "H5", "H6"]);
/** Blocks with a comment and no content that lose nothing. */
const EMPTY_BLOCKS = new Set(["more", "nextpage", "spacer", "separator", "footnotes", "paragraph"]);

const BLOCKS = Array.from(BLOCK).join(",");
/** Of a block's pictures, how many are compared with its background: nested blocks would each compare all. */
const FIRST = 20;
/** Boxes a picture may be put into. */
const BOX = /^(?:DIV|SECTION|ARTICLE|FIGURE|HEADER|FOOTER|MAIN|ASIDE|P)$/;

interface Place {
  quiet: boolean;
  /** In a Verse block: a poem, whose lines count although it is a `<pre>` in a block. */
  verse?: boolean;
  heading?: { el: Element; tail: Element };
  link?: { el: Element; boxed: boolean };
  /** The picture behind a block around this place, already kept or reported. */
  behind?: string;
}

/** WebKit walks all siblings when a text gets another text for a neighbor: 800 KB of forms and words took 15 seconds. */
function takeOut(el: Element): void {
  if (el.previousSibling?.nodeType === 3 && el.nextSibling?.nodeType === 3) el.replaceWith(el.ownerDocument.createElement("span"));
  else el.remove();
}

/** The first of a subtree's text, for a report. */
export function peek(root: Node, max = 200): string {
  let out = "";
  for (const todo = [root]; todo.length && out.length < max; ) {
    const n = todo.pop() as Node;
    if (n.nodeType === 3) out += `${(n.nodeValue ?? "").trim()} `;
    const kids = n.childNodes;
    for (let i = Math.min(kids.length, max) - 1; i >= 0; i--) todo.push(kids[i] as Node);
  }
  return out.replace(/\s+/g, " ").trim();
}

export function hasText(root: Node): boolean {
  for (const todo = [root]; todo.length; ) {
    const n = todo.pop() as Node;
    if (n.nodeType === 3 && (n.nodeValue ?? "").trim()) return true;
    for (const c of Array.from(n.childNodes)) todo.push(c);
  }
  return false;
}

/** An element's `style` as a browser reads it: the last of a property counts, `!important` before others. */
function cssOf(el: Element): Map<string, string> {
  const out = new Map<string, string>();
  const strong = new Set<string>();
  let one = "";
  const add = (): void => {
    const [, name, value] = /^\s*([\w-]+)\s*:([^]*)$/.exec(one) ?? [];
    one = "";
    if (!name || value === undefined) return;
    const prop = name.toLowerCase();
    const plain = value.replace(/!\s*important\s*$/i, "");
    if (plain !== value) strong.add(prop);
    else if (strong.has(prop)) return;
    out.set(prop, plain.trim().toLowerCase());
  };
  const css = (el.getAttribute("style") ?? "").replace(/\/\*[^]*?(?:\*\/|$)/g, "");
  // A `;` in a quoted or bracketed part ends nothing: `url(data:image/png;base64,...)`.
  let quote = "";
  let depth = 0;
  for (const part of css.split(/([;"'()])/)) {
    if (part === ";" && !quote && !depth) {
      add();
      continue;
    }
    one += part;
    if (quote) quote = part === quote ? "" : quote;
    else if (part === '"' || part === "'") quote = part;
    else if (part === "(") depth++;
    else if (part === ")") depth = Math.max(0, depth - 1);
  }
  add();
  return out;
}

const PASTE_STYLE: Record<string, number> = { "**": BOLD, "*": ITALIC, "~~": STRIKE };
/** The styles an element gives what is in it, by its tag or its `style`. */
export function stylesOf(el: Element): number {
  let styles = 0;
  for (const m of marks(el)) styles |= PASTE_STYLE[m] ?? 0;
  const tag = el.tagName;
  const css = (el.getAttribute("style") ?? "").toLowerCase();
  // Gutenberg colors text with a <mark> whose background is see-through: no highlight.
  if (tag === "MARK" && !/background(?:-color)?:\s*(?:transparent|rgba\(0,\s*0,\s*0,\s*0\))/.test(css)) styles |= MARK;
  // A link is underlined by the theme.
  if (tag === "U" || tag === "INS" || (tag !== "A" && /text-decoration[^;]*underline/.test(css))) styles |= UNDERLINE;
  if (!css) return styles;
  // A line drawn by an element around this one stays: CSS gives no way to take it back.
  const undrawn = /^none\b/.test(cssOf(el).get("text-decoration") ?? cssOf(el).get("text-decoration-line") ?? "");
  return styles & ~takesBack(el) & (undrawn ? ~(STRIKE | UNDERLINE) : ~0);
}
/** Bold and italic of the elements around it that an element's `style` ends. */
export function takesBack(el: Element): number {
  if (!/font-(?:weight|style)/i.test(el.getAttribute("style") ?? "")) return 0;
  const css = cssOf(el);
  const thin = /^(?:normal|lighter|initial|[1-5]?\d?\d)$/.test(css.get("font-weight") ?? "");
  return (thin ? BOLD : 0) | (/^(?:normal|initial)$/.test(css.get("font-style") ?? "") ? ITALIC : 0);
}
/** The styles of what is in an element, given those around it. */
export const stylesIn = (around: number, el: Element): number => (around & ~takesBack(el)) | stylesOf(el);

/** The picture a `style` puts behind an element, or "". */
function backgroundOf(css: string): string {
  const at = css.search(/background(?:-image)?\s*:/i);
  const m = at < 0 ? null : /url\(\s*(?:"([^"]*)"|'([^']*)'|([^()"']*))\s*\)/i.exec(css.slice(at));
  return (m?.[1] ?? m?.[2] ?? m?.[3] ?? "").trim();
}
/** Whether two addresses are one picture in any size. Without the host: one may be relative, or a CDN's. */
const samePicture = (a: string, b: string): boolean => pathOf(a) === pathOf(b);
const pathOf = (url: string): string => {
  const path = sameFile(url).replace(/^[^/]*/, "");
  // `/image.php?id=7` is told from others by what follows.
  return /\.(?:jpe?g|png|gif|webp|avif|svg|bmp)$/i.test(path) ? path : path + (/\?[^#]*/.exec(url)?.[0] ?? "");
};

const nameOf = (comment: string): string => /^\/?wp:([\w/-]+)/.exec(comment)?.[1] ?? "";
const isFree = (name: string): boolean => name === "freeform" || name === "classic";

/** The block comments that have their partner: an opening one never closed must not make the rest of the body its block. */
function paired(root: Node): WeakSet<Node> {
  const out = new WeakSet<Node>();
  const open: { node: Node; name: string }[] = [];
  const count = new Map<string, number>();
  const add = (name: string, by: number): void => void count.set(name, (count.get(name) ?? 0) + by);
  for (const todo = [root]; todo.length; ) {
    const node = todo.pop() as Node;
    const kids = Array.from(node.childNodes);
    for (let i = kids.length - 1; i >= 0; i--) todo.push(kids[i] as Node);
    if (node.nodeType !== 8) continue;
    const text = (node.nodeValue ?? "").trim();
    const name = nameOf(text);
    if (!name || isFree(name) || text.endsWith("/")) continue;
    if (!text.startsWith("/")) {
      open.push({ node, name });
      add(name, 1);
    } else if (count.get(name)) {
      for (let from = open.pop(); from; from = open.pop()) {
        add(from.name, -1);
        if (from.name !== name) continue;
        out.add(from.node).add(node);
        break;
      }
    }
  }
  return out;
}

const srcOf = (el: Element): string => {
  for (const name of ["src", "data-src", "data-lazy-src", "data", "action"]) {
    const v = el.getAttribute(name)?.trim();
    if (v && !/^about:/i.test(v)) return v;
  }
  return "";
};
export const isVerse = (el: Element): boolean => /\bwp-block-verse\b/.test(el.getAttribute("class") ?? "");
const unquote = (json: string): string => {
  try {
    return String(JSON.parse(json));
  } catch {
    return json.slice(1, -1);
  }
};
function isHidden(el: Element): boolean {
  if (el.hasAttribute("hidden")) return true;
  if (!/display|visibility/i.test(el.getAttribute("style") ?? "")) return false;
  const css = cssOf(el);
  return css.get("display") === "none" || /^(?:hidden|collapse)$/.test(css.get("visibility") ?? "");
}
const MEDIA = "img,iframe,video,audio,object,embed,gone-video,gone-audio";
/**
 * A script that loads pictures late leaves each one in a `<noscript>` after its `<img>`. Those are
 * noted on their `<img>`; the addresses of what else the element holds, which goes, are returned.
 */
function onlyInNoscript(el: Element): string[] {
  const inside = Array.from(el.querySelectorAll(MEDIA));
  if (!inside.length || hasText(el)) return [peek(el) || srcOf(el)];
  const before: Element[] = [];
  for (let e = el.previousElementSibling; e?.tagName === "IMG" && before.length < Math.min(inside.length, FIRST); e = e.previousElementSibling) before.push(e);
  return inside.flatMap((copy, i) => {
    const src = copy.tagName === "IMG" ? (addresses(copy)[0] ?? "") : srcOf(copy);
    if (copy.tagName !== "IMG") return [src];
    const names = (img: Element): string[] => addresses(img).filter((a) => !a.startsWith("data:"));
    // An `<img>` still waiting for its address is the first copy's.
    const img = before.find((b) => names(b).some((a) => samePicture(a, src))) ?? (i === 0 ? before[0] : undefined);
    if (!img) return [src];
    const named = names(img);
    if (src) img.setAttribute(NOSCRIPT, src);
    return !named.length || !src || named.some((a) => samePicture(a, src)) || copy.getAttribute("width") === "1" ? [] : [src];
  });
}
/** WordPress draws emoji as pictures of themselves. */
const isEmoji = (el: Element): boolean =>
  /\b(?:wp-smiley|emoji)\b/.test(el.getAttribute("class") ?? "") || /s\.w\.org\/images\/core\/emoji/.test(el.getAttribute("src") ?? "");

class Cleaner {
  readonly found: Surroundings = { wrapped: new WeakSet(), language: new WeakMap(), highest: 0, lowest: 0 };
  /** Open `<!-- wp:x -->` comments; `freeform` is the classic editor inside a block body and counts as none. */
  private blocks = 0;
  private language = "";
  private pairs = new WeakSet<Node>();
  /** The picture a block's comment puts behind the block, until its element comes. */
  private behind: { url: string; cover: boolean } | null = null;
  private readonly links: { el: Element; boxed: boolean }[] = [];

  /** What `player` and `media` made: a line that no link may go into. */
  private readonly players = new WeakSet<Node>();

  private readonly doc: Document;
  private readonly issues: Issues;

  constructor(doc: Document, issues: Issues) {
    this.doc = doc;
    this.issues = issues;
  }

  run(root: Element): Surroundings {
    this.pairs = paired(root);
    const todo: [Node, Place][] = [[root, { quiet: false }]];
    for (let next = todo.pop(); next; next = todo.pop()) {
      const [node, place] = next;
      if (node.nodeType === 8) this.comment(node);
      else if (node.nodeType === 3) {
        if (place.verse || (!place.quiet && this.blocks === 0)) this.found.wrapped.add(node);
      } else if (node.nodeType === 1) {
        const inside = this.element(node as Element, place);
        if (!inside) continue;
        const kids = Array.from(node.childNodes);
        for (let i = kids.length - 1; i >= 0; i--) todo.push([kids[i] as Node, inside]);
      }
    }
    this.noElement();
    for (const link of this.links) if (link.boxed) this.spread(link.el);
    return this.found;
  }

  private comment(node: Node): void {
    const text = (node.nodeValue ?? "").trim();
    if (/^\/?wp:/.test(text)) this.noElement();
    if (/^\/wp:/.test(text)) {
      if (this.pairs.has(node)) this.blocks = Math.max(0, this.blocks - 1);
      this.language = "";
      return;
    }
    if (/^more\b/.test(text)) return this.issues.add("more", text.slice(4));
    if (text === "nextpage") return this.issues.add("nextpage", "");
    const name = nameOf(text);
    if (!name) return;
    if (text.endsWith("/")) {
      if (!EMPTY_BLOCKS.has(name)) this.issues.add("block", text, name);
      return;
    }
    if (isFree(name)) return;
    if (this.pairs.has(node)) this.blocks++;
    const cover = name === "cover" || name === "cover-image";
    const url = (cover ? /"url"\s*:\s*("[^"]+")/ : /"backgroundImage"\s*:\s*\{[^{}"]*(?:"(?!url")[^"]*"[^{}"]*)*"url"\s*:\s*("[^"]+")/).exec(text)?.[1];
    if (url) this.behind = { url: unquote(url), cover };
    else if (cover && /"useFeaturedImage"\s*:\s*true/.test(text)) this.issues.add("dropped", text, "background");
    this.language = /"(?:language|lang)"\s*:\s*"([^"\\]{1,40})"/.exec(text)?.[1] ?? "";
  }

  /** A block's comment named a picture and no element followed to stand before it. */
  private noElement(): void {
    if (this.behind) this.issues.add("dropped", this.behind.url, "background");
    this.behind = null;
  }

  /** A cover's background is its picture and is kept; behind other blocks it is decoration, and reported. */
  private background(el: Element, tag: string, at: Place): void {
    const url = backgroundOf(el.getAttribute("style") ?? "") || el.getAttribute("background")?.trim() || this.behind?.url || "";
    const block = this.behind?.cover || /(?:^|\s)wp-block-cover(?:-image)?(?:\s|$)/.test(el.getAttribute("class") ?? "");
    const cover = block || /(?:^|\s)wp-block-cover__image-background(?:\s|$)/.test(el.getAttribute("class") ?? "");
    this.behind = null;
    if (!url || (!block && at.behind && samePicture(at.behind, url))) return;
    at.behind = url;
    // Usually the block shows it with an element of its own.
    if (Array.from(el.querySelectorAll("img,video,source")).slice(0, FIRST).some((e) => addresses(e).some((a) => samePicture(a, url)))) return;
    if (!cover || !BOX.test(tag)) return this.issues.add("dropped", url, "background");
    const img = this.doc.createElement("img");
    img.setAttribute("src", url);
    el.prepend(img);
  }

  /** Handles one element; the place its children stand in, or null when they are done with. */
  private element(el: Element, place: Place): Place | null {
    const tag = el.tagName.toUpperCase().replace(RENAMED, "");
    const at: Place = { ...place };
    if (tag !== "BODY" && isHidden(el)) {
      const media = el.matches(MEDIA) ? el : el.querySelector(MEDIA);
      if (media || hasText(el)) this.issues.add("dropped", peek(el) || srcOf(media ?? el), "hidden");
      takeOut(el);
      return null;
    }
    if (DROPPED.has(tag)) {
      this.drop(el, tag, place);
      return null;
    }
    if (tag === "VIDEO" || tag === "AUDIO") {
      this.media(el, tag.toLowerCase(), place);
      return null;
    }
    if (tag === "IMG" && isEmoji(el) && el.getAttribute("alt")) {
      const text = this.doc.createElement("span");
      text.textContent = el.getAttribute("alt");
      el.replaceWith(text);
      return null;
    }
    this.background(el, tag, at);
    if (BLOCK.has(tag) && at.link) at.link.boxed = true;
    if (QUIET.has(tag)) at.quiet = true;
    if (tag === "PRE") at.verse = isVerse(el);
    if (/^H[1-6]$/.test(tag)) {
      const level = Number(tag.charAt(1));
      this.found.highest = Math.min(this.found.highest || 6, level);
      this.found.lowest = Math.max(this.found.lowest, level);
      at.heading = { el, tail: el };
    } else if (tag === "A") {
      if (!at.link) {
        at.link = { el, boxed: false };
        this.links.push(at.link);
      }
    } else if (tag === "PRE" && this.language) this.found.language.set(el, this.language);
    else if (tag === "IMG" && place.heading) this.afterHeading(el, place);
    else if (tag === "UL" || tag === "OL") this.wrapStrays(el);
    return at;
  }

  private drop(el: Element, tag: string, place: Place): void {
    let src = srcOf(el);
    if (tag === "OBJECT") src ||= el.querySelector("param[name=movie]")?.getAttribute("value") ?? el.querySelector("embed")?.getAttribute("src") ?? "";
    const page = /^(IFRAME|OBJECT|EMBED)$/.test(tag) ? videoPage(src) : null;
    if (page) return this.player(el, src, page, place);
    for (const lost of tag === "NOSCRIPT" ? onlyInNoscript(el) : [src || peek(el) || srcOf(el.querySelector("img") ?? el)]) this.issues.add("dropped", lost, tag.toLowerCase());
    takeOut(el);
  }

  private media(el: Element, kind: string, place: Place): void {
    const src = srcOf(el) || srcOf(el.querySelector("source") ?? el) || (el.querySelector("a")?.getAttribute("href") ?? "");
    const page = videoPage(src);
    if (page) return this.player(el, src, page, place);
    if (!src) {
      this.issues.add("dropped", peek(el), kind);
      return takeOut(el);
    }
    if (kind === "video" && /\.(mp4|webm)([?#]|$)/i.test(src)) {
      const video = this.doc.createElement(VIDEO);
      video.setAttribute("src", src);
      video.setAttribute("alt", el.getAttribute("aria-label") ?? el.getAttribute("title") ?? "");
      return this.replace(el, video, place);
    }
    this.issues.add("media_link", src, kind);
    const link = this.doc.createElement("a");
    link.setAttribute("href", src);
    link.textContent = fileName(src);
    const p = this.doc.createElement("p");
    p.appendChild(link);
    this.replace(el, p, place);
  }

  private player(el: Element, src: string, page: string, place: Place): void {
    for (const s of playerSettings(src)) this.issues.add("player_setting", src, s);
    const p = this.doc.createElement("p");
    p.textContent = page;
    this.replace(el, p, place);
  }

  /** A block cannot stand in a heading or a link: it goes after the one and ends the other. */
  private replace(el: Element, by: Element, place: Place): void {
    if (place.link) {
      place.link.boxed = true;
      const to = place.link.el.getAttribute("href")?.trim();
      if (to) this.issues.add("link_lost", to);
    }
    this.players.add(by);
    el.replaceWith(by);
    if (place.heading) this.moveOut(by, place.heading);
  }

  private moveOut(el: Element, heading: { tail: Element }): void {
    heading.tail.after(el);
    heading.tail = el;
  }

  /** A picture in a heading becomes a figure after it, its link with it. */
  private afterHeading(img: Element, place: Place): void {
    const link = place.link?.el.cloneNode(false) as Element | undefined;
    link?.appendChild(img);
    if (place.heading) this.moveOut(link ?? img, place.heading);
  }

  /** Text or a paragraph straight in a list, which only items may be: it becomes one. */
  private wrapStrays(list: Element): void {
    for (const child of Array.from(list.childNodes)) {
      const tag = (child as Element).tagName;
      const stray = child.nodeType === 3 ? (child.nodeValue ?? "").trim() !== "" : child.nodeType === 1 && tag !== "LI" && tag !== "UL" && tag !== "OL";
      if (!stray) continue;
      const li = this.doc.createElement("li");
      child.replaceWith(li);
      li.appendChild(child);
    }
  }

  /** The text and pictures beside those lines get it one by one; where a link cannot stand, it is reported there. */
  private linkRest(link: Element): void {
    for (const todo = Array.from(link.childNodes); todo.length; ) {
      const n = todo.pop() as Node;
      if (this.players.has(n)) continue;
      if (n.nodeType === 3 ? (n.nodeValue ?? "").trim() : (n as Element).tagName === "IMG") {
        const copy = link.cloneNode(false);
        n.parentNode?.replaceChild(copy, n);
        copy.appendChild(n);
      } else if ((n as Element).tagName !== "A") for (const c of Array.from(n.childNodes)) todo.push(c);
    }
  }

  /** `<a><h2>x</h2><p>y</p></a>`: Markdown links lines, not blocks, so each line gets the link. */
  private spread(link: Element): void {
    for (const el of Array.from(link.querySelectorAll("p,h1,h2,h3,h4,h5,h6,div,li,dt,dd,figcaption"))) {
      // A link inside a table may stand in another link, but not in Markdown's.
      if (this.players.has(el) || el.querySelector(`${BLOCKS},A`) || !hasText(el)) continue;
      const copy = link.cloneNode(false);
      for (let c = el.firstChild; c; c = el.firstChild) copy.appendChild(c);
      el.appendChild(copy);
    }
    this.linkRest(link);
    link.removeAttribute("href");
  }
}

export const clean = (doc: Document, root: Element, issues: Issues): Surroundings => new Cleaner(doc, issues).run(root);
