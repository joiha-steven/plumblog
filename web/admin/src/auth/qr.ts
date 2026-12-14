/**
 * A QR Code encoder for the two-step setup screen, drawn in the browser so the Worker carries no
 * QR code. Byte mode only (an otpauth URI has lowercase letters, so it is never numeric or
 * alphanumeric), smallest fitting version, level M raised to Q or H while the version stays the
 * same, lowest-penalty mask. Same steps as Nayuki's reference `encode_text`; the fixture
 * `tools/admin-test/qr-reference.json` pins the output to the Rust `qrcodegen` crate.
 */

/** Error correction codewords per block, then number of blocks, for versions 1..40; rows are M, Q, H. */
const PER_BLOCK = [
  [10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28],
  [13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30, 30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
  [17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
];
const BLOCKS = [
  [1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49],
  [1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29, 34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68],
  [1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35, 37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81],
];
/** Format-information bits of M, Q, H. */
const LEVEL_BITS = [0, 3, 2];
/** Light modules around the code that scanners need (ISO/IEC 18004 asks for four). */
const QUIET = 4;

const rawModules = (v: number): number => {
  let r = (16 * v + 128) * v + 64;
  if (v > 1) {
    const a = ((v / 7) | 0) + 2;
    r -= (25 * a - 10) * a - 55;
    if (v > 6) r -= 36;
  }
  return r;
};
const dataWords = (v: number, e: number): number => (rawModules(v) >> 3) - PER_BLOCK[e]![v - 1]! * BLOCKS[e]![v - 1]!;

/** The data codewords: mode, length, bytes, terminator and padding. */
function dataCodewords(bytes: Uint8Array, v: number, e: number): number[] {
  const bits: number[] = [];
  const put = (x: number, n: number): void => {
    for (let i = n - 1; i >= 0; i--) bits.push((x >>> i) & 1);
  };
  put(4, 4);
  put(bytes.length, v < 10 ? 8 : 16);
  for (const b of bytes) put(b, 8);
  const cap = dataWords(v, e) * 8;
  put(0, Math.min(4, cap - bits.length));
  put(0, -bits.length & 7);
  for (let p = 0xec; bits.length < cap; p ^= 0xfd) put(p, 8);
  const out: number[] = [];
  for (let i = 0; i < bits.length; i += 8) out.push(parseInt(bits.slice(i, i + 8).join(""), 2));
  return out;
}

/** Multiplication in GF(2^8) with the QR polynomial 0x11D. */
const mul = (x: number, y: number): number => {
  let z = 0;
  for (let i = 7; i >= 0; i--) z = ((z << 1) ^ ((z >>> 7) * 0x11d)) ^ (((y >>> i) & 1) * x);
  return z;
};

/** Reed-Solomon remainder of `data` for a generator of `degree` check words. */
function checkWords(data: number[], degree: number): number[] {
  const div = new Array<number>(degree).fill(0);
  div[degree - 1] = 1;
  for (let i = 0, root = 1; i < degree; i++, root = mul(root, 2)) {
    for (let j = 0; j < degree; j++) div[j] = mul(div[j]!, root) ^ (div[j + 1] ?? 0);
  }
  const r = new Array<number>(degree).fill(0);
  for (const b of data) {
    const f = b ^ r.shift()!;
    r.push(0);
    div.forEach((y, i) => (r[i] = r[i]! ^ mul(y, f)));
  }
  return r;
}

/** Data plus check words, split into blocks and interleaved. */
function interleave(data: number[], v: number, e: number): number[] {
  const nb = BLOCKS[e]![v - 1]!;
  const ecc = PER_BLOCK[e]![v - 1]!;
  const raw = rawModules(v) >> 3;
  const short = nb - (raw % nb);
  const shortLen = Math.floor(raw / nb);
  const blocks: number[][] = [];
  for (let i = 0, k = 0; i < nb; i++) {
    const len = shortLen - ecc + (i >= short ? 1 : 0);
    const d = data.slice(k, k + len);
    k += len;
    const c = checkWords(d, ecc);
    if (i < short) d.push(0);
    blocks.push(d.concat(c));
  }
  const out: number[] = [];
  for (let i = 0; i <= shortLen; i++) blocks.forEach((b, j) => (i !== shortLen - ecc || j >= short) && out.push(b[i]!));
  return out;
}

interface Grid {
  n: number;
  dark: Uint8Array;
  fn: Uint8Array;
}

const setFn = (g: Grid, x: number, y: number, on: number): void => {
  g.dark[y * g.n + x] = on;
  g.fn[y * g.n + x] = 1;
};

/** Format bits (level and mask, BCH-protected), drawn twice. */
function drawFormat(g: Grid, e: number, mask: number): void {
  const data = (LEVEL_BITS[e]! << 3) | mask;
  let rem = data;
  for (let i = 0; i < 10; i++) rem = (rem << 1) ^ ((rem >>> 9) * 0x537);
  const bits = ((data << 10) | rem) ^ 0x5412;
  const bit = (i: number): number => (bits >>> i) & 1;
  const n = g.n;
  for (let i = 0; i < 6; i++) setFn(g, 8, i, bit(i));
  setFn(g, 8, 7, bit(6));
  setFn(g, 8, 8, bit(7));
  setFn(g, 7, 8, bit(8));
  for (let i = 9; i < 15; i++) setFn(g, 14 - i, 8, bit(i));
  for (let i = 0; i < 8; i++) setFn(g, n - 1 - i, 8, bit(i));
  for (let i = 8; i < 15; i++) setFn(g, 8, n - 15 + i, bit(i));
  setFn(g, 8, n - 8, 1);
}

/** Version bits (versions 7 and up), drawn twice. */
function drawVersion(g: Grid, v: number): void {
  if (v < 7) return;
  let rem = v;
  for (let i = 0; i < 12; i++) rem = (rem << 1) ^ ((rem >>> 11) * 0x1f25);
  const bits = (v << 12) | rem;
  for (let i = 0; i < 18; i++) {
    const a = g.n - 11 + (i % 3);
    const b = (i / 3) | 0;
    setFn(g, a, b, (bits >>> i) & 1);
    setFn(g, b, a, (bits >>> i) & 1);
  }
}

/** A square pattern of rings around (cx, cy): `ring(d)` says whether Chebyshev distance d is dark. */
function drawSquare(g: Grid, cx: number, cy: number, r: number, ring: (d: number) => boolean): void {
  for (let dy = -r; dy <= r; dy++) {
    for (let dx = -r; dx <= r; dx++) {
      const x = cx + dx;
      const y = cy + dy;
      if (x >= 0 && x < g.n && y >= 0 && y < g.n) setFn(g, x, y, ring(Math.max(Math.abs(dx), Math.abs(dy))) ? 1 : 0);
    }
  }
}

/** Finder, timing and alignment patterns, format and version areas. */
function drawFunctions(g: Grid, v: number, e: number): void {
  const n = g.n;
  for (let i = 0; i < n; i++) {
    setFn(g, 6, i, i % 2 ? 0 : 1);
    setFn(g, i, 6, i % 2 ? 0 : 1);
  }
  for (const [x, y] of [[3, 3], [n - 4, 3], [3, n - 4]] as const) drawSquare(g, x, y, 4, (d) => d !== 2 && d !== 4);
  const count = v > 1 ? ((v / 7) | 0) + 2 : 0;
  const step = v === 32 ? 26 : Math.floor((v * 4 + count * 2 + 1) / (count * 2 - 2)) * 2;
  const pos = v > 1 ? [6] : [];
  for (let i = 0; i <= count - 2; i++) pos.splice(1, 0, n - 7 - i * step);
  pos.forEach((x, i) => pos.forEach((y, j) => {
    if (!((i === 0 && (j === 0 || j === count - 1)) || (i === count - 1 && j === 0))) drawSquare(g, x, y, 2, (d) => d !== 1);
  }));
  drawFormat(g, e, 0);
  drawVersion(g, v);
}

/** Writes the codeword bits in the zigzag order over every non-function module. */
function drawCodewords(g: Grid, words: number[]): void {
  const n = g.n;
  let i = 0;
  for (let right = n - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    for (let vert = 0; vert < n; vert++) {
      for (let j = 0; j < 2; j++) {
        const x = right - j;
        const y = (right + 1) & 2 ? vert : n - 1 - vert;
        if (!g.fn[y * n + x] && i < words.length * 8) {
          g.dark[y * n + x] = (words[i >> 3]! >>> (7 - (i & 7))) & 1;
          i++;
        }
      }
    }
  }
}

const MASKS: ((x: number, y: number) => boolean)[] = [
  (x, y) => (x + y) % 2 === 0,
  (_, y) => y % 2 === 0,
  (x) => x % 3 === 0,
  (x, y) => (x + y) % 3 === 0,
  (x, y) => (((x / 3) | 0) + ((y / 2) | 0)) % 2 === 0,
  (x, y) => ((x * y) % 2) + ((x * y) % 3) === 0,
  (x, y) => (((x * y) % 2) + ((x * y) % 3)) % 2 === 0,
  (x, y) => ((x + y) % 2 + ((x * y) % 3)) % 2 === 0,
];

/** Flips the modules the mask covers; applying it twice undoes it. */
function applyMask(g: Grid, mask: number): void {
  for (let y = 0; y < g.n; y++) for (let x = 0; x < g.n; x++) if (!g.fn[y * g.n + x] && MASKS[mask]!(x, y)) g.dark[y * g.n + x] = g.dark[y * g.n + x]! ^ 1;
}

/** Penalty of one row or column: runs of five or more, and finder-like 1:1:3:1:1 patterns. */
function lineScore(at: (i: number) => number, n: number): number {
  const hist = [0, 0, 0, 0, 0, 0, 0];
  const add = (len: number): void => {
    hist.pop();
    hist.unshift(len + (hist[0] === 0 ? n : 0));
  };
  const finders = (): number => {
    const w = hist[1]!;
    const core = w > 0 && hist[2] === w && hist[3] === w * 3 && hist[4] === w && hist[5] === w;
    return (core && hist[0]! >= w * 4 && hist[6]! >= w ? 1 : 0) + (core && hist[6]! >= w * 4 && hist[0]! >= w ? 1 : 0);
  };
  let score = 0;
  let color = 0;
  let run = 0;
  for (let i = 0; i < n; i++) {
    if (at(i) === color) {
      run++;
      score += run === 5 ? 3 : run > 5 ? 1 : 0;
    } else {
      add(run);
      if (!color) score += finders() * 40;
      color = at(i);
      run = 1;
    }
  }
  if (color) {
    add(run);
    run = 0;
  }
  add(run + n);
  return score + finders() * 40;
}

/** The mask-choosing score: runs, finder-like patterns, 2x2 blocks and the dark/light balance. */
function penalty(g: Grid): number {
  const n = g.n;
  let score = 0;
  let dark = 0;
  for (let i = 0; i < n; i++) score += lineScore((x) => g.dark[i * n + x]!, n) + lineScore((y) => g.dark[y * n + i]!, n);
  for (let y = 0; y < n; y++) {
    for (let x = 0; x < n; x++) {
      const c = g.dark[y * n + x]!;
      dark += c;
      if (x < n - 1 && y < n - 1 && c === g.dark[y * n + x + 1] && c === g.dark[(y + 1) * n + x] && c === g.dark[(y + 1) * n + x + 1]) score += 3;
    }
  }
  const total = n * n;
  return score + (Math.floor((Math.abs(dark * 20 - total * 10) + total - 1) / total) - 1) * 10;
}

/**
 * `{ size, path }` for the QR code of `text`: `size` modules a side, quiet zone included; `path`
 * fills the dark modules, one `M x,y h n v1 h -n z` per horizontal run. `null` if it does not fit.
 */
export function qrPath(text: string): { size: number; path: string } | null {
  const bytes = new TextEncoder().encode(text);
  let v = 1;
  const bitsNeeded = (): number => 4 + (v < 10 ? 8 : 16) + bytes.length * 8;
  while (v <= 40 && bitsNeeded() > dataWords(v, 0) * 8) v++;
  if (v > 40) return null;
  let e = 0;
  for (const up of [1, 2]) if (bitsNeeded() <= dataWords(v, up) * 8) e = up;
  const n = v * 4 + 17;
  const g: Grid = { n, dark: new Uint8Array(n * n), fn: new Uint8Array(n * n) };
  drawFunctions(g, v, e);
  drawCodewords(g, interleave(dataCodewords(bytes, v, e), v, e));
  let best = 0;
  let low = Infinity;
  for (let m = 0; m < 8; m++) {
    applyMask(g, m);
    drawFormat(g, e, m);
    const p = penalty(g);
    if (p < low) [best, low] = [m, p];
    applyMask(g, m);
  }
  applyMask(g, best);
  drawFormat(g, e, best);
  let path = "";
  for (let y = 0; y < n; y++) {
    for (let x = 0; x < n; x++) {
      if (!g.dark[y * n + x]) continue;
      const start = x;
      while (x < n && g.dark[y * n + x]) x++;
      path += `M${start + QUIET},${y + QUIET}h${x - start}v1h-${x - start}z`;
    }
  }
  return { size: n + 2 * QUIET, path };
}
