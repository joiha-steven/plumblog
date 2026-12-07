// JSON as serde_json reads the pack index into crates/release `pack::Index` (decision
// 2026-12-07-update-js): `JSON.parse` keeps the last of two equal keys, rounds numbers past
// 2^53 and checks every string, where serde_json refuses duplicate fields, reads u64 exactly
// and checks a string only when a field takes it. The fixtures pin each of these.
// The parser works on bytes without recursion (serde_json skips ignored values at any depth).

export class JsonError extends Error {}
const fail = (what, at) => {
  throw new JsonError(at === undefined ? what : `${what} at byte ${at}`);
};

const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const HEX = /^[0-9a-fA-F]{4}$/;
const ESCAPES = { 34: '"', 92: "\\", 47: "/", 98: "\b", 102: "\f", 110: "\n", 114: "\r", 116: "\t" };
const hex4 = (bytes, at) => String.fromCharCode(...bytes.subarray(at, at + 4));

/** The string between quotes at bytes [a, b), escapes decoded, strict: valid UTF-8, paired surrogates. */
export function decodeString(bytes, a, b) {
  let out = "";
  let i = a;
  while (i < b) {
    let j = i;
    while (j < b && bytes[j] !== 92) j++;
    try {
      out += utf8.decode(bytes.subarray(i, j));
    } catch {
      fail("invalid UTF-8 in a string", i);
    }
    if (j >= b) break;
    const e = bytes[j + 1];
    if (e !== 117) {
      out += ESCAPES[e];
      i = j + 2;
      continue;
    }
    const u = parseInt(hex4(bytes, j + 2), 16);
    i = j + 6;
    if (u >= 0xdc00 && u <= 0xdfff) fail("lone trailing surrogate", j);
    if (u >= 0xd800 && u <= 0xdbff) {
      const low = bytes[i] === 92 && bytes[i + 1] === 117 ? parseInt(hex4(bytes, i + 2), 16) : -1;
      if (!(low >= 0xdc00 && low <= 0xdfff)) fail("lone leading surrogate", j);
      out += String.fromCharCode(u, low);
      i += 6;
    } else out += String.fromCharCode(u);
  }
  return out;
}

const isWs = (c) => c === 32 || c === 9 || c === 10 || c === 13;
const isDigit = (c) => c >= 48 && c <= 57;

/**
 * Parses `bytes` (Uint8Array) into nodes: `{t:"obj", entries:[[key, node]]}` (keys decoded
 * strictly, duplicates kept), `{t:"arr", items}`, `{t:"str", a, b}` (raw byte range, checked
 * for control characters and escape syntax only), `{t:"num", src}`, `{t:"lit", v}`.
 * Throws `JsonError`.
 */
export function parseJson(bytes) {
  const n = bytes.length;
  let i = 0;
  const ws = () => {
    while (i < n && isWs(bytes[i])) i++;
  };
  const scanString = () => {
    const a = ++i;
    for (;;) {
      const c = bytes[i];
      if (c === undefined) fail("unterminated string", a);
      if (c === 34) break;
      if (c < 0x20) fail("control character in a string", i);
      if (c !== 92) {
        i++;
        continue;
      }
      const e = bytes[i + 1];
      if (e === 117) {
        if (!HEX.test(hex4(bytes, i + 2))) fail("bad \\u escape", i);
        i += 6;
      } else if (ESCAPES[e] !== undefined) i += 2;
      else fail("bad escape", i);
    }
    return { t: "str", a, b: i++ };
  };
  const readKey = () => {
    ws();
    if (bytes[i] !== 34) fail("expected a key", i);
    const s = scanString();
    const key = decodeString(bytes, s.a, s.b);
    ws();
    if (bytes[i++] !== 58) fail("expected ':'", i - 1);
    return key;
  };
  // -?(0|[1-9][0-9]*)(.[0-9]+)?([eE][+-]?[0-9]+)?, any length: ignored values are never evaluated.
  const scanNumber = () => {
    const start = i;
    const digits = () => {
      if (!isDigit(bytes[i])) fail("bad number", start);
      while (isDigit(bytes[i])) i++;
    };
    if (bytes[i] === 45) i++;
    if (bytes[i] === 48) i++;
    else digits();
    if (bytes[i] === 46) {
      i++;
      digits();
    }
    if (bytes[i] === 101 || bytes[i] === 69) {
      i++;
      if (bytes[i] === 43 || bytes[i] === 45) i++;
      digits();
    }
    return utf8.decode(bytes.subarray(start, i));
  };
  const literal = (word, v) => {
    for (let k = 0; k < word.length; k++) if (bytes[i + k] !== word.charCodeAt(k)) fail("unexpected token", i);
    i += word.length;
    return { t: "lit", v };
  };
  const stack = [];
  for (;;) {
    ws();
    const c = bytes[i];
    let v;
    if (c === 123 || c === 91) {
      i++;
      const node = c === 123 ? { t: "obj", entries: [] } : { t: "arr", items: [] };
      ws();
      if (bytes[i] !== (c === 123 ? 125 : 93)) {
        stack.push({ node, key: c === 123 ? readKey() : null });
        continue;
      }
      i++;
      v = node;
    } else if (c === 34) v = scanString();
    else if (c === 45 || isDigit(c)) v = { t: "num", src: scanNumber() };
    else if (c === 116) v = literal("true", true);
    else if (c === 102) v = literal("false", false);
    else if (c === 110) v = literal("null", null);
    else fail(c === undefined ? "unexpected end" : "unexpected token", i);
    for (;;) {
      const top = stack[stack.length - 1];
      if (!top) {
        ws();
        if (i !== n) fail("trailing characters", i);
        return v;
      }
      const obj = top.node.t === "obj";
      if (obj) top.node.entries.push([top.key, v]);
      else top.node.items.push(v);
      ws();
      const d = bytes[i++];
      if (d === 44) {
        if (obj) top.key = readKey();
        break;
      }
      if (d !== (obj ? 125 : 93)) fail("expected ',' or a close", i - 1);
      stack.pop();
      v = top.node;
    }
  }
}

export const U64_MAX = 18446744073709551615n;
export const U32_MAX = 4294967295n;

/** Typed reads with serde's rules; each throws `JsonError`. `bytes` resolves string ranges. */
export function reader(bytes) {
  const int = (node, max) => {
    if (node.t !== "num" || !/^(0|[1-9][0-9]*)$/.test(node.src)) fail(`expected an unsigned integer`);
    const v = BigInt(node.src);
    if (v > max) fail("integer out of range");
    return v;
  };
  const str = (node) => (node.t === "str" ? decodeString(bytes, node.a, node.b) : fail("expected a string"));
  return {
    u64: (node) => int(node, U64_MAX),
    u32: (node) => int(node, U32_MAX),
    str,
    optStr: (node) => (node.t === "lit" && node.v === null ? null : str(node)),
    vec: (f) => (node) => (node.t === "arr" ? node.items.map(f) : fail("expected an array")),
    /**
     * A struct, as serde derives it with deny_unknown_fields: an object (no unknown or repeated
     * field, missing only when `opt`) or an array of every field in order. `fields`: [[name, read, opt]].
     */
    struct: (fields) => (node) => {
      const out = {};
      if (node.t === "arr") {
        if (node.items.length !== fields.length) fail("wrong number of fields");
        fields.forEach(([name, read], k) => (out[name] = read(node.items[k])));
        return out;
      }
      if (node.t !== "obj") fail("expected an object");
      for (const [key, value] of node.entries) {
        const f = fields.find(([name]) => name === key);
        if (!f) fail(`unknown field ${JSON.stringify(key)}`);
        if (Object.hasOwn(out, key)) fail(`duplicate field ${JSON.stringify(key)}`);
        out[key] = f[1](value);
      }
      for (const [name, , opt] of fields) {
        if (Object.hasOwn(out, name)) continue;
        if (!opt) fail(`missing field ${JSON.stringify(name)}`);
        out[name] = null;
      }
      return out;
    },
  };
}
