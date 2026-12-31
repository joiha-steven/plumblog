/**
 * Places Markdown's delimiters around styled text. WordPress can bold half a word or start a bold
 * run with a quotation mark; CommonMark reads `**` there as two stars. So the placement is
 * read back with the renderer's own rules (pulldown-cmark's delimiter stack, and
 * crates/markdown/src/marks.rs for `==` and `++`), and a style that would not be read as meant goes.
 */

export const BOLD = 1;
export const ITALIC = 2;
export const STRIKE = 4;
export const MARK = 8;
export const UNDERLINE = 16;
/** Inline code; not a delimiter pair, its text is written as is. */
export const CODE = 32;
export const STYLES = [BOLD, ITALIC, STRIKE, MARK, UNDERLINE];
const SIGN: Record<number, string> = { [BOLD]: "**", [ITALIC]: "*", [STRIKE]: "~~", [MARK]: "==", [UNDERLINE]: "++" };

/** One stretch of a paragraph: text, Markdown already written (a link, a picture), or a line break. */
export interface Item {
  st: number;
  text?: string;
  md?: string;
  br?: true;
}

/** A delimiter in the output, and the items `from`..`to` it styles. */
export interface Sign {
  sign: string;
  bit: number;
  open: boolean;
  from: number;
  to: number;
}
export type Token = { item: number; sign?: undefined } | Sign;

const isSpace = (c: string): boolean => c === "" || /\s/.test(c);
const isPunct = (c: string): boolean => /[\p{P}\p{S}]/u.test(c);
const isWord = (c: string): boolean => !isSpace(c) && !isPunct(c);
/** marks.rs `class`: Chinese, Japanese and Korean letters may touch a mark, so they count as punctuation. */
const CJK = /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}\u3005-\u3007\u3099\u309a]/u;
const isMarkWord = (c: string): boolean => /[\p{Alphabetic}\p{N}\p{M}]/u.test(c) && !CJK.test(c);

/** The whole character at the start or end, not half of a surrogate pair. */
const firstChar = (s: string): string => (s ? String.fromCodePoint(s.codePointAt(0) ?? 0) : "");
function lastChar(s: string): string {
  const low = s.charCodeAt(s.length - 1);
  return low >= 0xdc00 && low <= 0xdfff ? s.slice(-2) : s.slice(-1);
}

const edge = (it: Item | undefined, last: boolean): string => {
  if (!it || it.br) return "";
  const s = it.st & CODE ? "`" : (it.text ?? it.md ?? "");
  return last ? lastChar(s) : firstChar(s);
};

/**
 * `foo<b>"bar"</b>` cannot be written with the quotes inside the stars, so punctuation that touches
 * a word outside moves out of the style: the text reads the same, one quote is not bold.
 */
function movePunctuationOut(items: Item[], bit: number): Item[] {
  const out: Item[] = [];
  items.forEach((item, i) => {
    let it = item;
    const plain = (it.st & bit) !== 0 && it.text !== undefined && !(it.st & CODE);
    let tail: Item | undefined;
    if (plain && !((items[i + 1]?.st ?? 0) & bit) && isWord(edge(items[i + 1], false))) {
      let text = it.text ?? "";
      let end = "";
      for (let c = lastChar(text); c && !isWord(c); c = lastChar(text)) {
        end = c + end;
        text = text.slice(0, -c.length);
        if (end.length > 20) break;
      }
      if (end) {
        it = { st: it.st, text };
        tail = { st: it.st & ~bit, text: end };
      }
    }
    if (plain && !((items[i - 1]?.st ?? 0) & bit) && isWord(edge(items[i - 1], true))) {
      const head = /^[\p{P}\p{S}\s]+/u.exec(it.text ?? "")?.[0] ?? "";
      if (head) {
        out.push({ st: it.st & ~bit, text: head });
        it = { st: it.st, text: (it.text ?? "").slice(head.length) };
      }
    }
    if (it.text !== "") out.push(it);
    if (tail) out.push(tail);
  });
  // The space or break before what moved out would be the last thing in the style, where no sign closes.
  const gap = (it: Item | undefined): it is Item => it !== undefined && (it.br === true || (it.text !== undefined && !it.text.trim() && !(it.st & CODE)));
  const bare = (it: Item | undefined): boolean => !((it?.st ?? 0) & bit);
  for (let i = out.length - 1; i >= 0; i--) if (gap(out[i]) && bare(out[i + 1])) (out[i] as Item).st &= ~bit;
  for (let i = 0; i < out.length; i++) if (gap(out[i]) && bare(out[i - 1])) (out[i] as Item).st &= ~bit;
  return out;
}

/** Text split by a style that is gone is one text again: `&` and `lt;` apart would not be seen as an entity. */
function merge(items: Item[]): Item[] {
  const out: Item[] = [];
  for (const it of items) {
    const last = out[out.length - 1];
    if (last?.text !== undefined && it.text !== undefined && last.st === it.st) last.text += it.text;
    else out.push({ ...it });
  }
  return out;
}

/** Opens and closes the styles between items, the longest outside. */
function place(items: Item[]): Token[] {
  const n = items.length;
  // For each style and item, the last item of the stretch it is in: one pass from the end.
  const ends = STYLES.map((bit) => {
    const end = new Array<number>(n).fill(-1);
    for (let i = n - 1; i >= 0; i--) if ((items[i] as Item).st & bit) end[i] = i + 1 < n && (items[i + 1] as Item).st & bit ? (end[i + 1] as number) : i;
    return end;
  });
  const out: Token[] = [];
  const open: { bit: number; at: Sign }[] = [];
  const closeTo = (keep: number, i: number): void => {
    while (open.length > keep) {
      const { bit, at } = open.pop() as { bit: number; at: Sign };
      at.to = i - 1;
      out.push({ sign: at.sign, bit, open: false, from: at.from, to: i - 1 });
    }
  };
  for (let i = 0; i < n; i++) {
    const { st } = items[i] as Item;
    const stale = open.findIndex((o) => !(st & o.bit));
    if (stale >= 0) closeTo(stale, i);
    const fresh = STYLES.map((bit, k) => ({ bit, end: ends[k]?.[i] ?? -1 })).filter(({ bit }) => st & bit && !open.some((o) => o.bit === bit));
    for (const { bit } of fresh.sort((a, b) => b.end - a.end || a.bit - b.bit)) {
      const at: Sign = { sign: SIGN[bit] as string, bit, open: true, from: i, to: i };
      open.push({ bit, at });
      out.push(at);
    }
    out.push({ item: i });
  }
  closeTo(0, n);
  return out;
}

/** Signs of one character side by side: the renderer reads them as one run. */
interface Run {
  c: string;
  len: number;
  left: number;
  opens: boolean;
  closes: boolean;
  both: boolean;
  at: number;
  signs: Sign[];
}

function runsOf(items: Item[], tokens: Token[]): Run[] {
  const runs: Run[] = [];
  const near = (k: number, last: boolean): string => {
    const token = tokens[k];
    if (!token) return "";
    return token.sign !== undefined ? token.sign.charAt(0) : edge(items[token.item], last);
  };
  for (let k = 0; k < tokens.length; k++) {
    const token = tokens[k] as Token;
    if (token.sign === undefined) continue;
    const c = token.sign.charAt(0);
    const signs: Sign[] = [token];
    const start = k;
    for (let next = tokens[k + 1]; next?.sign !== undefined && next.sign.startsWith(c); next = tokens[k + 1]) {
      signs.push(next);
      k++;
    }
    const before = near(start - 1, true);
    const after = near(k + 1, false);
    let opens = !isSpace(after);
    let closes = !isSpace(before);
    if (c === "*" || c === "~") {
      // `~~` opens anywhere (firstpass.rs, `delim_run_can_open`).
      if (c === "*") opens &&= !isPunct(after) || !isWord(before);
      closes &&= !isPunct(before) || !isWord(after);
    } else {
      // marks.rs `scan`: `==` and `++` never open or close inside a word.
      const left = opens && (isMarkWord(after) || !isMarkWord(before));
      const right = closes && (isMarkWord(before) || !isMarkWord(after));
      opens = left && (!right || !isMarkWord(before));
      closes = right && (!left || !isMarkWord(after));
    }
    const len = signs.reduce((sum, s) => sum + s.sign.length, 0);
    runs.push({ c, len, left: len, opens, closes, both: opens && closes, at: start, signs });
  }
  return runs;
}

/** pulldown-cmark's matching (parse.rs, `InlineStack`): which token ranges come out strong and emphasized. */
function pairStars(runs: Run[], covered: (bit: number, from: number, to: number) => void): void {
  const stack: Run[] = [];
  // Below this, no opener for a closer of that kind: keeps the search linear, as in the renderer.
  const floor = new Map<string, number>();
  for (const run of runs) {
    if (run.c !== "*") continue;
    const kind = `${run.len % 3}${run.both}`;
    while (run.closes && run.left > 0) {
      let k = stack.length - 1;
      const low = floor.get(kind) ?? 0;
      while (k >= low) {
        const o = stack[k] as Run;
        if ((!run.both && !o.both) || (run.len + o.len) % 3 !== 0 || run.len % 3 === 0) break;
        k--;
      }
      if (k < low) {
        floor.set(kind, stack.length);
        break;
      }
      const from = stack[k] as Run;
      const used = Math.min(run.left, from.left);
      if (used >= 2) covered(BOLD, from.at, run.at);
      if (used % 2) covered(ITALIC, from.at, run.at);
      from.left -= used;
      run.left -= used;
      stack.length = from.left ? k + 1 : k;
      for (const [key, v] of floor) if (v > stack.length) floor.set(key, stack.length);
    }
    if (run.left > 0 && run.opens) stack.push(run);
  }
}

/** The signs that would not be read as meant; none when the placement is right. */
function misread(items: Item[], tokens: Token[]): Sign[] {
  const runs = runsOf(items, tokens);
  const bad: Sign[] = [];
  // Changes in how many bold and italic ranges are open, per token.
  const delta = [new Int32Array(tokens.length + 1), new Int32Array(tokens.length + 1)];
  pairStars(runs, (bit, from, to) => {
    const d = delta[bit === BOLD ? 0 : 1] as Int32Array;
    d[from] = (d[from] ?? 0) + 1;
    d[to] = (d[to] ?? 0) - 1;
  });
  for (const run of runs) {
    if (run.c === "*") {
      if (run.left > 0) for (const s of run.signs) bad.push(s);
    } else for (const s of run.signs) if (run.signs.length > 1 || !(s.open ? run.opens : run.closes)) bad.push(s);
  }
  if (bad.length) return bad;
  let bold = 0;
  let italic = 0;
  tokens.forEach((token, k) => {
    bold += delta[0]?.[k] ?? 0;
    italic += delta[1]?.[k] ?? 0;
    if (token.sign !== undefined) return;
    const { st } = items[token.item] as Item;
    for (const [bit, on] of [[BOLD, bold > 0], [ITALIC, italic > 0]] as const) {
      if (((st & bit) !== 0) !== on) bad.push({ sign: "", bit: BOLD | ITALIC, open: true, from: token.item, to: token.item });
    }
  });
  return bad;
}

/** One misread style makes its neighbours misread: this many rounds take out the first one only. */
const CAREFUL = 6;
/** Rounds of taking misread styles out before all of them go. */
const ROUNDS = 12;

/** The items and the delimiters between them; `lost` hears each style that could not be written. */
export function placeMarks(source: Item[], lost: (bit: number, text: string) => void): { items: Item[]; tokens: Token[] } {
  let items = source.map((it) => ({ ...it }));
  const all = STYLES.reduce((a, b) => a | b, 0);
  if (!items.some((it) => it.st & all)) return { items, tokens: items.map((_, item) => ({ item })) };
  for (const bit of STYLES) if (items.some((it) => it.st & bit)) items = movePunctuationOut(items, bit);
  for (let round = 0; ; round++) {
    items = merge(items);
    const tokens = place(items);
    const bad = misread(items, tokens);
    if (!bad.length) return { items, tokens };
    if (round >= ROUNDS) {
      for (const it of items) it.st &= ~all;
      lost(all, items.map((it) => it.text ?? "").join("").slice(0, 200));
      continue;
    }
    // A sign comes twice, as opener and closer, and once more per item it covers.
    const seen = new Set<string>();
    for (const { bit, from, to } of round < CAREFUL ? bad.slice(0, 1) : bad) {
      const key = `${bit} ${from}`;
      if (seen.has(key)) continue;
      seen.add(key);
      let text = "";
      for (let i = from; i <= to; i++) {
        const it = items[i] as Item;
        if (text.length < 200) text += it.text ?? "";
        it.st &= ~bit;
      }
      lost(bit, text);
    }
  }
}
