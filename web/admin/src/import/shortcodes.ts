/**
 * WordPress shortcodes, on the body's text before it is parsed: `[code]` may hold raw `<`, which a
 * parser would take for tags. The known ones become HTML the rest of the converter reads; an
 * unknown one loses its tags and is reported. Tags, comments and code are passed over.
 */
import type { Issues } from "./issues.ts";
import { playerSettings, videoPage } from "./urls.ts";

/** An attachment of the export, for `[gallery]`, which names pictures by id. */
export interface Attachment {
  /** Needed to honour `[gallery exclude="..."]`. */
  id?: number;
  url: string;
  alt?: string;
  caption?: string;
}
export interface GallerySource {
  /** This post's own id: a gallery may name another post's. */
  id?: number;
  attachment?: (id: number) => Attachment | undefined;
  /** The pictures attached to this post, in order: what a `[gallery]` without ids shows. */
  attached?: () => Attachment[];
}

/** SyntaxHighlighter's shortcodes named after a language, beside `[code]` and `[sourcecode]`. */
const LANGUAGES = new Set("bash,shell,c,cpp,csharp,css,diff,go,html,java,javascript,js,json,perl,php,powershell,python,py,r,ruby,scala,sql,swift,xml,yaml".split(","));
/** WordPress knows a shortcode by its exact letters: `[Gallery]` is a word in brackets. */
const isWord = (name: string): boolean => {
  const known = name.toLowerCase();
  return known !== name && (CORE.has(known) || PLAYERS.has(known) || isCode(known) || known === "youtube" || known === "vimeo");
};
const isCode = (name: string): boolean => name === "code" || name === "sourcecode" || LANGUAGES.has(name);
/** The names WordPress registers itself: `[[x]]` stands for `[x]` with these, and is only text with another. */
const CORE = new Set(["caption", "wp_caption", "gallery", "playlist", "audio", "video", "embed"]);
/** Players whose address or file only the old site knows, when the tag does not say. */
const PLAYERS = new Set(["playlist", "audio", "video", "wpvideo", "videopress"]);
/** Their content is text to the browser or to the reader: no shortcodes in there. */
const VERBATIM = /^<(pre|code|kbd|samp|tt|script|style|textarea)(?=[\s>/])/i;

const attr = (s: string): string => s.replace(/"/g, "&quot;").replace(/</g, "&lt;");
const inText = (s: string): string => s.replace(/</g, "&lt;");

type Attrs = Record<string, string>;
function attrsOf(raw: string): Attrs {
  const out: Attrs = {};
  for (const m of raw.matchAll(/([\w-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"']+))/g)) out[(m[1] ?? "").toLowerCase()] = m[2] ?? m[3] ?? m[4] ?? "";
  return out;
}

const MEDIA = ["src", "mp4", "webm", "m4v", "ogv", "mov", "flv", "wmv", "mp3", "m4a", "ogg", "wav", "flac"];

/** What a gallery without ids shows; none when it is another post's, or when a picture held back cannot be told. */
function attached(attrs: Attrs, source: GallerySource): Attachment[] {
  if (attrs["id"] && Number(attrs["id"]) !== source.id) return [];
  const all = source.attached?.() ?? [];
  const held = (attrs["exclude"] ?? "").split(/[\s,]+/).filter(Boolean).map(Number);
  if (!held.length) return all;
  const urls = held.map((id) => source.attachment?.(id)?.url);
  if (urls.includes(undefined) && all.some((a) => a.id === undefined)) return [];
  return all.filter((a) => !(a.id !== undefined && held.includes(a.id)) && !urls.includes(a.url));
}

/** The page a `[youtube ...]` or `[vimeo ...]` leads to, when what it names is an address or an id. */
function playerPage(name: string, given: string, attrs: Attrs): string | null {
  const first = given.replace(/^[\s="']+/, "").split(/[\s"']/)[0] ?? "";
  for (const said of [first, attrs["id"], attrs["url"], attrs["src"], attrs["v"]]) {
    const url = (said ?? "").replace(/&(?:amp|#0?38);/g, "&").trim();
    if (videoPage(url)) return url;
    if (name === "youtube" && /^[\w-]{11}$/.test(url)) return `https://www.youtube.com/watch?v=${url}`;
    if (name === "vimeo" && /^\d{1,12}$/.test(url)) return `https://vimeo.com/${url}`;
  }
  return null;
}

function gallery(raw: string, attrs: Attrs, source: GallerySource, issues: Issues): string {
  const ids = (attrs["ids"] ?? attrs["include"] ?? "").split(",").map((s) => s.trim()).filter(Boolean);
  const found = ids.length ? ids.map((id) => source.attachment?.(Number(id))) : attached(attrs, source);
  if (!found.length || found.includes(undefined)) issues.add("gallery", raw);
  const figures = found.map((a) => (a ? `<figure><img src="${attr(a.url)}" alt="${attr(a.alt ?? "")}"><figcaption>${inText(a.caption ?? "")}</figcaption></figure>` : ""));
  return `<figure class="gallery">${figures.join("")}</figure>`;
}

/** Finds tag ends and closing shortcodes without ever searching the same stretch twice. */
class Scanner {
  private readonly closers = new Map<string, number[]>();
  private readonly missing = new Set<string>();
  readonly html: string;
  constructor(html: string) {
    this.html = html;
    for (const m of html.matchAll(/\[\/([a-z][\w-]*)\]/gi)) {
      const name = m[1] ?? "";
      const at = this.closers.get(name);
      if (at) at.push(m.index);
      else this.closers.set(name, [m.index]);
    }
  }

  /** The first `[/name]` after `from`, or -1. */
  closer(name: string, from: number): number {
    const at = this.closers.get(name) ?? [];
    let low = 0;
    let high = at.length;
    while (low < high) {
      const mid = (low + high) >> 1;
      if ((at[mid] as number) < from) low = mid + 1;
      else high = mid;
    }
    return at[low] ?? -1;
  }

  /** Just past `what` after `from`, or -1; what is missing once is missing from there on. */
  private past(what: string, from: number): number {
    if (this.missing.has(what)) return -1;
    const at = this.html.indexOf(what, from);
    if (at < 0) this.missing.add(what);
    return at < 0 ? -1 : at + what.length;
  }

  /** The end of the tag, comment or verbatim element that starts at `at`; `at` when it is just a `<`. */
  skip(at: number): number {
    const { html } = this;
    if (html.startsWith("<!--", at)) return Math.max(this.past("-->", at + 4), at);
    if (!/[a-z/]/i.test(html.charAt(at + 1))) return at;
    const end = this.tagEnd(at);
    if (end < 0) return at;
    const name = VERBATIM.exec(html.slice(at, at + 12))?.[1]?.toLowerCase();
    if (!name || this.missing.has(name)) return end;
    const close = new RegExp(`</${name}`, "gi");
    close.lastIndex = end;
    const m = close.exec(html);
    if (!m) this.missing.add(name);
    return m ? m.index : end;
  }

  private tagEnd(at: number): number {
    const stop = /["'>]/g;
    stop.lastIndex = at + 1;
    if (this.missing.has("tag")) return -1;
    for (let m = stop.exec(this.html); m; m = stop.exec(this.html)) {
      if (m[0] === ">") return stop.lastIndex;
      const past = this.past(m[0], stop.lastIndex);
      // A quote nothing closes is a stray one.
      if (past > 0) stop.lastIndex = past;
    }
    this.missing.add("tag");
    return -1;
  }
}

const TAG = /\[(\/?)([a-z][\w-]*)((?:[\s/][^[\]]*)?)\]/iy;
/** WordPress.com also writes `[youtube=ADDRESS&w=640]`. */
const PLAYER_TAG = /\[(youtube|vimeo)([\s=][^[\]<]*)?\]/y;
const ESCAPED = /\[\[([a-z][\w-]*(?:\s[^[\]]*)?)\]\]/iy;

/** The body with its shortcodes gone or turned into HTML. */
export function expandShortcodes(html: string, source: GallerySource, issues: Issues): string {
  if (!html.includes("[")) return html;
  const scan = new Scanner(html);
  /** Opened and not yet closed, by name: a closing tag nobody opened is text. */
  const open = new Map<string, number>();
  let out = "";
  let from = 0;
  /** The last character written: asking `out` for it copies all of it each time. */
  let last = "";
  const put = (at: number, to: number, text: string): void => {
    if (at > from) last = html.charAt(at - 1);
    // `a <[x]b`: with the tag gone, `<b` would be the start of another.
    const by = text || (last === "<" ? "<!---->" : "");
    out += html.slice(from, at) + by;
    if (by) last = by.charAt(by.length - 1);
    from = next.lastIndex = to;
  };
  const next = /[<[]/g;
  for (let m = next.exec(html); m; m = next.exec(html)) {
    const at = m.index;
    if (m[0] === "<") {
      next.lastIndex = Math.max(scan.skip(at), at + 1);
      continue;
    }
    // `a[[0]]` and `if [[ x ]]` are code quoted in a sentence.
    const afterWord = /\w/.test(html.charAt(at - 1));
    if (html.charAt(at + 1) === "[" && !afterWord) {
      const end = escapedEnd(scan, at);
      if (end.own) put(at, end.at, inText(html.slice(at + 1, end.at - 1)));
      else next.lastIndex = end.at;
      continue;
    }
    const player = playerAt(scan, at);
    if (player) {
      if (player.page) for (const s of playerSettings(player.page)) issues.add("player_setting", player.page, s);
      else issues.add("shortcode", html.slice(at, player.end), player.name);
      put(at, player.end, player.page && `<p>${videoPage(player.page) ?? ""}</p>`);
      continue;
    }
    TAG.lastIndex = at;
    const tag = TAG.exec(html);
    if (!tag) continue;
    const [raw, slash, , rest = ""] = tag;
    const name = tag[2] ?? "";
    if (isWord(name)) continue;
    const end = at + raw.length;
    if (slash) {
      const left = open.get(name) ?? 0;
      if (!left) continue;
      open.set(name, left - 1);
      put(at, end, name === "caption" || name === "wp_caption" ? "</figure>" : "");
      continue;
    }
    const attrs = attrsOf(rest);
    const close = rest.endsWith("/") ? -1 : scan.closer(name, end);
    const past = close + name.length + 3;
    if (isCode(name)) {
      if (close < 0) continue;
      const lang = attrs["lang"] ?? attrs["language"] ?? (LANGUAGES.has(name) ? name : "");
      const body = html.slice(end, close).replace(/^\n/, "").replace(/\n$/, "");
      // The parser drops a newline right after `<pre>`; after a comment it stays.
      put(at, past, `<pre data-language="${attr(lang)}"><!---->${inText(body)}</pre>`);
    } else if (name === "embed" && close >= 0) {
      put(at, past, `<p>${inText(html.slice(end, close).trim())}</p>`);
    } else if (name === "gallery") {
      put(at, end, gallery(raw, attrs, source, issues));
    } else if ((name === "audio" || name === "video") && MEDIA.some((k) => attrs[k])) {
      if (close >= 0) open.set(name, (open.get(name) ?? 0) + 1);
      put(at, end, `<${name} src="${attr(attrs[MEDIA.find((k) => attrs[k]) as string] ?? "")}"></${name}>`);
    } else if ((name === "caption" || name === "wp_caption") && close >= 0) {
      open.set(name, (open.get(name) ?? 0) + 1);
      put(at, end, `<figure class="wp-caption">${attrs["caption"] ? `<figcaption>${inText(attrs["caption"])}</figcaption>` : ""}`);
    } else if (rest.replace(/"[^"]*"|'[^']*'/g, "").includes("<")) {
      // `[see <a href="x">this</a>]`: brackets around a sentence with a tag in it.
      next.lastIndex = at + 1;
    } else if (close >= 0 || PLAYERS.has(name) || (!afterWord && /[\s"']?[\w-]+\s*=\s*["'\w]/.test(rest))) {
      // No closing tag and no `name=value`: `[sic]`, `[update 2]`. That is text.
      if (close >= 0) open.set(name, (open.get(name) ?? 0) + 1);
      issues.add("shortcode", raw, name);
      put(at, end, "");
    }
  }
  return out + html.slice(from);
}

/** A `[youtube ...]` or `[vimeo ...]` at `at`, and the page it plays ("" when that is not certain). */
function playerAt(scan: Scanner, at: number): { name: string; page: string; end: number } | null {
  PLAYER_TAG.lastIndex = at;
  const m = PLAYER_TAG.exec(scan.html);
  if (!m) return null;
  const name = m[1] ?? "";
  const end = at + m[0].length;
  const given = m[2] ?? "";
  const page = playerPage(name, given, attrsOf(given)) ?? "";
  if (page) return { name, page, end };
  const close = scan.closer(name, end);
  const inside = close >= 0 && close - end < 500 ? playerPage(name, scan.html.slice(end, close), {}) : null;
  if (inside) return { name, page: inside, end: close + name.length + 3 };
  // `[youtube]` alone is a word in brackets.
  return given.trim() && close < 0 ? { name, page: "", end } : null;
}

/** Where `[[x]]` or `[[x]...[/x]]` ends, and whether it shows as `[x]`: another name is text as it stands. */
function escapedEnd(scan: Scanner, at: number): { at: number; own: boolean } {
  ESCAPED.lastIndex = at;
  const m = ESCAPED.exec(scan.html);
  if (m) return { at: at + m[0].length, own: CORE.has(/^[\w-]+/.exec(m[1] ?? "")?.[0] ?? "") };
  TAG.lastIndex = at + 1;
  const tag = TAG.exec(scan.html);
  if (!tag || tag[1]) return { at: at + 1, own: false };
  const name = tag[2] ?? "";
  const close = scan.closer(name, at + 1 + tag[0].length);
  const end = close + name.length + 3;
  if (close < 0 || scan.html.charAt(end) !== "]") return { at: at + 1, own: false };
  // `[[code]...[/code]]` is how SyntaxHighlighter's own are quoted; nobody writes a wiki link so.
  return { at: end + 1, own: CORE.has(name) || isCode(name) };
}
