// Rows as SQL statements for the weekly backup (backup-sql.mjs has the format): multi-row
// INSERTs under D1's statement limit, and a longer row as an INSERT with its largest values
// empty plus UPDATEs appending them piece by piece (dump.rs `emit` and `split`).
// scripts/worker-entry ships this file with whole-line comments stripped.

import { MAX_STATEMENT, bytes, ident } from "./backup-sql.mjs";

const NUL_OPEN = "CAST(X'", NUL_CLOSE = "' AS TEXT)";
/** How a literal can be cut: "text", "blob", "nul" (TEXT holding a NUL), or null. */
const kindOf = (s) =>
  s.startsWith(NUL_OPEN) && s.endsWith(NUL_CLOSE) ? "nul" : s.startsWith("X'") && s.endsWith("'") ? "blob" : s.length >= 2 && s[0] === "'" && s.endsWith("'") ? "text" : null;
const utf8 = (cp) => (cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4);

/** `lit` as literals of at most `max` bytes, never cut inside a doubled quote or a character. */
function pieces(kind, lit, max) {
  const out = [];
  if (kind === "text") {
    const cap = max - 2;
    let cur = "", n = 0, quote = false;
    for (const ch of lit.slice(1, -1)) {
      const b = utf8(ch.codePointAt(0));
      // The second quote of a '' pair stays with the first.
      if (!quote && n > 0 && n + b + (ch === "'" ? 1 : 0) > cap) [out[out.length], cur, n] = [`'${cur}'`, "", 0];
      quote = ch === "'" && !quote;
      cur += ch;
      n += b;
    }
    if (n) out.push(`'${cur}'`);
    return out;
  }
  const [open, close] = kind === "blob" ? ["X'", "'"] : [NUL_OPEN, NUL_CLOSE];
  const hex = lit.slice(open.length, -close.length);
  const cap = (max - open.length - close.length) & ~1;
  // A UTF-8 continuation byte (10xxxxxx) never starts a piece of text when it can be helped.
  const cont = (i) => kind === "nul" && i < hex.length && (parseInt(hex.slice(i, i + 2), 16) & 0xc0) === 0x80;
  for (let at = 0; at < hex.length; ) {
    let end = Math.min(at + cap, hex.length);
    while (cont(end) && end > at + 2) end -= 2;
    if (cont(end)) end = Math.min(at + cap, hex.length);
    out.push(`${open}${hex.slice(at, end)}${close}`);
    at = end;
  }
  return out;
}

const append = (kind, c, piece) => (kind === "blob" ? `CAST(${c} || ${piece} AS BLOB)` : `${c} || ${piece}`);

/** A row whose key alone is too long for one statement. */
export class RowTooLarge extends Error {
  constructor(table, bytes) {
    super(`a row of table ${table} is ${bytes} bytes as SQL and its key cannot be split`);
    this.code = "backup.row_too_large";
  }
}

/** SQL text being built for one part: `size` bytes so far, open INSERTs included. */
export class Writer {
  constructor() {
    this.out = [];
    this.done = 0;
    this.open = new Map();
    this.rows = {};
  }
  get size() {
    let n = this.done;
    for (const s of this.open.values()) n += s.bytes + 2;
    return n;
  }
  add(text, n = bytes(text)) {
    this.out.push(text);
    this.done += n;
  }
  /** Ends every open INSERT. */
  close() {
    for (const s of this.open.values()) if (s.bytes) this.add(s.parts.join("") + ";\n", s.bytes + 2);
    this.open.clear();
  }
  /** The text written, every INSERT ended. */
  text() {
    this.close();
    return this.out.join("");
  }
  /** Writes one row of `t` (`vals` literals, `n` bytes as `(..)`), counted under its table. */
  row(t, keys, vals, n) {
    this.rows[t.name] = (this.rows[t.name] ?? 0) + 1;
    let s = this.open.get(t.name);
    if (!s) this.open.set(t.name, (s = { prefix: `INSERT INTO ${ident(t.name)} (${t.cols.join(", ")}) VALUES\n`, parts: [], bytes: 0 }));
    s.pb ??= bytes(s.prefix);
    if (s.pb + n + 1 >= MAX_STATEMENT) return this.split(t, s.prefix, s.pb, keys, vals);
    if (s.bytes && s.bytes + 2 + n + 1 >= MAX_STATEMENT) {
      this.add(s.parts.join("") + ";\n", s.bytes + 2);
      [s.parts, s.bytes] = [[], 0];
    }
    if (s.bytes) s.parts.push(",\n");
    else s.parts.push(s.prefix);
    s.parts.push(`(${vals.join(",")})`);
    s.bytes += (s.bytes ? 2 : s.pb) + n;
  }
  /** A row over the limit: its largest TEXT and BLOB values go in by UPDATE, piece by piece. */
  split(t, prefix, pb, keys, vals) {
    vals = [...vals];
    const lens = vals.map(bytes);
    const total = () => pb + 2 + lens.reduce((a, b) => a + b + 1, 0);
    const full = total();
    const order = vals.map((_, i) => i).filter((i) => kindOf(vals[i]) && !t.keys.includes(t.cols[i]));
    order.sort((a, b) => lens[b] - lens[a]);
    const later = [];
    for (const i of order) {
      if (total() < MAX_STATEMENT) break;
      const kind = kindOf(vals[i]);
      later.push([i, kind, vals[i]]);
      vals[i] = kind === "blob" ? "X''" : "''";
      lens[i] = vals[i].length;
    }
    if (total() >= MAX_STATEMENT) throw new RowTooLarge(t.name, full);
    const target = t.keys.length === 1 ? `${t.keys[0]} = ${keys[0]}` : `(${t.keys.join(", ")}) = (${keys.join(", ")})`;
    let sql = `${prefix}(${vals.join(",")});\n`;
    for (const [i, kind, lit] of later) {
      const c = t.cols[i];
      const max = MAX_STATEMENT - bytes(`UPDATE ${ident(t.name)} SET ${c} = ${append(kind, c, "")} WHERE ${target};`) - 1;
      if (max < 1024) throw new RowTooLarge(t.name, full);
      for (const p of pieces(kind, lit, max)) sql += `UPDATE ${ident(t.name)} SET ${c} = ${append(kind, c, p)} WHERE ${target};\n`;
    }
    this.add(sql);
  }
}
