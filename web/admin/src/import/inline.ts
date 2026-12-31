/**
 * The text of a paragraph, from the shared converter's walk to Markdown. The walk gives one string
 * in which styles, breaks and finished Markdown are stand-ins (noncharacters no page can show);
 * only here, with the whole paragraph in hand, is text escaped and are delimiters placed.
 */
import { fenceLen } from "../editor/paste-md.ts";
import { mdUrl } from "../editor/md-text.ts";
import { BOLD, CODE, ITALIC, MARK, STRIKE, STYLES, UNDERLINE, placeMarks, type Item, type Token } from "./marks.ts";

/** A line break written as `<br>`, and the edge of a block that stands inside a line. */
export const BREAK = "\ufdda";
export const EDGE = "\ufddb";
const ATOM = "\ufdd0";
const ATOM_END = "\ufdd1";
const OPEN = 0xfdd2;
const CLOSE = 0xfde2;
/** Around text whose own style takes back bold or italic: `<b>a <span style="font-weight:400">b</span></b>`. */
const OFF = 0xfddc;
const ON = 0xfdec;
const BITS = [...STYLES, CODE];
/** Taken out of the source's text, so nothing in an export can pose as a stand-in. */
export const STAND_INS = /[\ufdd0-\ufdef]/g;

export const styled = (bit: number, inner: string): string => {
  const k = BITS.indexOf(bit);
  return String.fromCharCode(OPEN + k) + inner + String.fromCharCode(CLOSE + k);
};

export const unstyled = (styles: number, inner: string): string =>
  [BOLD, ITALIC].reduce((s, bit, k) => (styles & bit ? String.fromCharCode(OFF + k) + s + String.fromCharCode(ON + k) : s), inner);
/** The styles that something in a run takes back. */
export const takenBack = (run: string): number => [BOLD, ITALIC].reduce((st, bit, k) => (run.includes(String.fromCharCode(OFF + k)) ? st | bit : st), 0);

/** Finished Markdown inside a line, or a block (a picture, a code block) that ends the paragraph around it. */
export interface Atom {
  md: string;
  /** What a heading, a link or a table cell gets in place of a block. */
  inline?: string;
}

/** Which characters need escaping only because the body has a partner for them. */
export interface Pairs {
  tilde: boolean;
  dollar: boolean;
  /** `==`, `++` and `@@`. */
  marks: boolean;
}
/** `styledMarks`, `struck`: the converter's own signs are partners too. */
export function pairsIn(text: string, styledMarks: boolean, struck: boolean): Pairs {
  const twice = (s: string): boolean => text.indexOf(s, text.indexOf(s) + s.length) > text.indexOf(s);
  return { tilde: struck || twice("~"), dollar: twice("$"), marks: styledMarks || twice("==") || twice("++") || twice("@@") };
}

const ENTITY = /^&(?:#\d{1,7}|#[xX][\da-fA-F]{1,6}|[A-Za-z][A-Za-z\d]{0,31});/;
const isAlnum = (c: string): boolean => /[\p{L}\p{N}]/u.test(c);

/** Text as Markdown that renders as that text. `before` and `after`: a delimiter or a link touches it. */
function escapeText(s: string, pairs: Pairs, before: boolean, after: string): string {
  return s.replace(/[\\`*_[\]<~$&!]|=+|\++|@+/g, (c, at: number) => {
    // One that touches a delimiter could join it.
    const touches = (before && at === 0) || (after !== "" && at + c.length === s.length);
    if (/^[=+@]/.test(c)) {
      // The renderer reads a run of exactly two (marks.rs, `scan`).
      return touches ? c.replace(/./g, "\\$&") : pairs.marks && c.length === 2 ? `\\${c}` : c;
    }
    const prev = s.charAt(at - 1);
    const next = s.charAt(at + 1);
    let escape = true;
    if (c === "_") escape = !(prev && next && isAlnum(prev) && isAlnum(next));
    else if (c === "<") escape = !next || /[A-Za-z/!?]/.test(next);
    else if (c === "~") escape = touches || pairs.tilde;
    else if (c === "$") escape = pairs.dollar;
    else if (c === "&") escape = ENTITY.test(s.slice(at, at + 40));
    else if (c === "!") escape = !next && after === "[";
    return escape ? `\\${c}` : c;
  });
}

/** The renderer takes `]` into a bare address (crates/markdown/src/link.rs), so one before it is closed off. */
const BRACKETED = /(?<![A-Za-z\d])(?:https?:\/\/|www\.)[^\s\]<>|$`\\"]+(?=\])/gi;
function escapeLinked(s: string, pairs: Pairs, before: boolean, after: string): string {
  let out = "";
  let from = 0;
  for (const m of s.matchAll(BRACKETED)) {
    // A sign that touches the address was placed for a letter, not for `<`.
    if (m.index === 0 && before) continue;
    const url = m[0];
    out += escapeText(s.slice(from, m.index), pairs, before && from === 0, "<");
    out += /^www/i.test(url) ? `[${escapeText(url, pairs, true, "]")}](${target(`https://${url}`)})` : `<${url}>`;
    from = m.index + url.length;
  }
  return out + escapeText(s.slice(from), pairs, before && from === 0, after);
}

/** What would start a heading, list, quote, rule, table or fence at the start of a line stays text. */
const guardLine = (s: string): string =>
  s
    .replace(/^=+\s*$/, (run) => run.replace(/=/g, "\\="))
    .replace(/^(?=#{1,6}(?:\s|$)|>|[-+](?:\s|$)|~~~|-[-\s]*$|[|:][-|:\s]*-[-|:\s]*$|-[-|:\s]*$)/, "\\")
    .replace(/^(\d{1,9})([.)])(?=\s|$)/, "$1\\$2");

export function codeSpan(text: string): string {
  const body = text.replace(/\s+/g, " ").trim();
  const fence = "`".repeat(fenceLen(body, "`", 1));
  const pad = body.startsWith("`") || body.endsWith("`") ? " " : "";
  return fence + pad + body + pad + fence;
}

export function codeBlock(text: string, lang: string): string {
  const fence = "`".repeat(fenceLen(text, "`", 3));
  return `${fence}${lang}\n${text}\n${fence}`;
}

/** A target that cannot end the link early, nor pair with a sign elsewhere in the paragraph. */
export const target = (url: string): string =>
  mdUrl(url)
    .replace(/[`$"|]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)
    .replace(/&(?=#?\w+;)/g, "&amp;");

/** A caption: `![alt](src "caption")`. */
export const quoted = (text: string): string =>
  ` "${text.replace(/\s+/g, " ").trim().replace(/["\\`$]/g, "\\$&").replace(/&(?=#?\w+;)/g, "\\&")}"`;

/** A provider's address alone on its line is a player (crates/markdown/src/embed.rs); WordPress reads it so too. */
export const PLAYER = /^https?:\/\/(?:www\.|m\.|mobile\.)?(?:youtube\.com|youtu\.be|vimeo\.com|player\.vimeo\.com|x\.com|twitter\.com|instagram\.com|tiktok\.com|facebook\.com|open\.spotify\.com)\/\S+$/i;

type Piece = Item[] | string;

/** Splits a run into paragraphs of items, and blocks that are already Markdown. */
class Reader {
  readonly pieces: Piece[] = [];
  private items: Item[] = [];
  private readonly open = new Array<number>(BITS.length).fill(0);
  /** How often bold and italic were open where they were taken back. */
  private readonly before: number[][] = [[], []];
  /** Styles around inline code count for it; styles inside it do not. */
  private codeStyle = 0;
  private code = "";
  /** Styles inside the code, which its span cannot show. */
  private inCodeOnly = 0;
  private space = "";
  /** The styles all of the white space since the last item was in. */
  private gap = ~0;
  private breaks = 0;
  private blank = false;
  private sawNewline = false;
  private afterBreak = false;

  private readonly atoms: Atom[];
  private readonly oneLine: boolean;
  private readonly lose: Writer["lose"];

  constructor(atoms: Atom[], oneLine: boolean, lose: Writer["lose"]) {
    this.atoms = atoms;
    this.oneLine = oneLine;
    this.lose = lose;
  }

  read(run: string): Piece[] {
    for (const part of run.match(/\ufdd0\d+\ufdd1|[\ufdd2-\ufdef]|[^\ufdd0-\ufdef]+/g) ?? []) {
      const c = part.charCodeAt(0);
      if (part.startsWith(ATOM)) this.atom(this.atoms[Number(part.slice(1, -1))] as Atom);
      else if (part === BREAK) this.breakLine();
      else if (part === EDGE) {
        this.endCode();
        this.blank = true;
        this.gap &= this.style();
      } else if (c === OFF || c === OFF + 1) {
        this.before[c - OFF]?.push(this.open[c - OFF] ?? 0);
        this.open[c - OFF] = 0;
      } else if (c === ON || c === ON + 1) this.open[c - ON] = this.before[c - ON]?.pop() ?? 0;
      else if (c >= CLOSE && c < CLOSE + BITS.length) this.close(c - CLOSE);
      else if (c >= OPEN && c < OPEN + BITS.length) this.start(c - OPEN);
      else if (this.inCode()) {
        this.code += part;
        if (part.trim()) this.inCodeOnly |= this.style() & ~this.codeStyle;
      }
      else this.words(part);
    }
    this.endCode();
    this.endPiece();
    return this.pieces;
  }

  private inCode(): boolean {
    return (this.open[BITS.indexOf(CODE)] ?? 0) > 0;
  }
  private style(): number {
    return STYLES.reduce((st, bit, k) => st | (this.open[k] ? bit : 0), 0);
  }
  private start(k: number): void {
    if (BITS[k] === CODE && !this.inCode()) this.codeStyle = this.style();
    this.open[k] = (this.open[k] ?? 0) + 1;
  }
  private close(k: number): void {
    this.open[k] = Math.max(0, (this.open[k] ?? 0) - 1);
    if (BITS[k] === CODE && !this.inCode()) this.endCode();
  }

  private endCode(): void {
    const text = this.code;
    this.code = "";
    if (!text) return;
    this.lose(this.inCodeOnly, text);
    this.inCodeOnly = 0;
    if (!text.trim()) return this.words(text);
    // Several lines in <code>: a line of Markdown cannot hold them, a code block can.
    if (!this.oneLine && text.trim().includes("\n")) {
      this.lose(this.codeStyle, text);
      return this.block(codeBlock(text.slice(text.lastIndexOf("\n", text.search(/\S/)) + 1).trimEnd(), ""));
    }
    if (/^\s/.test(text)) this.words(" ");
    this.push({ st: this.codeStyle | CODE, text: text.trim() });
    if (/\s$/.test(text)) this.words(" ");
  }

  private breakLine(): void {
    if (this.inCode()) {
      this.code += "\n";
      return;
    }
    this.breaks++;
    this.gap &= this.style();
    this.afterBreak = true;
    this.sawNewline = false;
  }

  private words(text: string): void {
    for (const part of text.split(/(\s+)/)) {
      if (!part) continue;
      if (part.trim()) this.push({ st: this.style(), text: part });
      else {
        for (let at = part.indexOf("\n"); at >= 0; at = part.indexOf("\n", at + 1)) this.newline();
        this.space += part;
        this.gap &= this.style();
      }
    }
  }

  /** `<br>` and the newline after it are one break; two newlines with nothing between end the paragraph. */
  private newline(): void {
    if (this.afterBreak) this.afterBreak = false;
    else if (this.sawNewline) this.blank = true;
    else this.breaks++;
    this.sawNewline = true;
  }

  private atom(a: Atom): void {
    this.endCode();
    if (a.inline === undefined || this.oneLine) this.push({ st: this.style(), md: a.inline ?? a.md });
    else this.block(a.md);
  }

  private block(md: string): void {
    this.endPiece();
    if (md) this.pieces.push(md);
  }

  private endPiece(): void {
    if (this.items.length) this.pieces.push(this.items);
    this.items = [];
    this.resetGap();
  }
  private resetGap(): void {
    this.space = "";
    this.gap = ~0;
    this.breaks = 0;
    this.blank = this.sawNewline = this.afterBreak = false;
  }

  /** Adds an item after the white space before it, which belongs to a style only when it and both sides do. */
  private push(item: Item): void {
    const split = !this.oneLine && (this.blank || this.breaks > 1);
    if (split) this.endPiece();
    const last = this.items[this.items.length - 1];
    if (last) {
      const st = last.st & item.st & this.gap & ~CODE;
      if (this.breaks && !this.oneLine) this.items.push({ st, br: true });
      else if (this.space || this.breaks || this.blank) this.add({ st, text: this.space.replace(/[ \x09\n\f\r]+/g, " ") || " " });
    }
    this.resetGap();
    this.add(item);
  }
  private add(item: Item): void {
    const last = this.items[this.items.length - 1];
    if (last?.text !== undefined && item.text !== undefined && last.st === item.st) last.text += item.text;
    else this.items.push(item);
  }
}

export interface Writer {
  atom: (a: Atom) => string;
  paragraph: (run: string) => string;
  /** One line: for a heading, a link's text, a table cell. */
  line: (run: string, as?: "heading" | "label") => string;
  escape: (text: string) => string;
  /** Reports styles that `text` stands in and Markdown cannot give it there. */
  lose: (styles: number, text: string) => void;
}

const STYLE_NAME: Record<number, string> = { [BOLD]: "bold", [ITALIC]: "italic", [STRIKE]: "strike", [MARK]: "highlight", [UNDERLINE]: "underline" };

/** `lost`: a style that could not be written. `played`: an address that becomes a player, as the source has it. */
export function writer(pairs: Pairs, lost: (style: string, text: string) => void, played: (url: string) => void): Writer {
  const atoms: Atom[] = [];
  const lose: Writer["lose"] = (styles, text) => {
    for (const b of STYLES) if (styles & b) lost(STYLE_NAME[b] as string, text);
  };

  const write = (source: Item[], label = false): string[] => {
    const { items, tokens } = placeMarks(source, lose);
    // No link stands in a link.
    const escape = label ? escapeText : escapeLinked;
    /** The first character of the token at `k`, when it is not text. */
    const sign = (token: Token | undefined): string => {
      if (!token) return "";
      if (token.sign !== undefined) return token.sign.charAt(0);
      const it = items[token.item] as Item;
      return it.md ? it.md.charAt(0) : it.st & CODE ? "`" : "";
    };
    const lines = [""];
    tokens.forEach((token, k) => {
      let out = "";
      if (token.sign !== undefined) out = token.sign;
      else {
        const it = items[token.item] as Item;
        if (it.br) {
          lines.push("");
          return;
        }
        if (it.md !== undefined) out = it.md;
        else if (it.st & CODE) out = codeSpan(it.text ?? "");
        else out = escape(it.text ?? "", pairs, sign(tokens[k - 1]) !== "", sign(tokens[k + 1]));
      }
      lines[lines.length - 1] += out;
    });
    return lines;
  };

  const paragraph = (items: Item[]): string[] => {
    // A provider's address on a line of its own leaves the paragraph.
    const parts: Item[][] = [[]];
    const alone: boolean[] = [false];
    let from = 0;
    for (let i = 0; i <= items.length; i++) {
      if (i < items.length && !items[i]?.br) continue;
      const line = items.slice(from, i);
      const player = line.length === 1 && !line[0]?.st && PLAYER.test(line[0]?.text ?? "");
      if (player) played(line[0]?.text ?? "");
      const last = parts[parts.length - 1] as Item[];
      if (last.length && !player && !alone[parts.length - 1]) {
        last.push(items[from - 1] as Item);
        for (const it of line) last.push(it);
      } else {
        parts.push(line);
        alone.push(player);
      }
      from = i + 1;
    }
    return parts.filter((p) => p.length).map((p) => write(p).map(guardLine).join("\\\n"));
  };

  return {
    atom: (a) => ATOM + (atoms.push(a) - 1) + ATOM_END,
    paragraph: (run) => {
      const out: string[] = [];
      for (const piece of new Reader(atoms, false, lose).read(run)) {
        if (typeof piece === "string") out.push(piece);
        else for (const p of paragraph(piece)) out.push(p);
      }
      return out.join("\n\n");
    },
    line: (run, as) => {
      const out = new Reader(atoms, true, lose).read(run).map((p) => (typeof p === "string" ? p : write(p, as === "label").join(" "))).join(" ");
      // `## C #` would lose its last sign: it reads as the heading's closing marks.
      return as === "heading" ? out.replace(/(^|\s)(?=#+$)/, "$1\\") : out;
    },
    escape: (text) => escapeText(text.replace(/\s+/g, " ").trim(), pairs, false, ""),
    lose,
  };
}
