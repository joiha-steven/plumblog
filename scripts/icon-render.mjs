// Draws the default icon PNGs (web/icons/) from the paths and colours in
// crates/worker/src/mark.rs: the Worker has no rasterizer, and no image tool is worth a dependency
// for flat two-colour art. `node scripts/icon-render.mjs` writes them; `--check` (scripts/check)
// fails when a committed PNG's pixels differ.
import { readFileSync, writeFileSync } from "node:fs";
import { crc32, deflateSync, inflateSync } from "node:zlib";

const root = new URL("..", import.meta.url);
const mark = readFileSync(new URL("crates/worker/src/mark.rs", root), "utf8");
const value = (name) => {
  const m = mark.match(new RegExp(`const ${name}: &str = "([^"]+)";`));
  if (!m) throw new Error(`icon-render: no ${name} in mark.rs`);
  return m[1];
};
/** `translate(x y) scale(s)` as [s, x, y]. */
const placement = (name) => {
  const m = value(name).match(/^translate\((\d+) (\d+)\) scale\(([\d.]+)\)$/);
  if (!m) throw new Error(`icon-render: ${name} is not "translate(x y) scale(s)"`);
  return [m[3], m[1], m[2]].map(Number);
};
const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));

/** A path of M, L, C and Z commands, absolute or relative, as closed polygons `place`d on the 512 square. */
function polygons(d, [scale, dx, dy]) {
  const out = [];
  let at = [0, 0];
  let start = at;
  const put = ([x, y]) => out.at(-1).push([x * scale + dx, y * scale + dy]);
  for (const [, cmd, args] of d.matchAll(/([A-Za-z])([^A-Za-z]*)/g)) {
    const n = (args.match(/-?(\d*\.\d+|\d+)/g) ?? []).map(Number);
    const rel = cmd === cmd.toLowerCase();
    const pt = (i) => [n[i] + (rel ? at[0] : 0), n[i + 1] + (rel ? at[1] : 0)];
    const kind = cmd.toUpperCase();
    if (kind === "M") {
      at = start = pt(0);
      out.push([]);
      put(at);
    } else if (kind === "L") {
      at = pt(0);
      put(at);
    } else if (kind === "C") {
      for (let i = 0; i < n.length; i += 6) {
        const [a, b, c, e] = [at, pt(i), pt(i + 2), pt(i + 4)];
        for (let k = 1; k <= 48; k++) {
          const u = k / 48;
          const v = 1 - u;
          put([0, 1].map((j) => v ** 3 * a[j] + 3 * v * v * u * b[j] + 3 * v * u * u * c[j] + u ** 3 * e[j]));
        }
        at = e;
      }
    } else if (kind === "Z") at = start;
    else throw new Error(`icon-render: path command ${cmd}`);
  }
  return out;
}

/** A rounded square of side 512, corner radius `r`. */
function plate(r) {
  const out = [];
  for (const [cx, cy, from] of [[512 - r, r, -90], [512 - r, 512 - r, 0], [r, 512 - r, 90], [r, r, 180]]) {
    for (let k = 0; k <= 32; k++) {
      const a = ((from + (k * 90) / 32) * Math.PI) / 180;
      out.push([cx + r * Math.cos(a), cy + r * Math.sin(a)]);
    }
  }
  return [out];
}

const SUB = 8;

/** Even-odd coverage (0..1) of every pixel: SUB scanlines a row, exact across. */
function coverage(polys, size) {
  const cov = new Float64Array(size * size);
  const k = size / 512;
  for (let row = 0; row < size * SUB; row++) {
    const y = (row + 0.5) / SUB / k;
    const xs = [];
    for (const p of polys) {
      for (let i = 0; i < p.length; i++) {
        const [x1, y1] = p[i];
        const [x2, y2] = p[(i + 1) % p.length];
        if (y1 <= y !== y2 <= y) xs.push((x1 + ((y - y1) * (x2 - x1)) / (y2 - y1)) * k);
      }
    }
    xs.sort((a, b) => a - b);
    const line = Math.floor(row / SUB) * size;
    for (let i = 0; i + 1 < xs.length; i += 2) {
      const a = Math.max(0, xs[i]);
      const b = Math.min(size, xs[i + 1]);
      for (let x = Math.floor(a); x < b; x++) cov[line + x] += (Math.min(b, x + 1) - Math.max(a, x)) / SUB;
    }
  }
  return cov;
}

/** RGBA pixels: the plate, then the leaf and the fruit over it. Coverage in 16 steps keeps the colour count small. */
function draw({ size, color, radius, place }) {
  const step = (c) => Math.round(Math.min(1, c) * 16) / 16;
  const base = coverage(plate(radius), size);
  const layers = [["LEAF", "BRAND_LEAF"], ["FRUIT", "BRAND_PLUM"]].map(([d, c]) => [coverage(polygons(value(d), place), size), rgb(value(c))]);
  const bg = rgb(value(color));
  const px = Buffer.alloc(size * size * 4);
  for (let i = 0; i < size * size; i++) {
    let mix = bg;
    for (const [cov, ink] of layers) {
      const a = step(cov[i]);
      mix = mix.map((v, j) => v + (ink[j] - v) * a);
    }
    const alpha = radius ? step(base[i]) : 1;
    px.set([...(alpha ? mix.map(Math.round) : [0, 0, 0]), Math.round(alpha * 255)], i * 4);
  }
  return px;
}

function chunk(type, data) {
  const body = Buffer.concat([Buffer.from(type), data]);
  const out = Buffer.alloc(body.length + 8);
  out.writeUInt32BE(data.length, 0);
  body.copy(out, 4);
  out.writeUInt32BE(crc32(body), body.length + 4);
  return out;
}

/** A palette PNG (tRNS only when a colour is not opaque), the smallest form for this art. */
function png(size, px) {
  const seen = new Map();
  for (let i = 0; i < px.length; i += 4) seen.set(px.readUInt32BE(i), 0);
  // Translucent colours first, so tRNS stays short.
  const colors = [...seen.keys()].sort((a, b) => (a & 255) - (b & 255) || a - b);
  if (colors.length > 256) throw new Error(`icon-render: ${colors.length} colours`);
  colors.forEach((c, i) => seen.set(c, i));
  const rows = Buffer.alloc(size * (size + 1));
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) rows[y * (size + 1) + 1 + x] = seen.get(px.readUInt32BE((y * size + x) * 4));
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr.set([8, 3, 0, 0, 0], 8);
  const alphas = colors.map((c) => c & 255).filter((a) => a < 255);
  return Buffer.concat([
    Buffer.from("\x89PNG\r\n\x1a\n", "latin1"),
    chunk("IHDR", ihdr),
    chunk("PLTE", Buffer.from(colors.flatMap((c) => [c >>> 24, (c >>> 16) & 255, (c >>> 8) & 255]))),
    ...(alphas.length ? [chunk("tRNS", Buffer.from(alphas))] : []),
    chunk("IDAT", deflateSync(rows, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/** The image data, uncompressed: the same pixels whatever zlib made the file. */
function pixels(file) {
  const parts = {};
  for (let at = 8; at < file.length; at += file.readUInt32BE(at) + 12) {
    const type = file.toString("latin1", at + 4, at + 8);
    const data = file.subarray(at + 8, at + 8 + file.readUInt32BE(at));
    parts[type] = type === "IDAT" ? inflateSync(data) : data;
  }
  return Buffer.concat(["IHDR", "PLTE", "tRNS", "IDAT"].map((t) => parts[t] ?? Buffer.alloc(0)));
}

const touch = { size: 180, radius: 0, place: placement("PLACE_TOUCH") };
const any = { color: "SITE_PLATE", radius: Number(value("CORNER")), place: placement("PLACE_ANY") };
const ICONS = {
  "site-180": { ...touch, color: "SITE_PLATE" },
  "site-192": { ...any, size: 192 },
  "site-512": { ...any, size: 512 },
  "admin-180": { ...touch, color: "BRAND_PLATE" },
};

const check = process.argv.includes("--check");
let stale = 0;
for (const [name, icon] of Object.entries(ICONS)) {
  const path = new URL(`web/icons/${name}.png`, root);
  const file = png(icon.size, draw(icon));
  if (!check) writeFileSync(path, file);
  else if (!pixels(readFileSync(path)).equals(pixels(file))) {
    console.error(`icon-render: ${name}.png is not what mark.rs draws; run \`node scripts/icon-render.mjs\``);
    stale++;
  }
  if (!check) console.log(`${name}.png ${file.length} bytes`);
}
process.exit(stale ? 1 : 0);
