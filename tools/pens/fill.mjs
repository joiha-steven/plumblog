// Highlights and underlines for the spring theme's Book and Magazine styles. A highlight is three
// pictures the page layers: a left end and a right end, each as wide as the mark's side padding (so
// a ragged end never leaves the mark's own box), and a 4em tile that repeats under the text.
import { rng, fnv, n1, svg, stack, hlRow, ulRow, HL_ROWS, INKS } from './common.mjs'

const CAP = 3.6, TILE = 72, H = 30 // px at an 18px body: .2em, 4em, ~1.6em
/** Marker pigments: the theme's own highlight tokens, [light, dark]. */
const MARKER = { yellow: ['#fff0a3', '#4f3608'], green: ['#c9f2c7', '#1b4126'], pink: ['#ffd1e8', '#5a2448'], orange: ['#ffd8ad', '#612a0c'], blue: ['#cbe4ff', '#173e63'] }
/** Coloured pencil: a soft wash and a lighter hatch on top, [light, dark] each; low contrast so the text reads. */
const PENCIL = {
  yellow: { wash: ['#f6dc62', '#8a6a18'], hatch: ['#d9ae1c', '#d8b44a'] },
  green: { wash: ['#9bd69a', '#2f6b42'], hatch: ['#4fa05a', '#7fc58e'] },
  pink: { wash: ['#f3a9cf', '#8a3a66'], hatch: ['#d2639f', '#e48cbc'] },
  orange: { wash: ['#ffbd80', '#94491c'], hatch: ['#e08530', '#efa766'] },
  blue: { wash: ['#a3ccf5', '#2a5c8f'], hatch: ['#4f8fd0', '#85b8ea'] },
}
const INK = { book: ['#4a4a52', '#cfcad2'], magazine: ['#1c1a19', '#efe9e0'] }

/** The band's outline for one picture: ragged or soft ends only where the picture is an end. */
function outline(side, r, y0, y1, edge, soft = false) {
  const wob = () => (r() - 0.5) * 1.2
  if (side === 'm') {
    const t = [y0 + wob(), y0 + wob()], b = [y1 + wob(), y1 + wob()]
    return `M0 ${y0}C20 ${n1(t[0])} 52 ${n1(t[1])} ${TILE} ${y0}L${TILE} ${y1}C52 ${n1(b[1])} 20 ${n1(b[0])} 0 ${y1}Z`
  }
  const e = edge(r), L = side === 'l'
  const x = (v) => n1(L ? v : CAP - v)
  const far = L ? CAP : 0, ym = (y0 + y1) / 2
  if (soft) return `M${far} ${y0}Q${x(e[0])} ${y0 + 1} ${x(e[1])} ${n1(ym)}Q${x(e[0])} ${y1 - 1} ${far} ${y1}Z`
  return `M${far} ${y0}L${x(e[0])} ${n1(y0 + e[2])}L${x(e[1])} ${n1(ym)}L${x(e[3])} ${n1(y1 - e[4])}L${far} ${y1}Z`
}

function highlight(style, pen, color, dark) {
  const out = {}
  const bounds = (rr) => [3.5 + rr() * 1.5, H - 3.5 - rr() * 1.5]
  for (const side of ['l', 'r', 'm']) {
    const r = rng(fnv(`${style}h${pen}${color}${side}`))
    const [y0, y1] = bounds(rng(fnv(`${style}b${pen}`))) // joins must meet
    const w = side === 'm' ? TILE : CAP
    if (style === 'magazine') {
      // Felt-tip: a chisel nib, so the left end slants and the right one is blunter. Two passes, the second paler.
      const c = MARKER[color][dark]
      const edge = (q) => [0.5 + q() * 1.2, 0.3 + q() * 1.4, 2.4 + q(), 0.5 + q() * 1.2, 0.8 + q()]
      const a = outline(side, r, y0, y1, edge)
      const b = outline(side, r, y0 + 2.2, Math.min(H - 1, y1 + 1.4), edge)
      out[side] = svg(w, H, `<path d="${a}" fill="${c}" fill-opacity="${dark ? 0.9 : 0.88}"/><path d="${b}" fill="${c}" fill-opacity="${dark ? 0.4 : 0.45}"/>`)
      continue
    }
    const p = PENCIL[color], i = dark
    const edge = (q) => [0.6 + q() * 1, 0.4 + q() * 1, 1.2 + q(), 0.5 + q(), 1 + q()]
    const clip = `<clipPath id="c"><path d="${outline(side, r, y0, y1, edge, true)}"/></clipPath>`
    // Hatch spaced exactly like the cap is wide, so the lines run on from one picture to the next.
    const lines = []
    for (let k = -4; k <= 24; k++) lines.push(`M${n1(k * CAP)} ${H + 2}l9 ${-H - 4}`)
    out[side] = svg(w, H, `<g clip-path="url(#c)"><rect width="${w}" height="${H}" fill="${p.wash[i]}" fill-opacity="${dark ? 0.42 : 0.45}"/><path d="${lines.join('')}" stroke="${p.hatch[i]}" stroke-width="1" stroke-opacity="${dark ? 0.12 : 0.2}" fill="none"/></g>`, clip)
  }
  return out
}

function highlightRows(style) {
  const rows = { l: [], m: [], r: [] }
  for (const dark of [0, 1]) {
    for (const color of INKS) {
      for (let p = 0; p < 4; p++) {
        const parts = highlight(style, p, color, dark)
        for (const k of Object.keys(parts)) rows[k][hlRow(dark, color, p)] = parts[k]
      }
    }
  }
  return rows
}

/** A line that wanders; the tile is seamless (it ends at the height it starts). */
function wave(r, amp, w, n) {
  const ys = [0]
  for (let i = 1; i < n; i++) ys.push((r() - 0.5) * 2 * amp)
  ys.push(0)
  let d = `M0 ${n1(5 + ys[0])}`
  for (let i = 1; i <= n; i++) {
    const x = (w * i) / n
    d += `S${n1(x - w / n / 2)} ${n1(5 + ys[i] + (r() - 0.5) * amp * 0.6)} ${n1(x)} ${n1(5 + ys[i])}`
  }
  return d
}

const UW = TILE // an underline tile is as wide as the highlight tile (4em), so they share a file

function underlineRows(style) {
  const rows = []
  for (const dark of [0, 1]) {
    for (let p = 0; p < 4; p++) {
      const r = rng(fnv(`${style}u${p}`))
      const c = INK[style][dark]
      const lift = `translate(0 ${H - 10})` // one row is as tall as the mark's box; the line sits low in it
      if (style === 'book') {
        const d = wave(r, 1.3, UW, 5)
        rows[ulRow(dark, p)] = svg(UW, H, `<path transform="${lift}" d="${d}" fill="none" stroke="${c}" stroke-width="${n1(1.1 + r() * 0.5)}" stroke-linecap="round" opacity=".85"/>`)
      } else {
        const bow = 0.8 + r() * 1.6, d = wave(r, 1.6, UW, 4)
        rows[ulRow(dark, p)] = svg(UW, H, `<path transform="${lift} translate(0 ${n1(-bow / 2)})" d="${d}" fill="none" stroke="${c}" stroke-width="${n1(2 + r() * 0.8)}" stroke-linecap="round"/>`)
      }
    }
  }
  return rows
}

/** Two files: both ends of every highlight, and the highlight tiles with the underline tiles below them. */
export function fillFiles(style) {
  const h = highlightRows(style)
  return {
    'hl-c': stack([...h.l, ...h.r], CAP, H),
    'hl-m': stack([...h.m, ...underlineRows(style)], TILE, H),
  }
}
