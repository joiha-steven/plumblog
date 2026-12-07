// Splits a migration file into statements for `D1.batch`, the JS twin of crates/release `sql`
// (decision 2026-12-07-update-js; `env.DB.exec` refuses plumblog's files). A statement ends
// as SQLite's `sqlite3_complete` finds it: a `;` outside quotes and comments, except inside
// `CREATE [TEMP] TRIGGER ... END;`, whose body only ends at a `;` after `END` after a `;`.

const T_SEMI = 0, T_WS = 1, T_OTHER = 2, T_CREATE = 3, T_TEMP = 4, T_TRIGGER = 5, T_END = 6;
const S_START = 0, S_NORMAL = 1, S_CREATE = 2, S_TRIGGER = 3, S_SEMI = 4, S_ENDED = 5;

function step(s, t) {
  if (t === T_WS) return s;
  if (t === T_SEMI && (s === S_START || s === S_NORMAL || s === S_CREATE || s === S_ENDED)) return S_START;
  if ((s === S_START && t === T_CREATE) || (s === S_CREATE && t === T_TEMP)) return S_CREATE;
  if ((s === S_TRIGGER || s === S_SEMI) && t === T_SEMI) return S_SEMI;
  if (s === S_SEMI && t === T_END) return S_ENDED;
  if ((s === S_CREATE && t === T_TRIGGER) || s === S_TRIGGER || s === S_SEMI || s === S_ENDED) return S_TRIGGER;
  return S_NORMAL;
}

const isAlnum = (b) => (b >= 48 && b <= 57) || (b >= 65 && b <= 90) || (b >= 97 && b <= 122);
const isWord = (b) => isAlnum(b) || b === 95 || b === 36 || b >= 0x80;
// Rust's `u8::is_ascii_whitespace`: no vertical tab.
const isSpace = (b) => b === 32 || b === 9 || b === 10 || b === 12 || b === 13;
const WORDS = { create: T_CREATE, temp: T_TEMP, temporary: T_TEMP, trigger: T_TRIGGER, end: T_END };
const CLOSE = { 39: 39, 34: 34, 96: 96, 91: 93 };

class Unterminated {
  constructor(line) {
    this.line = line;
  }
}

// The token at `i`: [class, end].
function token(src, i) {
  const b = src[i];
  if (b === 59) return [T_SEMI, i + 1];
  if (isSpace(b)) return [T_WS, i + 1];
  if (b === 45 && src[i + 1] === 45) {
    const nl = src.indexOf(10, i);
    return [T_WS, nl < 0 ? src.length : nl + 1];
  }
  // An unclosed block comment runs to the end, as in SQLite.
  if (b === 47 && src[i + 1] === 42) {
    for (let k = i + 2; k + 1 < src.length; k++) if (src[k] === 42 && src[k + 1] === 47) return [T_WS, k + 2];
    return [T_WS, src.length];
  }
  // A doubled quote inside closes and reopens: two tokens, same class, same result.
  if (CLOSE[b] !== undefined) {
    const end = src.indexOf(CLOSE[b], i + 1);
    if (end < 0) throw new Unterminated(src.subarray(0, i).filter((c) => c === 10).length + 1);
    return [T_OTHER, end + 1];
  }
  if (isWord(b)) {
    let end = i;
    while (end < src.length && isWord(src[end])) end++;
    const word = String.fromCharCode(...src.subarray(i, Math.min(end, i + 10))).toLowerCase();
    return [end - i <= 9 ? (WORDS[word] ?? T_OTHER) : T_OTHER, end];
  }
  return [T_OTHER, i + 1];
}

/**
 * The statements of `sql` (string) in order, each from its first token to its last (leading
 * comments and the closing `;` left out). `{ ok: [statement] }`, or `{ error: "unterminated",
 * line }` when a quote opened on `line` (1-based) never closes.
 */
export function splitSql(sql) {
  const src = new TextEncoder().encode(sql);
  const text = new TextDecoder();
  const out = [];
  let state = S_START;
  let range = null;
  let i = 0;
  try {
    while (i < src.length) {
      const [t, end] = token(src, i);
      const next = step(state, t);
      if (t === T_SEMI && next === S_START) {
        if (range) out.push(text.decode(src.subarray(range[0], range[1])));
        range = null;
      } else if (t !== T_WS) range = [range ? range[0] : i, end];
      state = next;
      i = end;
    }
  } catch (e) {
    if (e instanceof Unterminated) return { error: "unterminated", line: e.line };
    throw e;
  }
  if (range) out.push(text.decode(src.subarray(range[0], range[1])));
  return { ok: out };
}
