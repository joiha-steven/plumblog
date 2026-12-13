// Shared pieces of the spring pen generators: seeded randomness and SVG assembly.
export function rng(seed) {
  let a = seed >>> 0
  return () => {
    a = (a + 0x6d2b79f5) | 0
    let t = Math.imul(a ^ (a >>> 15), 1 | a)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}
export function fnv(s) {
  let h = 0x811c9dc5
  for (const c of s) h = Math.imul(h ^ c.charCodeAt(0), 0x01000193)
  return h >>> 0
}
export const n1 = (x) => +x.toFixed(1)
export const clamp = (x, lo, hi) => Math.min(hi, Math.max(lo, x))

/** A stretchable picture: the page decides its size, the drawing is only proportions. */
export function svg(w, h, body, defs = '') {
  const d = defs ? `<defs>${defs}</defs>` : ''
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none">${d}${body}</svg>\n`
}

/** Pencil grain: noise alpha that multiplies the drawing (`lo` = how dark the gaps between grains stay). */
export function grain(w, h, seed, fx, lo) {
  const k = n1((1 - lo) * 2.4)
  return `<filter id="g" filterUnits="userSpaceOnUse" x="0" y="0" width="${w}" height="${h}"><feTurbulence type="fractalNoise" baseFrequency="${fx}" numOctaves="1" seed="${seed}"/><feColorMatrix values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 ${k} ${n1(lo - k * 0.25)}"/><feComposite in="SourceGraphic" operator="in"/></filter>`
}

/* A theme file costs the push document ~100 bytes, so each kind of picture is ONE sprite: the
 * variants stacked as equal rows, and the page picks a row with background-position (a percent
 * position of a sprite N boxes tall is row i at i/(N-1)). Strokes keep clear of a row's edge. */
/** The inks, as `HIGHLIGHT_COLORS` in crates/markdown names them. */
export const INKS = ['yellow', 'green', 'pink', 'orange', 'blue']
export const RING_ROWS = 32, HL_ROWS = INKS.length * 8, UL_ROWS = 8
// Layers that share a file: caps are the left rows then the right rows; the highlight tile shares with the underline.
export const RING_CAPS = RING_ROWS * 2, HL_CAPS = HL_ROWS * 2, HL_TILES = HL_ROWS + UL_ROWS
export const ringRow = (dark, kind, pen) => dark * 16 + (kind === 'red' ? 8 : 0) + pen
export const hlRow = (dark, color, pen) => dark * INKS.length * 4 + INKS.indexOf(color) * 4 + pen
export const ulRow = (dark, pen) => dark * 4 + pen
export const rowPos = (i, n) => +((i / (n - 1)) * 100).toFixed(3)

/** Stacks row pictures (as `svg()` made them, equal size, ids `g`/`c`) into one sprite. */
export function stack(rows, w, h) {
  const inner = rows.map((row, i) => {
    const body = /^<svg [^>]*>(.*)<\/svg>\s*$/s.exec(row)[1]
    const own = body.replace(/id="(\w)"/g, `id="$1${i}"`).replace(/url\(#(\w)\)/g, `url(#$1${i})`)
    return `<svg y="${i * h}" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none">${own}</svg>`
  })
  return svg(w, h * rows.length, inner.join(''))
}
