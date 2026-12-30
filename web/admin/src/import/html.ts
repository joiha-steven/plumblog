/**
 * One WordPress body to plumblog Markdown, in the browser (docs/decisions/2026-12-31-wordpress-import.md).
 * The body is untrusted: it is parsed into an inert document, which runs no script and loads no
 * picture, and nothing of it is put into the page.
 */
import { htmlToMarkdown, type Rules } from "../editor/paste-md.ts";
import { clean, peek } from "./clean.ts";
import { rulesFor } from "./elements.ts";
import { pairsIn, writer } from "./inline.ts";
import { issues, type ConvertIssue, type Issues } from "./issues.ts";
import { flat, type Env } from "./pictures.ts";
import { expandShortcodes, type GallerySource } from "./shortcodes.ts";
import { ownSite, playerSettings } from "./urls.ts";

export type { ConvertIssue, IssueCode } from "./issues.ts";
export type { Attachment } from "./shortcodes.ts";

export interface ConvertContext extends GallerySource {
  /** The old site's addresses (the export's site and blog URL): links there are the import's to rewrite. */
  siteUrls: string[];
  /** The post's own address, which relative ones start from; the first site URL without it. */
  link?: string;
  /** The post's `footnotes` field as WordPress stores it: `[{"id":"...","content":"..."}]`. */
  footnotes?: string;
}

export interface Converted {
  markdown: string;
  issues: ConvertIssue[];
  /** Picture and video addresses, each exactly as it stands in the Markdown. */
  pictures: string[];
  /** Links to the old site, exactly as they stand in the Markdown. */
  links: string[];
}

/** Chromium walks the whole tree for each of these taken out of it: 40,000 forms took 10 seconds. */
const SLOW = /<(\/?)(?=(?:form|video|audio)[\s>/])/iy;
const MANY = 500;
/** Elements whose content is text, up to their own end tag. */
const RAW = /^<(script|style|textarea|title|xmp|iframe|noembed|noframes)(?=[\s>/])/i;

/** SLOW elements under another name, and nothing else: `alt="use <form > here"` and comments stay. */
function renamed(html: string): string {
  let out = "";
  let from = 0;
  const past = (what: RegExp, at: number): number => {
    what.lastIndex = at;
    return what.exec(html) ? what.lastIndex : html.length;
  };
  /** Past the tag at `at`: a quote counts only at the start of a value, so `<p don't>` ends there. */
  const tagEnd = (at: number): number => {
    const stop = /=\s*(?:(["'])|[^\s>]*)|>/g;
    stop.lastIndex = at;
    for (let m = stop.exec(html); m; m = stop.exec(html)) {
      if (m[0] === ">") return stop.lastIndex;
      if (m[1]) stop.lastIndex = html.indexOf(m[1], stop.lastIndex) + 1 || html.length;
    }
    return html.length;
  };
  const next = /<(?=[a-z/!?])/gi;
  for (let m = next.exec(html); m; m = next.exec(html)) {
    const at = m.index;
    if (html.startsWith("<!--", at)) next.lastIndex = past(/--!?>/g, at + 2);
    else if (!/^<\/?[a-z]/i.test(html.slice(at, at + 3))) next.lastIndex = past(/>/g, at);
    else {
      SLOW.lastIndex = at;
      const slow = SLOW.exec(html);
      if (slow) {
        out += `${html.slice(from, at)}<${slow[1]}gone-`;
        from = at + slow[0].length;
      }
      next.lastIndex = tagEnd(at);
      const raw = RAW.exec(html.slice(at, at + 12))?.[1];
      if (raw) next.lastIndex = Math.max(past(new RegExp(`</${raw}(?=[\\s>/])`, "gi"), next.lastIndex) - raw.length - 2, next.lastIndex);
    }
  }
  return out + html.slice(from);
}

function parse(source: string): Document {
  // By another name they are plain elements to the browser, and clean.ts knows them. Few keep theirs:
  // the parser closes a real form where a custom element would swallow what follows a stray end tag.
  const html = (source.match(/<\/?(?:form|video|audio)[\s>/]/gi)?.length ?? 0) > MANY ? renamed(source) : source;
  // The leading <br> keeps a `<frameset>` in the body from replacing it; a first break is never shown.
  return new DOMParser().parseFromString(`<!doctype html><body><br>${html}`, "text/html");
}

/** Browsers cap a tree's depth but still search every open element per tag: past this many, minutes. */
const MAX_OPEN = 5000;
/** Tags with no end, and those the next one of their kind ends. */
const ENDLESS = /^(?:area|base|br|col|embed|hr|img|input|link|meta|param|source|track|wbr|p|li|dt|dd|tr|td|th|thead|tbody|tfoot|option|optgroup|rt|rp)$/;

/** Whether more than MAX_OPEN elements would be open at once, by name, so a stray end tag hides none. */
function tooDeep(html: string): boolean {
  const open = new Map<string, number>();
  let all = 0;
  for (const m of html.matchAll(/<(\/?)([a-z][a-z\d:-]*)/gi)) {
    const name = (m[2] ?? "").toLowerCase();
    if (ENDLESS.test(name)) continue;
    const n = open.get(name) ?? 0;
    if (m[1] && !n) continue;
    open.set(name, m[1] ? n - 1 : n + 1);
    all += m[1] ? -1 : 1;
    if (all > MAX_OPEN) return true;
  }
  return false;
}

/** The notes by id; none when the field is missing or not what WordPress writes. */
function notesOf(raw: string | undefined): Map<string, string> {
  const out = new Map<string, string>();
  try {
    const list: unknown = JSON.parse(raw || "[]");
    for (const n of Array.isArray(list) ? list : []) {
      const { id, content } = (n ?? {}) as { id?: unknown; content?: unknown };
      if (typeof id === "string" && typeof content === "string") out.set(id, content);
    }
  } catch {
    // Each reference without its text is reported as `footnote`.
  }
  return out;
}

export function convertBody(body: string, context: ConvertContext): Converted {
  const found = issues();
  const pictures = new Set<string>();
  const links = new Set<string>();
  let markdown = "";
  try {
    markdown = convert(body, context, { found, pictures, links });
  } catch (e) {
    found.add("failed", e instanceof Error ? `${e.name}: ${e.message}` : String(e));
    pictures.clear();
    links.clear();
  }
  return { markdown, issues: found.list(), pictures: Array.from(pictures), links: Array.from(links) };
}

function convert(body: string, context: ConvertContext, to: { found: Issues; pictures: Set<string>; links: Set<string> }): string {
  const { found } = to;
  let html = expandShortcodes(body.replace(/\r\n?/g, "\n"), context, found);
  if (tooDeep(html)) {
    html = html.replace(/<[^<>]*>/g, " ");
    found.add("nested_too_deep", html);
  }
  const doc = parse(html);
  const around = clean(doc, doc.body, found);
  // The title is the page's only top heading (guides/import.md): the body's highest one becomes `##`.
  const shift = around.highest ? 2 - around.highest : 0;
  if (around.lowest + shift > 6) found.add("heading_level", peek(doc.querySelector("h6") ?? doc.body));

  const notes = notesOf(context.footnotes);
  /** The notes referred to, by id, in order; their numbers. */
  const used = new Map<string, number>();
  const written = `${body} ${context.footnotes ?? ""}`;
  // The source too: descriptions and captions stand in attributes.
  const sources = [flat(doc.body), written].map((s) => pairsIn(s, /<(?:mark|ins|u)[\s>]|underline/i.test(written), /<(?:del|s|strike)[\s>]|line-through/i.test(written)));
  const pairs = { tilde: sources.some((p) => p.tilde), dollar: sources.some((p) => p.dollar), marks: sources.some((p) => p.marks) };
  const out = writer(
    pairs,
    (style, text) => found.add("style", text, style),
    (url) => playerSettings(url).forEach((s) => found.add("player_setting", url, s)),
  );
  const env: Env = {
    out,
    carry: (run) => out.paragraph(run),
    issues: found,
    around,
    nesting: { lists: 0, quotes: 0, style: 0, written: 0 },
    base: context.link || context.siteUrls[0] || "",
    isOwn: ownSite(context.siteUrls),
    pictures: to.pictures,
    links: to.links,
    note: (id) => {
      if (!notes.has(id)) return null;
      if (!used.has(id)) used.set(id, used.size + 1);
      return `[^${used.get(id)}]`;
    },
    shift,
  };
  const parts = [htmlToMarkdown(doc.body, rulesFor(env))];
  // The list may grow while it is read: a note can refer to another.
  for (const [id, n] of used) {
    const note = parse(notes.get(id) ?? "");
    const rules: Rules = rulesFor({ ...env, around: { ...clean(note, note.body, found), wrapped: new WeakSet() } });
    parts.push(`[^${n}]: ${htmlToMarkdown(note.body, rules).split("\n").join("\n    ").trim()}`);
  }
  for (const [id, text] of notes) if (!used.has(id)) found.add("footnote", peek(parse(text).body));
  return parts.filter(Boolean).join("\n\n");
}
