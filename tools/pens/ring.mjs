// Hand-drawn rings for the spring theme, as three pictures (left cap, stretching middle, right
// cap) that the page layers as backgrounds: the same in Chromium and WebKit, and the caps keep their
// curve however long the phrase. Book: graphite, two grainy passes. Magazine: one bold felt-tip pass.
// The picture is as tall as the line box and the oval spans all of it: it clears the descenders
// and stacked diacritics inside the line, so it never reaches the lines above or below.
import { rng, fnv, n1, clamp, svg, stack, ringRow, RING_ROWS } from './common.mjs'

const W = 25.2, MW = 240, H = 36 // cap and middle width, picture height: about px at a 20px body
const INK = {
  book: { ink: ['#26262c', '#ece6ee'], red: ['#b02f1d', '#f39683'] },
  magazine: { ink: ['#1c1a19', '#efe9e0'], red: ['#d5281b', '#ff7d6b'] },
}
// A row is the line box plus a strip of .07em above and below (the sheet's transparent border), so a
// stroke never touches the row's edge: WebKit samples a neighbouring row there. In a book row (36) the
// line is 1.4..34.6, descenders end ~30 and stacked diacritics start ~5: each stroke hugs the line's
// edge and wanders only within the room that is left. Strokes of two rings on neighbouring lines
// keep ~1px apart. Dot-below marks reach deeper than descenders: the bottom stroke clears them by ~1px.
const MARGIN = 1.7, MARGIN_B = 1.6, ROOM_T = 0.3, ROOM_B = 0.4
const pt = ([x, y]) => `${n1(x)} ${n1(y)}`
const flip = (c) => c.map((p) => p.map(([x, y]) => [W - x, y]))
const stroke = (d, w, c) => `<path d="${d}" fill="none" stroke="${c}" stroke-width="${n1(w)}" stroke-linecap="round" stroke-linejoin="round"/>`

/**
 * One end of the oval: a straight run from the join, then two cubics round the end (top to the
 * far side to bottom). The end is a narrow ellipse, so its lower corner is back at the bottom by
 * the time the first letter starts and never cuts the glyph's descender or dot.
 */
function cap(r, { top, bot }) {
  const xl = 4.2 + r() * 1.4, rc = 10.5 + r() * 3.5, cy = H / 2 + (r() - 0.5) * 3.2 // each end its own reach and height: the oval leans
  const x1 = xl + rc, k = 0.6, j = (m) => (r() - 0.5) * m
  return [
    [[x1, top], [x1 - k * rc + j(1), top + r() * 0.3], [xl + j(0.5), cy - k * (cy - top) + j(1.2)], [xl, cy]],
    [[xl, cy], [xl + j(0.5), cy + k * (bot - cy) + j(1.2)], [x1 - k * rc + j(1), bot - r() * 0.3], [x1, bot]],
  ]
}
const capPath = ([a, b], jx) => `M${pt([jx, a[0][1]])}L${pt(a[0])}C${pt(a[1])} ${pt(a[2])} ${pt(a[3])}C${pt(b[1])} ${pt(b[2])} ${pt(b[3])}L${pt([jx, b[3][1]])}` // jx: where the join is (W, or 0 once flipped)

function bez(c, t) {
  const u = 1 - t
  return [0, 1].map((i) => u * u * u * c[0][i] + 3 * u * u * t * c[1][i] + 3 * u * t * t * c[2][i] + t * t * t * c[3][i])
}

/**
 * The overshoot: the stroke that closes the loop runs on past where it began, round the left side,
 * drifting inside the first pass and thinning out like a pen lifting. Left of the first letter, so
 * it never touches the text. Shrinking pieces, thick at the root.
 */
function tail(a, w, c, drift) {
  const n = 12, cx = a[0][0][0], cy = a[0][3][1]
  const along = (q) => (q <= 1 ? bez(a[0], q) : bez(a[1], q - 1))
  const at = (i) => {
    const s = i / n, [x, y] = along(0.62 + s * 0.68), [dx, dy] = [cx - x, cy - y], d = Math.hypot(dx, dy) || 1
    const o = drift * Math.pow(s, 1.3)
    return [x + (dx / d) * o, y + (dy / d) * o]
  }
  let out = ''
  for (let i = 0; i < n; i += 2) {
    const ww = w * (1 - 0.7 * (i / n))
    out += stroke(`M${[i, i + 1, i + 2].map((q) => pt(at(q))).join('L')}`, ww, c)
  }
  return out
}

/**
 * A long edge: from one join to the other, wandering by up to +-room/2 around the join's height.
 * The room is all the line box leaves beside the text, so the wander is small and fixed in px: the
 * page uses it only on a long ring; a short one gets the straight edge (`f`).
 */
function edge(r, y, room) {
  const f1 = 1.1 + r() * 0.9, f2 = 2.3 + r() * 1.5, p1 = r() * 6.28, p2 = r() * 6.28, N = 24
  const pts = []
  for (let i = 0; i <= N; i++) {
    const t = i / N, e = Math.pow(Math.sin(Math.PI * t), 2) // zero slope at both joins
    pts.push([MW * t, y + e * (room / 2) * (0.6 * Math.sin(2 * Math.PI * f1 * t + p1) + 0.4 * Math.sin(2 * Math.PI * f2 * t + p2))])
  }
  return `M${pts.map(pt).join('L')}`
}

/** One pass of the loop, cut into the three parts that share their joins. */
function pass(r, ref, w, c, tailDrift) {
  const lo = w / 2 + MARGIN, lob = w / 2 + MARGIN_B
  const top = lo + ROOM_T / 2 + (ref ? ref.top - lo - ROOM_T / 2 + (r() - 0.5) * 0.2 : (r() - 0.5) * 0.15)
  const bot = H - lob - ROOM_B / 2 + (ref ? ref.bot - (H - lob - ROOM_B / 2) + (r() - 0.5) * 0.2 : (r() - 0.5) * 0.15)
  const left = cap(r, { top, bot }), right = flip(cap(r, { top, bot }))
  return {
    ref: { top, bot },
    l: stroke(capPath(left, W), w, c) + (tailDrift ? tail(left, w, c, tailDrift) : ''),
    r: stroke(capPath(right, 0), w, c),
    f: stroke(`M0 ${n1(top)}H${MW}`, w, c) + stroke(`M0 ${n1(bot)}H${MW}`, w, c),
    m: stroke(edge(r, top, ROOM_T), w, c) + stroke(edge(r, bot, ROOM_B), w, c),
  }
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
  const c = INK[style][kind][dark]
  const r = rng(fnv(`${style}r${pen}`)) // the same drawing in light and dark
  const pencil = style === 'book'
  const a = pass(r, null, pencil ? 2.2 : 2.6, c, pencil ? 2 : 3.2 + r() * 0.8)
  const b = pencil ? pass(r, a.ref, 2.0, c, null) : null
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
