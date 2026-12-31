/**
 * Turns the ranges `scan.ts` finds in a WordPress export into typed records, one at a time
 * (docs/decisions/2026-12-31-wordpress-import.md). Values are as WordPress wrote them: the body is
 * still HTML with block comments.
 */

import { MAX_ITEM_BYTES, errorDetail, scan, type ByteRange, type ExportFile, type ScanEnd, type ScanIssue, type ScanOptions } from "./scan.ts";

export interface WxrTerm {
  /** The taxonomy: `category`, `post_tag`, or one a theme or plugin added. */
  domain: string;
  slug: string;
  name: string;
}

/** A term as the header lists it. */
export interface WxrHeaderTerm extends WxrTerm {
  /** `wp:term_id`, 0 when it is missing. */
  id: number;
  /** The parent's slug, "" for none. */
  parent: string;
  /** Whether the old site had a description for it. */
  described: boolean;
}

export interface WxrHeader {
  version: string;
  /** `link`: the address of the blog's home page. */
  link: string;
  /** `wp:base_site_url`: on a multisite network, the network's main site. */
  siteUrl: string;
  /** `wp:base_blog_url`: the blog that was exported. */
  blogUrl: string;
  language: string;
  categories: WxrHeaderTerm[];
  tags: WxrHeaderTerm[];
  /** Terms of the taxonomies a theme or plugin added (`<wp:term>`). */
  terms: WxrHeaderTerm[];
  /** The export's own namespace declarations; an item cut out of the file cannot be parsed without them. */
  namespaces: string;
}

export interface WxrItem {
  id: number;
  /** `post`, `page`, `attachment`, or any other type the site had. */
  type: string;
  status: string;
  title: string;
  slug: string;
  body: string;
  excerpt: string;
  /** `wp:post_date_gmt` in ms; null when it is zero (a draft never published) or no real date. */
  date: number | null;
  link: string;
  /** Whether a password is set; the password itself is not kept. */
  hasPassword: boolean;
  /** The parent's id, 0 for none. */
  parent: number;
  terms: WxrTerm[];
  /** The attachment id of the featured picture. */
  thumbnailId: number | null;
  /** Where an attachment's file was. */
  attachmentUrl: string | null;
  /** An attachment's description for readers who do not see it (`_wp_attachment_image_alt`). */
  alt: string;
  /** The post's `footnotes` field: JSON, as WordPress stores it. */
  footnotes: string;
  /** `wp:menu_order`: the place among a gallery's pictures, or among pages. */
  menuOrder: number;
  sticky: boolean;
  /** The login of the post's author. */
  creator: string;
  /** How many comments and pingbacks came with it; none of them is read. */
  comments: number;
  commentsOpen: boolean;
  /** Fields of plugins, themes or the owner, which nothing here reads. */
  customFields: number;
}

/** `item_malformed`: not well-formed XML, or without an id, type, status or password field. `item_encoding`: not UTF-8. */
export type ItemIssue = ScanIssue | "item_malformed" | "item_encoding";
export type ExportEnd = ScanEnd | "header_malformed";

export type ExportEvent =
  | { kind: "header"; header: WxrHeader }
  | { kind: "item"; index: number; range: ByteRange; item: WxrItem }
  | { kind: "issue"; code: ItemIssue; index: number; range: ByteRange; detail?: string }
  /** `covers` items stand in one range and cannot be told apart safely; `ids` are the post ids seen in it. */
  | { kind: "issue"; code: "item_merged"; index: number; range: ByteRange; covers: number; ids: number[] }
  | { kind: "end"; code: ExportEnd; detail?: string };

type Failed<C> = { ok: false; code: C; detail: string };
export type HeaderResult = { ok: true; header: WxrHeader } | Failed<"header_malformed" | "not_wxr" | "unreadable">;
export type ItemResult =
  | { ok: true; item: WxrItem }
  | Failed<"item_malformed" | "item_encoding" | "unreadable">
  | { ok: false; code: "item_merged"; covers: number; ids: number[] };

const CLOSE = "</channel></rss>";

type SliceResult = { ok: true; text: string } | Failed<"encoding" | "unreadable">;

async function readSlice(file: ExportFile, range: ByteRange): Promise<SliceResult> {
  let bytes: ArrayBuffer;
  try {
    bytes = await file.slice(range.start, range.end).arrayBuffer();
  } catch (e) {
    return { ok: false, code: "unreadable", detail: errorDetail(e) };
  }
  try {
    // Fatal: the default turns bad bytes into U+FFFD, and the post would lose letters unnoticed.
    return { ok: true, text: new TextDecoder("utf-8", { fatal: true }).decode(bytes) };
  } catch (e) {
    return { ok: false, code: "encoding", detail: errorDetail(e) };
  }
}

// Exactly the characters XML 1.0 forbids (lone surrogates cannot come out of UTF-8).
const FORBIDDEN = /[\0-\x08\x0b\x0c\x0e-\x1f\ufffe\uffff]/g;
const strip = (s: string): string => s.replace(FORBIDDEN, "");
const legal = (n: number): boolean =>
  n === 9 || n === 10 || n === 13 || (n >= 0x20 && n < 0xd800) || (n > 0xdfff && n < 0xfffe) || (n > 0xffff && n <= 0x10ffff);

/**
 * Drops the control characters XML forbids, and references to them. WordPress lets them into posts
 * (pasted text) and exports them as they are, and one makes a browser refuse the whole item.
 */
function cleanXml(xml: string): string {
  if (xml.search(FORBIDDEN) < 0 && !xml.includes("&#")) return xml;
  const opening = /<!\[CDATA\[|<!--|<\?/g;
  let out = "";
  let from = 0;
  for (let open = opening.exec(xml); open; open = opening.exec(xml)) {
    const start = open.index + open[0].length;
    const close = open[0] === "<!--" ? "-->" : open[0] === "<?" ? "?>" : "]]>";
    const end = xml.indexOf(close, start);
    // Never closed: not XML whatever is done. Looking on would search to the end once per opening.
    if (end < 0) break;
    const inside = strip(xml.slice(start, end));
    // In CDATA `&#8;` is four characters of text. Dropping one must not make a new `]]>`.
    out += cleanText(xml.slice(from, open.index)) + open[0] + (close === "]]>" ? inside.replaceAll("]]>", "]]]]><![CDATA[>") : inside) + close;
    from = opening.lastIndex = end + close.length;
  }
  return out + cleanText(xml.slice(from));
}

function cleanText(text: string): string {
  const kept = text.replace(/&#(?:x([0-9a-fA-F]+)|(\d+));/g, (ref: string, hex?: string, dec?: string) => (legal(hex ? parseInt(hex, 16) : Number(dec)) ? ref : ""));
  return strip(kept);
}

/** The parsed `<channel>`, or the parser's complaint. DOMParser reports errors as an element. */
function parseChannel(xml: string): { channel: Element } | { error: string } {
  const doc = new DOMParser().parseFromString(cleanXml(xml), "application/xml");
  const error = doc.getElementsByTagName("parsererror")[0];
  if (error) return { error: (error.textContent ?? "").slice(0, 300) };
  const channel = childrenOf(doc.documentElement, "channel")[0];
  return channel ? { channel } : { error: "no channel" };
}

/** Direct children by their written name: the namespace address changes with the WXR version. */
const childrenOf = (el: Element, name: string): Element[] => Array.from(el.children).filter((c) => c.tagName === name);
const textOf = (el: Element, name: string): string => childrenOf(el, name)[0]?.textContent ?? "";

/** WordPress stores a slug outside ASCII as %XX; one that does not decode is kept as written. */
function decodeSlug(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

/** "2020-01-31 09:05:00" as ms; null for zeros and for days that do not exist. */
function gmtDate(raw: string): number | null {
  const m = /^(\d{4})-(\d\d)-(\d\d) (\d\d):(\d\d):(\d\d)$/.exec(raw.trim());
  if (!m) return null;
  const ms = Date.parse(`${m[1]}-${m[2]}-${m[3]}T${m[4]}:${m[5]}:${m[6]}Z`);
  // Date.parse may roll 30 February over to March instead of refusing it.
  return !Number.isNaN(ms) && new Date(ms).toISOString().slice(0, 19).replace("T", " ") === raw.trim() ? ms : null;
}

/** A whole number above 0, or null. */
function idOf(raw: string): number | null {
  const n = /^\d+$/.test(raw.trim()) ? Number(raw) : 0;
  return n > 0 && Number.isSafeInteger(n) ? n : null;
}

const escapeAttr = (s: string): string => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/"/g, "&quot;");

function namespacesOf(channel: Element): string {
  const found = new Map<string, string>();
  for (const el of [channel.parentElement, channel]) {
    for (const a of Array.from(el?.attributes ?? [])) if (/^xmlns(:|$)/.test(a.name)) found.set(a.name, a.value);
  }
  return Array.from(found, ([name, value]) => ` ${name}="${escapeAttr(value)}"`).join("");
}

/** Reads what comes before the first item. */
export async function readHeader(file: ExportFile, range: ByteRange): Promise<HeaderResult> {
  const slice = await readSlice(file, range);
  if (!slice.ok) return { ...slice, code: slice.code === "encoding" ? "header_malformed" : slice.code };
  // Blank lines before `<?xml` (a plugin's stray output) are an error to the parser, harmless to us.
  const parsed = parseChannel(slice.text.trimStart() + CLOSE);
  if ("error" in parsed) return { ok: false, code: "header_malformed", detail: parsed.error };
  const { channel } = parsed;
  const version = textOf(channel, "wp:wxr_version").trim();
  if (!version) return { ok: false, code: "not_wxr", detail: "no wp:wxr_version" };
  const terms = (el: string, domain: string | null, slug: string, name: string, about: string, parent = ""): WxrHeaderTerm[] =>
    childrenOf(channel, el).map((c) => ({
      domain: domain ?? textOf(c, "wp:term_taxonomy"),
      slug: decodeSlug(textOf(c, slug)),
      name: textOf(c, name),
      id: idOf(textOf(c, "wp:term_id")) ?? 0,
      parent: parent && decodeSlug(textOf(c, parent)),
      described: textOf(c, about).trim() !== "",
    }));
  return {
    ok: true,
    header: {
      version,
      link: textOf(channel, "link").trim(),
      siteUrl: textOf(channel, "wp:base_site_url").trim(),
      blogUrl: textOf(channel, "wp:base_blog_url").trim(),
      language: textOf(channel, "language").trim(),
      categories: terms("wp:category", "category", "wp:category_nicename", "wp:cat_name", "wp:category_description", "wp:category_parent"),
      tags: terms("wp:tag", "post_tag", "wp:tag_slug", "wp:tag_name", "wp:tag_description"),
      terms: terms("wp:term", null, "wp:term_slug", "wp:term_name", "wp:term_description", "wp:term_parent"),
      namespaces: namespacesOf(channel),
    },
  };
}

/** WordPress's own notes on a post: editing locks, sizes made, pings sent. */
const INTERNAL_FIELD = /^(?:_edit_last|_edit_lock|_thumbnail_id|_pingme|_encloseme|_wp_.*|_oembed_.*|footnotes)$/;

/** The item's `wp:postmeta`, the first of each name. */
function fieldsOf(el: Element): Map<string, string> {
  const out = new Map<string, string>();
  for (const m of childrenOf(el, "wp:postmeta")) {
    const key = textOf(m, "wp:meta_key");
    if (!out.has(key)) out.set(key, textOf(m, "wp:meta_value"));
  }
  return out;
}

/** An item has one of each. Two mean that the tags between two items are gone and their fields are mixed. */
const ONCE = ["wp:post_id", "wp:status", "wp:post_type", "wp:post_password", "content:encoded"];

const uniqueIds = (raw: string[]): number[] => [...new Set(raw.map(idOf).filter((id) => id !== null))];

/** Reads one item from its range; also how a later run goes back to an item without a new scan. */
export async function readItem(file: ExportFile, range: ByteRange, header: WxrHeader): Promise<ItemResult> {
  const slice = await readSlice(file, range);
  if (!slice.ok) return { ...slice, code: slice.code === "encoding" ? "item_encoding" : slice.code };
  const parsed = parseChannel(`<rss${header.namespaces}><channel>${slice.text}${CLOSE}`);
  const bad = (detail: string): ItemResult => ({ ok: false, code: "item_malformed", detail });
  if ("error" in parsed) return bad(parsed.error);
  const [el, second] = childrenOf(parsed.channel, "item");
  if (!el || second) return bad("not one item");
  const covers = Math.max(...ONCE.map((name) => childrenOf(el, name).length));
  if (covers > 1) return { ok: false, code: "item_merged", covers, ids: uniqueIds(childrenOf(el, "wp:post_id").map((c) => c.textContent ?? "")) };
  const id = idOf(textOf(el, "wp:post_id"));
  const type = textOf(el, "wp:post_type").trim();
  const status = textOf(el, "wp:status").trim();
  const password = childrenOf(el, "wp:post_password")[0];
  // Without its status or password field a private post could end up public, so nothing is guessed.
  if (!id || !type || !status || !password) return bad("no wp:post_id, wp:post_type, wp:status or wp:post_password");
  const fields = fieldsOf(el);
  return {
    ok: true,
    item: {
      id,
      type,
      status,
      title: textOf(el, "title"),
      slug: decodeSlug(textOf(el, "wp:post_name")),
      body: textOf(el, "content:encoded"),
      excerpt: textOf(el, "excerpt:encoded"),
      date: gmtDate(textOf(el, "wp:post_date_gmt")),
      link: textOf(el, "link").trim(),
      hasPassword: password.textContent !== "",
      parent: idOf(textOf(el, "wp:post_parent")) ?? 0,
      terms: childrenOf(el, "category").map((c) => ({
        domain: c.getAttribute("domain") ?? "",
        slug: decodeSlug(c.getAttribute("nicename") ?? ""),
        name: c.textContent ?? "",
      })),
      thumbnailId: idOf(fields.get("_thumbnail_id") ?? ""),
      attachmentUrl: textOf(el, "wp:attachment_url").trim() || null,
      alt: fields.get("_wp_attachment_image_alt") ?? "",
      footnotes: fields.get("footnotes") ?? "",
      menuOrder: Number.parseInt(textOf(el, "wp:menu_order"), 10) || 0,
      sticky: textOf(el, "wp:is_sticky").trim() === "1",
      creator: textOf(el, "dc:creator"),
      comments: childrenOf(el, "wp:comment").length,
      commentsOpen: textOf(el, "wp:comment_status").trim() === "open",
      customFields: Array.from(fields.keys()).filter((k) => !INTERNAL_FIELD.test(k)).length,
    },
  };
}

/** The post ids written in a range that holds several items; none when it is too large to read. */
async function idsIn(file: ExportFile, range: ByteRange, max: number): Promise<number[]> {
  if (range.end - range.start > max) return [];
  const text = await file.slice(range.start, range.end).text();
  // Bounded blanks: a long run of them would be tried at every length.
  return uniqueIds(Array.from(text.matchAll(/<wp:post_id>\s{0,9}(?:<!\[CDATA\[)?\s{0,9}(\d{1,16})/g), (m) => m[1] ?? ""));
}

/** The issue for a range that holds several items, or the end when the file cannot be read any more. */
async function mergedIssue(file: ExportFile, at: { index: number; range: ByteRange }, covers: number, max: number): Promise<ExportEvent> {
  const { index, range } = at;
  try {
    return { kind: "issue", code: "item_merged", index, range, covers, ids: await idsIn(file, range, max) };
  } catch (e) {
    return { kind: "end", code: "unreadable", detail: errorDetail(e) };
  }
}

/** One scanned item as a record, or the reason it cannot be one. */
async function itemEvent(file: ExportFile, at: { index: number; range: ByteRange; mayCover?: number }, header: WxrHeader, max: number): Promise<ExportEvent> {
  const { index, range, mayCover } = at;
  const result = await readItem(file, range, header);
  if (result.ok) return { kind: "item", index, range, item: result.item };
  if (result.code === "item_merged") return { kind: "issue", code: result.code, index, range, covers: Math.max(result.covers, mayCover ?? 0), ids: result.ids };
  const { code, detail } = result;
  if (code === "unreadable") return { kind: "end", code, detail };
  return mayCover ? mergedIssue(file, at, mayCover, max) : { kind: "issue", code, index, range, detail };
}

/**
 * The whole export: its header, then each item or the reason it was left out, then `end`, which
 * comes last on every path. Nothing is thrown, and one item is in memory at a time.
 */
export async function* readExport(file: ExportFile, opts: ScanOptions = {}): AsyncGenerator<ExportEvent, void, void> {
  const max = opts.maxItemBytes ?? MAX_ITEM_BYTES;
  let header: WxrHeader | undefined;
  for await (const event of scan(file, opts)) {
    let out: ExportEvent;
    if (event.kind === "header") {
      const result = await readHeader(file, event.range);
      if (result.ok) header = result.header;
      out = result.ok ? { kind: "header", header: result.header } : { kind: "end", code: result.code, detail: result.detail };
    } else if (event.kind === "item") {
      // The scanner always sends the header before the first item.
      if (!header) continue;
      out = await itemEvent(file, event, header, max);
    } else if (event.kind === "issue" && event.code === "item_merged") {
      out = await mergedIssue(file, event, event.covers, max);
    } else {
      out = event;
    }
    if (opts.signal?.aborted) out = { kind: "end", code: "cancelled" };
    yield out;
    if (out.kind === "end") return;
  }
}
