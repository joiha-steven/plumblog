/**
 * Finds the items of a WordPress export (WXR) in a file of any size, as byte ranges
 * (docs/decisions/2026-12-31-wordpress-import.md). It keeps a few words of state and the chunk being
 * read, never an item's bytes: `wxr.ts` reads each range back from the file.
 *
 * It works on bytes because every byte it looks for is ASCII, and UTF-8 never uses an ASCII byte
 * inside a longer character: a character split across two chunks needs no care.
 */

/** An item larger than this is reported and skipped: parsing it could take the tab down. */
export const MAX_ITEM_BYTES = 16 * 1024 * 1024;
/** The same limit for what comes before the first item (site details, authors, categories, tags). */
export const MAX_HEADER_BYTES = 16 * 1024 * 1024;

/** Bytes `start` (included) to `end` (left out) of the file. */
export interface ByteRange {
  start: number;
  end: number;
}

/**
 * Why the whole read stopped, or null when all of the file was read:
 * `empty` a complete export with no item; `truncated` the file ends before the export does (items
 * already handed out are good); `unreadable` the browser could not read the file (moved, changed).
 */
export type ScanEnd = null | "not_xml" | "not_wxr" | "header_too_large" | "empty" | "truncated" | "unreadable" | "cancelled";

/**
 * `item_broken`: an item whose start or end tag is damaged, or anything else between two items that
 * is neither blank nor a comment.
 */
export type ScanIssue = "item_too_large" | "item_broken";

/** `index` counts items and issues together, from 0, so each keeps its number on a second read. */
export type ScanEvent =
  | { kind: "header"; range: ByteRange }
  /** `mayCover`: CDATA in it quotes CDATA and item starts; if it does not parse, that many items are lost in it. */
  | { kind: "item"; index: number; range: ByteRange; mayCover?: number }
  | { kind: "issue"; code: ScanIssue; index: number; range: ByteRange }
  /** A part left open swallowed the start of the next items: `covers` items stand in one range. */
  | { kind: "issue"; code: "item_merged"; index: number; range: ByteRange; covers: number }
  | { kind: "end"; code: ScanEnd; detail?: string };

/** The parts of a `Blob` that are used. */
export type ExportFile = Pick<Blob, "size" | "stream" | "slice">;

export interface ScanOptions {
  signal?: AbortSignal;
  /** Bytes read so far, of the file's size; called once per chunk, after its items were handed out. */
  onProgress?: (read: number, total: number) => void;
  maxItemBytes?: number;
  maxHeaderBytes?: number;
}

const LT = 0x3c;
const GT = 0x3e;
const SLASH = 0x2f;
const QUOTE = 0x22;
const APOS = 0x27;
const isSpace = (b: number): boolean => b === 0x20 || b === 0x0a || b === 0x0d || b === 0x09;
const isNameStart = (b: number): boolean => (b >= 0x61 && b <= 0x7a) || (b >= 0x41 && b <= 0x5a) || b === 0x5f || b === 0x3a || b >= 0x80;

/** Names longer than this are none of those looked for, so the rest of the name is dropped. */
const MAX_NAME = 16;

interface Hidden {
  mark: number;
  need: number;
}
/** Parts that hide markup: they end at `>` after `need` times the byte `mark`. */
const COMMENT: Hidden = { mark: 0x2d, need: 2 };
const CDATA: Hidden = { mark: 0x5d, need: 2 };
const INSTRUCTION: Hidden = { mark: 0x3f, need: 1 };
const CDATA_OPEN = "![CDATA[";

/** What is watched for inside a hidden part, to notice one that was never closed. */
const WATCHED = ["item", "/item", "/channel", "/rss", CDATA_OPEN];
/** Tags only an item has: met before any `<item>`, they show that the first item's start is damaged. */
const ITEM_ONLY = new Set(["wp:post_id", "wp:post_type", "content:encoded"]);

/** Where the channel's own children stand, while the header is being read. */
interface HeaderState {
  depth: number;
  childStart: number;
  childEnd: number;
  titles: number;
  secondTitle: number;
  /** The first damaged tag, or -1. */
  damage: number;
  /** Text after the last child. */
  tailText: boolean;
}

type Mode = "text" | "open" | "tag" | "hidden" | "decl";

/**
 * The state between two chunks. `push` takes the next chunk; events come out in file order. After
 * `push` or `finish`, `takeSeek` may name an earlier offset to go on reading from: a comment or an
 * instruction turned out to be unclosed and the items inside it are real (see `goBack`).
 */
export class Scanner {
  private readonly maxItem: number;
  private readonly maxHeader: number;
  private out: ScanEvent[] = [];
  private mode: Mode = "text";
  /** Offset in the file of the current chunk's first byte. */
  private base = 0;
  private tagStart = 0;
  private word = "";
  private quote = 0;
  private last = 0;
  private hidden = CDATA;
  private run = 0;
  /** Inside a hidden part: the name being read after `<`, or null, and where that `<` is. */
  private near: string | null = null;
  private nearAt = 0;
  private nested = false;
  private closedInside = false;
  private joins = 0;
  private starts = 0;
  private resumeAt = -1;
  private illegal = false;
  private sawRootEnd = false;
  /** Item starts swallowed by the open item. */
  private merged = 0;
  private maybeMerged = 0;
  /** Set after a comment or instruction that held an item start, until it proves good: where to go back to. */
  private doubt: { at: number; kind: Hidden; head: HeaderState } | null = null;
  private brackets = 0;
  /** Up to these offsets, a comment or instruction that reaches an item start is known to be unclosed. */
  private readonly dead = new Map<Hidden, number>();
  private seek = -1;
  private declDepth = 0;
  private inChannel = false;
  private head: HeaderState = { depth: 0, childStart: 0, childEnd: 0, titles: 0, secondTitle: -1, damage: -1, tailText: false };
  /** Something between items that is no item. */
  private junk = false;
  private root = "";
  private rootClosed = false;
  private headerSent = false;
  private itemStart = -1;
  private lastEnd = 0;
  private count = 0;
  /** Set once the file turns out not to be an export: the rest is not worth reading. */
  stopped = false;

  constructor(opts: ScanOptions = {}) {
    this.maxItem = opts.maxItemBytes ?? MAX_ITEM_BYTES;
    this.maxHeader = opts.maxHeaderBytes ?? MAX_HEADER_BYTES;
  }

  push(chunk: Uint8Array): ScanEvent[] {
    let i = 0;
    while (i < chunk.length && !this.stopped) {
      if (this.mode === "text") i = this.text(chunk, i);
      else if (this.mode === "open") i = this.open(chunk, i);
      else if (this.mode === "tag") i = this.tag(chunk, i);
      else if (this.mode === "hidden") i = this.skipHidden(chunk, i);
      else i = this.decl(chunk, i);
      if (this.seek >= this.base) {
        i = this.seek - this.base;
        this.seek = -1;
      } else if (this.seek >= 0) {
        this.base = this.seek;
        return this.take();
      }
    }
    this.base += chunk.length;
    if (!this.stopped && !this.headerSent && this.base > this.maxHeader) this.stop("header_too_large");
    return this.take();
  }

  finish(): ScanEvent[] {
    if (this.stopped) return this.take();
    // The export's own end was swallowed, so the file is whole and this part was never closed. In a
    // file cut inside a good comment there is no such end, and going back would invent items.
    if (this.mode === "hidden" && this.hidden !== CDATA && this.resumeAt >= 0 && this.sawRootEnd) {
      this.goBack(this.resumeAt, this.hidden, Infinity);
      this.base = this.seek;
      return this.take();
    }
    // Not in a file merely cut inside a post that quotes an export.
    if (this.mode === "hidden" && this.hidden === CDATA && (this.nested || this.sawRootEnd)) this.merged += this.joins;
    if (this.itemStart >= 0 && this.merged) this.mergedIssue({ start: this.itemStart, end: this.base });
    this.flushJunk(this.base);
    if (!this.root) this.stop("not_xml");
    else if (!this.rootClosed || this.itemStart >= 0) this.stop("truncated");
    else this.stop(this.count ? null : "empty");
    return this.take();
  }

  /** The offset to read from next, or null to go on with the following chunk. */
  takeSeek(): number | null {
    const at = this.seek;
    this.seek = -1;
    return at < 0 ? null : at;
  }

  private take(): ScanEvent[] {
    const events = this.out;
    this.out = [];
    return events;
  }

  private stop(code: ScanEnd): void {
    this.stopped = true;
    this.out.push({ kind: "end", code });
  }

  private startTag(at: number): void {
    this.mode = "open";
    this.tagStart = at;
    this.word = "";
  }

  private text(chunk: Uint8Array, i: number): number {
    const found = chunk.indexOf(LT, i);
    const end = found < 0 ? chunk.length : found;
    // Before the first tag only blanks and a byte order mark may stand; anything else is another
    // kind of file (a zip, a picture), which would otherwise be read to its end for nothing.
    for (let k = i; !this.root && k < end; k++) {
      const b = chunk[k]!;
      if (!isSpace(b) && !(this.base + k < 3 && b >= 0xbb)) {
        this.stop("not_xml");
        return k;
      }
    }
    if (this.root) this.outerText(chunk, i, end);
    if (this.doubt && this.closesCdata(chunk, i, end)) return end;
    if (found < 0) return end;
    this.brackets = 0;
    this.startTag(this.base + found);
    return found + 1;
  }

  /** Text between items, or straight in the channel: nothing in an export belongs there but blanks. */
  private outerText(chunk: Uint8Array, i: number, end: number): void {
    if (this.itemStart >= 0 || this.junk || this.head.tailText || (!this.headerSent && this.head.depth > 0)) return;
    while (i < end && isSpace(chunk[i]!)) i++;
    if (i < end) this.noise();
  }

  private noise(): void {
    if (this.itemStart >= 0 || this.rootClosed) return;
    if (this.headerSent) this.junk = true;
    else if (this.inChannel && this.head.depth === 0) this.head.tailText = true;
  }

  /**
   * `]]>` in plain text is never legal. After a comment or instruction that held an item start it
   * means that part really ended inside a later item's CDATA, so it was unclosed.
   */
  private closesCdata(chunk: Uint8Array, i: number, end: number): boolean {
    for (; i < end; i++) {
      const b = chunk[i]!;
      if (b === GT && this.brackets >= CDATA.need && this.doubt) {
        this.disprove(this.doubt, this.base + i);
        return true;
      }
      this.brackets = b === CDATA.mark ? this.brackets + 1 : 0;
    }
    return false;
  }

  /**
   * Reads on from `at`, the first item start inside a part that proved unclosed at `end`. The part's
   * kind is not trusted again before `end`, so each byte is read again at most once per kind and
   * the scan stays linear.
   */
  private goBack(at: number, kind: Hidden, end: number): void {
    this.dead.set(kind, end);
    this.seek = at;
    this.mode = "text";
    this.noise();
    this.doubt = null;
    this.merged = 0;
  }

  /** What was read after the part in doubt belonged to a hidden item, so the header forgets it. */
  private disprove(doubt: { at: number; kind: Hidden; head: HeaderState }, end: number): void {
    this.head = doubt.head;
    this.goBack(doubt.at, doubt.kind, end);
  }

  /** A `<` that opens nothing. */
  private stray(): void {
    this.mode = "text";
    if (this.root && !this.headerSent && this.head.damage < 0) this.head.damage = this.tagStart;
    this.noise();
  }

  private hide(kind: Hidden): void {
    this.mode = "hidden";
    this.hidden = kind;
    this.run = 0;
    this.near = null;
    this.nested = false;
    this.closedInside = false;
    this.joins = 0;
    this.starts = 0;
    this.resumeAt = -1;
    this.illegal = false;
    this.sawRootEnd = false;
    if (kind === CDATA) this.noise();
  }

  /** After `<`: reads far enough to tell a tag from a comment, CDATA, an instruction or a DOCTYPE. */
  private open(chunk: Uint8Array, i: number): number {
    const b = chunk[i]!;
    const word = this.word;
    if (b === LT) {
      this.stray();
      this.startTag(this.base + i);
      return i + 1;
    }
    if (word === "?") {
      // An instruction needs a name right after `<?`; `a <? b` is stray text.
      if (isNameStart(b) || !this.root) this.hide(INSTRUCTION);
      else this.stray();
      return i;
    }
    if (word[0] === "!" || (!word && (b === 0x21 || b === 0x3f))) {
      const next = word + String.fromCharCode(b);
      if (next === "!--") this.hide(COMMENT);
      else if (next === CDATA_OPEN) this.hide(CDATA);
      else if (next === "?" || "!--".startsWith(next) || CDATA_OPEN.startsWith(next)) this.word = next;
      else if (this.root) {
        // A declaration is legal only before the root element.
        this.stray();
        return i;
      } else {
        this.mode = "decl";
        this.declDepth = 1;
        return i;
      }
      return i + 1;
    }
    if (isSpace(b) || b === GT || (b === SLASH && word)) {
      // `< ` or `<>` is a stray sign in broken text, not a tag.
      if (word && word !== "/") this.inTag();
      else this.stray();
      return i;
    }
    if (!isNameStart(b) && (!word || word === "/") && !(b === SLASH && !word)) {
      this.stray();
      return i;
    }
    if (word.length < MAX_NAME) this.word = word + String.fromCharCode(b);
    return i + 1;
  }

  private inTag(): void {
    this.mode = "tag";
    this.quote = 0;
    this.last = 0;
  }

  private tag(chunk: Uint8Array, i: number): number {
    for (; i < chunk.length; i++) {
      const b = chunk[i]!;
      // Never legal inside a tag, attribute values included: one missing quote then costs one tag,
      // not every item up to the next quote.
      if (b === LT) {
        this.stray();
        this.startTag(this.base + i);
        return i + 1;
      }
      if (this.quote) {
        if (b === this.quote) this.quote = 0;
      } else if (b === QUOTE || b === APOS) {
        this.quote = b;
      } else if (b === GT) {
        this.mode = "text";
        this.element(this.word, this.last === SLASH, this.base + i + 1);
        return i + 1;
      }
      this.last = b;
    }
    return i;
  }

  private skipHidden(chunk: Uint8Array, i: number): number {
    const { mark, need } = this.hidden;
    for (; i < chunk.length; i++) {
      const b = chunk[i]!;
      if (this.near !== null && this.watch(this.near, b)) return i;
      if (b === LT) {
        this.near = "";
        this.nearAt = this.base + i;
      }
      if (b === mark) {
        this.run++;
        continue;
      }
      const run = this.run;
      this.run = 0;
      if (b === GT && run >= need) {
        this.closeHidden();
        return i + 1;
      }
      // `--` is illegal inside a comment: this one was never closed, and has now met the next one.
      if (this.hidden === COMMENT && run >= need) {
        this.illegal = true;
        if (this.resumeAt >= 0) {
          this.goBack(this.resumeAt, COMMENT, this.base + i);
          return i;
        }
      }
    }
    return i;
  }

  /** One more byte of a name inside a hidden part. True when the part is over: an item starts here. */
  private watch(near: string, b: number): boolean {
    if (isSpace(b) || b === GT || (b === SLASH && near)) {
      this.near = null;
      if (near === "/rss") this.sawRootEnd = true;
      else if (near === "/item") this.closedInside = true;
      else if (near === "item" || near === "/channel") return this.boundary(near);
      return false;
    }
    const next = near + String.fromCharCode(b);
    this.near = WATCHED.some((w) => w.startsWith(next)) ? next : null;
    if (next === CDATA_OPEN) {
      this.nested = true;
      this.near = null;
    }
    return false;
  }

  /** `<item` or `</channel` inside a hidden part: where reading goes on if the part proves unclosed. */
  private boundary(name: string): boolean {
    if (name === "item") this.starts++;
    if (!this.root) return false;
    if (this.itemStart >= 0 && this.closedInside && name === "item") this.joins++;
    this.closedInside = false;
    if (this.resumeAt < 0) this.resumeAt = this.nearAt;
    if (this.hidden === CDATA || !(this.illegal || this.nearAt < (this.dead.get(this.hidden) ?? 0))) return false;
    this.noise();
    this.tagStart = this.nearAt;
    this.word = name;
    this.inTag();
    return true;
  }

  private closeHidden(): void {
    this.mode = "text";
    this.brackets = 0;
    if (this.hidden !== CDATA && this.resumeAt >= 0) this.doubt ??= { at: this.resumeAt, kind: this.hidden, head: { ...this.head } };
    if (this.itemStart < 0) return;
    if (this.hidden === CDATA && this.nested) this.maybeMerged += this.starts;
    if (!this.joins) return;
    // A post may quote `</item><item>`; with a CDATA opening as well it cannot be told from an
    // unclosed section that ran into the next post.
    if (this.hidden === CDATA && !this.nested) return;
    this.merged += this.joins;
  }

  /** `<!DOCTYPE ...>`, whose own declarations nest in angle brackets. */
  private decl(chunk: Uint8Array, i: number): number {
    for (; i < chunk.length; i++) {
      const b = chunk[i]!;
      if (b === LT) this.declDepth++;
      else if (b === GT && --this.declDepth === 0) {
        this.mode = "text";
        return i + 1;
      }
    }
    return i;
  }

  private element(name: string, selfClosed: boolean, end: number): void {
    if (!this.root) {
      this.root = name;
      if (name !== "rss") this.stop("not_wxr");
      else if (selfClosed) this.stop("not_wxr");
      return;
    }
    const bounds = name === "item" || name === "/channel";
    // Items never nest and an end tag needs its start, so the part in doubt did hide real items.
    if (this.doubt && (this.itemStart >= 0 ? bounds : name === "/item")) {
      this.disprove(this.doubt, this.tagStart);
      return;
    }
    if (bounds) this.doubt = null;
    if (name === "item") {
      this.closeBroken();
      this.header();
      if (this.stopped) return;
      this.flushJunk(this.tagStart);
      this.itemStart = this.tagStart;
      this.maybeMerged = 0;
      if (selfClosed) this.item(end);
    } else if (name === "/item") {
      if (this.itemStart >= 0) {
        this.item(end);
        return;
      }
      this.lostStart();
      this.junk = true;
      if (!this.stopped) this.flushJunk(end);
    } else if (name === "/channel" || name === "/rss") {
      this.closeBroken();
      this.header();
      if (!this.stopped) this.flushJunk(this.tagStart);
      if (name === "/rss") this.rootClosed = true;
    } else if (this.headerSent) {
      this.noise();
    } else {
      this.headerElement(name, selfClosed, end);
    }
  }

  /** Follows the channel's own children, to know where the header ends if the first item is damaged. */
  private headerElement(name: string, selfClosed: boolean, end: number): void {
    if (name === "channel" && !this.inChannel) {
      this.inChannel = true;
      this.head.childEnd = end;
    } else if (name[0] === "/") {
      this.head.depth = Math.max(0, this.head.depth - 1);
      if (!this.head.depth) this.head.childEnd = end;
    } else if (ITEM_ONLY.has(name)) {
      this.lostStart();
    } else {
      if (!this.head.depth) {
        this.head.childStart = this.tagStart;
        this.head.tailText = false;
        if (name === "title" && this.head.titles++ === 1) this.head.secondTitle = this.tagStart;
        if (selfClosed) this.head.childEnd = end;
      }
      if (!selfClosed) this.head.depth++;
    }
  }

  /** The first item has no start tag: ends the header where that item seems to begin. */
  private lostStart(): void {
    if (this.headerSent) return;
    let at = this.tagStart;
    if (this.head.depth > 0) at = this.head.childStart;
    // With the tag gone altogether, the item's fields look like the channel's: it opens with a title.
    else if (this.head.secondTitle >= 0) at = this.head.secondTitle;
    if (this.head.damage >= 0) at = Math.min(at, this.head.damage);
    this.sendHeader(at);
    this.junk = true;
  }

  private header(): void {
    if (this.headerSent) return;
    this.sendHeader(this.head.tailText ? this.head.childEnd : this.tagStart);
    this.junk = this.head.tailText;
  }

  private sendHeader(end: number): void {
    if (this.tagStart > this.maxHeader) {
      this.stop("header_too_large");
      return;
    }
    this.headerSent = true;
    this.lastEnd = end;
    this.out.push({ kind: "header", range: { start: 0, end } });
  }

  private flushJunk(end: number): void {
    if (this.junk) this.issue("item_broken", { start: this.lastEnd, end });
    this.junk = false;
  }

  private item(end: number): void {
    const range = { start: this.itemStart, end };
    this.itemStart = -1;
    this.doubt = null;
    if (this.merged) {
      this.mergedIssue(range);
      return;
    }
    if (end - range.start > this.maxItem) {
      this.issue("item_too_large", range);
      return;
    }
    this.lastEnd = end;
    const quoted = this.maybeMerged ? { mayCover: this.maybeMerged + 1 } : {};
    this.out.push({ kind: "item", index: this.count++, range, ...quoted });
  }

  /** Items never nest, so a new one (or the end of the channel) means the open one lost its end. */
  private closeBroken(): void {
    if (this.itemStart < 0) return;
    const range = { start: this.itemStart, end: this.tagStart };
    if (this.merged) this.mergedIssue(range);
    else this.issue("item_broken", range);
    this.itemStart = -1;
  }

  private mergedIssue(range: ByteRange): void {
    this.lastEnd = range.end;
    this.out.push({ kind: "issue", code: "item_merged", index: this.count++, range, covers: this.merged + 1 });
    this.merged = 0;
  }

  private issue(code: ScanIssue, range: ByteRange): void {
    this.lastEnd = range.end;
    this.out.push({ kind: "issue", code, index: this.count++, range });
  }
}

/** What went wrong, for the log only: the browser's own words, never shown as the message. */
export const errorDetail = (e: unknown): string => (e instanceof Error ? `${e.name}: ${e.message}` : String(e));

/**
 * Reads the file, handing out ranges as they are found. The last event is always `end`, on
 * every path: nothing is thrown. The next chunk is read only when the caller asks for more.
 */
export async function* scan(file: ExportFile, opts: ScanOptions = {}): AsyncGenerator<ScanEvent, void, void> {
  const { signal, onProgress } = opts;
  const cancelled: ScanEvent = { kind: "end", code: "cancelled" };
  const scanner = new Scanner(opts);
  let reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
  let at = 0;
  let read = 0;
  try {
    while (!scanner.stopped) {
      if (signal?.aborted) return yield cancelled;
      let events: ScanEvent[];
      try {
        reader ??= file.stream().getReader();
        const { done, value } = await reader.read();
        events = done ? scanner.finish() : scanner.push(value);
        at += value?.length ?? 0;
        read = Math.max(read, at);
        const back = scanner.takeSeek();
        if (back !== null) {
          await reader.cancel();
          reader = file.slice(back).stream().getReader();
          at = back;
        }
      } catch (e) {
        return yield { kind: "end", code: "unreadable", detail: errorDetail(e) };
      }
      for (const event of events) {
        if (signal?.aborted) return yield cancelled;
        yield event;
      }
      onProgress?.(read, file.size);
    }
  } finally {
    // Frees the file when the caller stops early; a stream that already failed has nothing to free.
    reader?.cancel().catch(() => undefined);
  }
}
