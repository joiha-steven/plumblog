// Hand-drawn rings for the spring theme, as three pictures (left cap, stretching middle, right
// cap) that the page layers as backgrounds: the same in Chromium and WebKit, and the caps keep their
// curve however long the phrase. Book: graphite, two grainy passes. Magazine: one bold felt-tip pass.
// The ring overflows the line box like a pen circling on paper: the picture is the font box plus
// ~9px above and below (the sheet's vertical padding, no line moves), and the stroke is a real
// oval round the text, not a stadium. Strokes are filled ribbons so the width can follow the pen:
// full on the sides, thinner where the stroke runs over the neighbouring lines.
import { rng, fnv, n1, svg, stack, ringRow, RING_ROWS } from './common.mjs'

// Drawn at a 20px em. W: cap width (1.3em), MW: middle width, H: font box (28) + 9.5 + 9.5.
const W = 26, MW = 240, H = 47
const INK = {
  book: { ink: ['#26262c', '#ece6ee'], red: ['#b02f1d', '#f39683'] },
  magazine: { ink: ['#1c1a19', '#efe9e0'], red: ['#d5281b', '#ff7d6b'] },
}
// Stroke centres, in picture px. The font box is y 9.5..37.5; ink sits at 10.4..35.3. Line pitch
// is 33: the line above ends its descenders ~8px above the box, the line below starts its accents
// ~8px under it, so a centre 6px out leaves ~0.4px to either neighbour at the thinnest stroke.
const TOP = 4.6, BOT = 40.0, BULGE = 1.0 // the caps join BULGE inside the apex a long edge swells to
const THIN = { book: 0.8, magazine: 0.72 } // top and bottom edges: share of the side width
const GROW = { book: 0, magazine: 0.7 } // the felt-tip is thicker: its centre line sits further out
let cur = 'book' // the style being drawn (the helpers below read its weights)
const pt = ([x, y]) => `${n1(x)} ${n1(y)}`
const sm = (t) => t * t * (3 - 2 * t) // smoothstep: zero slope at both ends

/** Left end of one pass: half an ellipse from the top join round the leftmost point to the bottom join. */
function capParams(r, ref, wob) {
  const j = (m) => (r() - 0.5) * m
  const top = TOP - GROW[cur] + BULGE + j(wob) + (ref ? ref.top - TOP - BULGE : 0), bot = BOT + GROW[cur] - BULGE + j(wob) + (ref ? ref.bot - BOT + BULGE : 0)
  return { top, bot, cy: (top + bot) / 2 + j(2.6), xl: 5.4 + r() * 1.6 + (ref ? j(2.4) : 0), tilt: j(5) }
}
function capPoint(c, t, grow = 0) {
  const rx = W - c.xl + grow, up = c.cy - c.top + grow, dn = c.bot - c.cy + grow
  const ry = Math.cos(t) >= 0 ? up : dn
  return [W - rx * Math.sin(t), c.cy - ry * Math.cos(t) + c.tilt * Math.sin(t)]
}
/** Pressure along the cap: thin at the top and bottom (t = 0, pi), full at the side. */
const capWidth = (w, t) => w * (THIN[cur] + (1 - THIN[cur]) * Math.sin(t))

/** A filled stroke along points [x, y, width]: offset both sides by the normal. */
function ribbon(pts, c) {
  const side = (s) => pts.map(([x, y, w], i) => {
    const [ax, ay] = pts[Math.max(0, i - 1)], [bx, by] = pts[Math.min(pts.length - 1, i + 1)]
    const d = Math.hypot(bx - ax, by - ay) || 1
    return [x - ((by - ay) / d) * (w / 2) * s, y + ((bx - ax) / d) * (w / 2) * s]
  })
  const a = side(1), b = side(-1).reverse()
  return `<path d="M${a.map(pt).join('L')}L${b.map(pt).join('L')}Z" fill="${c}"/>`
}

const N = 28
/** One cap as a ribbon, with its flush joins reaching 1px past the picture edge so layers meet. */
function capRibbon(c, w, col, flip) {
  const pts = []
  for (let i = 0; i <= N; i++) {
    const t = (Math.PI * i) / N, [x, y] = capPoint(c, t)
    pts.push([x, y, capWidth(w, t)])
  }
  const a = pts[0], z = pts[N]
  const all = [[W + 1, a[1], a[2]], ...pts, [W + 1, z[1], z[2]]]
  return ribbon(flip ? all.map(([x, y, ww]) => [W - x, y, ww]) : all, col)
}

/**
 * The overshoot: the stroke that closes the loop goes on past where it began, round the same oval
 * a little way, drifting outward and thinning like a pen that did not stop at once.
 */
function tail(c, w, col, { reach, drift }) {
  const n = 14, pts = []
  for (let i = 0; i <= n; i++) {
    const s = i / n, t = 0.04 + s * reach
    const [x, y] = capPoint(c, t, drift * Math.pow(s, 1.1))
    pts.push([x, y, capWidth(w, t) * (1 - 0.85 * Math.pow(s, 1.4))])
  }
  return ribbon(pts, col)
}

/** A long edge from the left join to the right join: bulges outward and wanders a little (`wander` 0 = short ring). */
function edge(r, yl, yr, out, wander, w) {
  const f = 1 + r() * 1.2, p = r() * 6.28, f2 = 2.4 + r() * 1.6, p2 = r() * 6.28
  const pts = []
  for (let i = 0; i <= N; i++) {
    const t = i / N, e = Math.pow(Math.sin(Math.PI * t), 2)
    const y = yl + (yr - yl) * sm(t) + e * (out + wander * 0.7 * (0.6 * Math.sin(2 * Math.PI * f * t + p) + 0.4 * Math.sin(2 * Math.PI * f2 * t + p2)))
    pts.push([-1 + ((MW + 2) * i) / N, y, w * (1 + (wander ? 0.1 * Math.sin(2 * Math.PI * f2 * t + p) : 0))])
  }
  return pts
}

/** One pass of the loop: both caps, and the long and the short middle, sharing their joins. */
function pass(r, ref, w, col, tl) {
  const L = capParams(r, ref && ref.l, 0.8), R = capParams(r, ref && ref.r, 0.8)
  R.tilt = -L.tilt * (0.6 + r() * 0.8)
  const wt = w * THIN[cur]
  const m = (wander) => ribbon(edge(r, L.top, R.top, -BULGE, wander, wt), col) + ribbon(edge(r, L.bot, R.bot, BULGE, wander, wt), col)
  return { ref: { l: L, r: R }, l: capRibbon(L, w, col, false) + (tl ? tail(L, w, col, tl) : ''), r: capRibbon(R, w, col, true), f: m(0), m: m(1.0) }
}

/**
 * Pencil grain: one noise field for all three parts (each reads it from its own place along the
 * ring), so it carries across the joins without a step. Fine and slightly streaked along the stroke.
 */
function grained(body, part, seed) {
  const off = part === 'l' ? 0 : part === 'r' ? W + MW : W, w = part === 'l' || part === 'r' ? W : MW
  const f = `<filter id="g" filterUnits="userSpaceOnUse" x="${off}" y="0" width="${w}" height="${H}"><feTurbulence type="fractalNoise" baseFrequency="0.8 1.5" numOctaves="2" seed="${seed}"/><feColorMatrix values="0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 2.1 -.12"/><feComposite in="SourceGraphic" operator="in"/></filter>`
  return svg(w, H, `<g filter="url(#g)" transform="translate(${-off} 0)"><g transform="translate(${off} 0)">${body}</g></g>`, f)
}

function ring(style, pen, kind, dark) {
  cur = style
  const c = INK[style][kind][dark]
  const r = rng(fnv(`${style}r${pen}`)) // the same drawing in light and dark
  const pencil = style === 'book'
  const a = pass(r, null, pencil ? 2.0 : 3.0, c, pencil ? { reach: 0.8, drift: 1.8 } : { reach: 1.2, drift: 3.6 })
  const b = pencil ? pass(r, a.ref, 1.9, c, null) : null
  const seed = 1 + Math.floor(r() * 90)
  const out = {}
  for (const part of ['l', 'm', 'f', 'r']) {
    const w = part === 'l' || part === 'r' ? W : MW
    const body = a[part] + (b ? b[part] : '')
    out[part] = pencil ? grained(body, part, seed) : svg(w, H, body)
  }
  return out
}

export function ringFiles(style) {
  const rows = { l: [], m: [], f: [], r: [] }
  for (const dark of [0, 1]) {
    for (const kind of ['ink', 'red']) {
      for (let p = 0; p < 8; p++) {
        const parts = ring(style, p, kind, dark)
        for (const k of Object.keys(parts)) rows[k][ringRow(dark, kind, p)] = parts[k]
      }
    }
  }
  const out = { 'ring-c': stack([...rows.l, ...rows.r], W, H), 'ring-m': stack([...rows.f, ...rows.m], MW, H) }
  if (rows.l.length !== RING_ROWS) throw new Error('ring rows')
  return out
}
