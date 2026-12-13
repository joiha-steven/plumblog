// Hand-drawn rings for the spring theme, as three pictures (left cap, stretching middle, right
// cap) that the page layers as backgrounds: the same in Chromium and WebKit, and the caps keep their
// curve however long the phrase. Book: graphite, two grainy passes. Magazine: one bold felt-tip pass.
import { rng, fnv, n1, clamp, svg, grain, stack, ringRow, RING_ROWS } from './common.mjs'

const W = 25.2, H = 32, CY = 16 // cap width and picture height, in px at an 18px body (1.4em, ~1.75em)
const INK = {
  book: { ink: ['#26262c', '#ece6ee'], red: ['#b02f1d', '#f39683'] },
  magazine: { ink: ['#1c1a19', '#efe9e0'], red: ['#d5281b', '#ff7d6b'] },
}

/** Where a pass puts its caps: each side its own reach and height, so the oval tilts a little. */
function shape(r, ref) {
  const side = (b) => ({
    xl: clamp(b.xl + (r() - 0.5) * 1.4, 2.2, 4.6),
    yt: clamp(b.yt + (r() - 0.4) * 1.4, 3.4, 5.4),
    yb: clamp(b.yb + (r() - 0.6) * 1.4, H - 5.4, H - 3.4),
  })
  const base = ref ?? {
    l: { xl: 2 + r() * 1.8, yt: 3.8 + r() * 1.4, yb: H - 3.8 - r() * 1.4 },
    r: { xl: 2 + r() * 1.8, yt: 3.8 + r() * 1.4, yb: H - 3.8 - r() * 1.4 },
  }
  // Both caps meet the middle (or each other, on a short word) at nearly the same height: a step there reads as a glitch.
  const l = side(base.l), rt = side(base.r)
  rt.yt = clamp(l.yt + (r() - 0.5) * 0.6, 3.4, 5.4)
  rt.yb = clamp(l.yb + (r() - 0.5) * 0.6, H - 5.4, H - 3.4)
  return { l, r: rt, base }
}

/** Left cap as two cubics (top edge to its far left, then on to the bottom edge), a little uneven. */
function arcs(r, { xl, yt, yb }) {
  const rx = W - xl, j = (k) => (r() - 0.5) * k
  return [
    [[W, yt], [W - 0.58 * rx + j(2), yt + j(0.6)], [xl + j(0.8), CY - 0.58 * (CY - yt) + j(2)], [xl, CY + j(1.2)]],
    [[xl, CY], [xl + j(0.8), CY + 0.58 * (yb - CY) + j(2)], [W - 0.58 * rx + j(2), yb + j(0.6)], [W, yb]],
  ]
}
const flip = (c) => c.map((p) => p.map(([x, y]) => [n1(W - x), n1(y)]))
const pt = ([x, y]) => `${n1(x)} ${n1(y)}`
const pathOf = ([a, b]) => `M${pt(a[0])}C${pt(a[1])} ${pt(a[2])} ${pt(a[3])}C${pt(b[1])} ${pt(b[2])} ${pt(b[3])}`

function bez(c, t) {
  const u = 1 - t
  return [0, 1].map((i) => u * u * u * c[0][i] + 3 * u * u * t * c[1][i] + 3 * u * t * t * c[2][i] + t * t * t * c[3][i])
}

/**
 * The overshoot: the stroke that closes the loop runs on past where it began, drifting a little
 * inside the first pass and thinning out, like a pen lifting. Drawn as shrinking pieces.
 */
function tail(a, w, c, r) {
  const along = []
  for (let i = 0; i <= 14; i++) along.push(i <= 8 ? bez(a[0], 0.5 + (i / 8) * 0.5) : bez(a[1], ((i - 8) / 6) * 0.55))
  const drift = 1.6 + r() * 1.2
  const pts = along.map(([x, y], i) => {
    const s = i / 14, [nx, ny] = [W - x, CY - y], d = Math.hypot(nx, ny) || 1
    const o = drift * s * s
    return [x + (nx / d) * o, y + (ny / d) * o]
  })
  const cut = [[0, 6, 1], [6, 10, 0.7], [10, 14, 0.42]]
  return cut.map(([s, e, k]) => `<path d="M${pts.slice(s, e + 1).map(pt).join('L')}" fill="none" stroke="${c}" stroke-width="${n1(w * k)}" stroke-linecap="round" stroke-linejoin="round"/>`).join('')
}

/** One pass of the loop, cut into the three parts that share their joins. */
function pass(r, ref, w, c) {
  const s = shape(r, ref)
  const left = arcs(r, s.l), right = flip(arcs(r, s.r))
  const j = () => (r() - 0.5) * 2.4
  // Flat at both ends so it meets the caps without a step, wandering in between.
  const mid = (y0, y1) => { const m = (y0 + y1) / 2 + j(); return `M0 ${n1(y0)}C25 ${n1(y0)} 38 ${n1(m)} 50 ${n1(m)}S75 ${n1(y1)} 100 ${n1(y1)}` }
  const st = (d) => `<path d="${d}" fill="none" stroke="${c}" stroke-width="${w}" stroke-linecap="round" stroke-linejoin="round"/>`
  return {
    base: s.base,
    l: st(pathOf(left)) + tail(left, w, c, r),
    r: st(pathOf(right)),
    m: st(mid(s.l.yt, s.r.yt)) + st(mid(s.l.yb, s.r.yb)),
  }
}

function ring(style, pen, kind, dark) {
  const c = INK[style][kind][dark]
  const r = rng(fnv(`${style}r${pen}`)) // the same drawing in light and dark
  const pencil = style === 'book'
  const a = pass(r, null, pencil ? 2.3 : 3.5, c)
  const b = pencil ? pass(r, a.base, 2.1, c) : null
  const out = {}
  for (const part of ['l', 'm', 'r']) {
    const w = part === 'm' ? 100 : W
    const body = a[part] + (b ? b[part] : '')
    if (!pencil) { out[part] = svg(w, H, body); continue }
    const f = grain(w, H, 1 + Math.floor(r() * 90), part === 'm' ? '0.7 0.9' : '0.4 0.9', 0.6)
    out[part] = svg(w, H, `<g filter="url(#g)" opacity=".92">${body}</g>`, f)
  }
  return out
}

export function ringFiles(style) {
  const rows = { l: [], m: [], r: [] }
  for (const dark of [0, 1]) {
    for (const kind of ['ink', 'red']) {
      for (let p = 0; p < 8; p++) {
        const parts = ring(style, p, kind, dark)
        for (const k of Object.keys(parts)) rows[k][ringRow(dark, kind, p)] = parts[k]
      }
    }
  }
  const out = { 'ring-c': stack([...rows.l, ...rows.r], W, H), 'ring-m': stack(rows.m, 100, H) }
  if (rows.l.length !== RING_ROWS) throw new Error('ring rows')
  return out
}
