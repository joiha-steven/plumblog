#!/usr/bin/env node
// Draws the hand-made text marks of the spring theme's Book ("pencil") and Magazine ("marker and
// editor's pen") styles: a few sprite SVGs in themes/spring/assets/pens/<style>/ and the sheet
// assets/pens/<style>.css (layout of the marks + which sprite row each pen uses), which post.html
// links only on a post with marks. Writer only has headline rules, written to templates/pen-writer.html,
// which post.html puts into the page. The core only emits <mark data-color data-form data-pen> and
// <u data-pen>. Files are few on purpose: each theme file costs the push document ~100 bytes.
// Every shape comes from a seeded generator, so a rerun changes nothing.
// Usage: node tools/gen-spring-pens.mjs [--check]   (--check fails when anything is out of date)
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { gzipSync } from 'node:zlib'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'
import { ringFiles } from './pens/ring.mjs'
import { fillFiles } from './pens/fill.mjs'
import { RING_ROWS, RING_CAPS, HL_ROWS, HL_CAPS, HL_TILES, ringRow, hlRow, ulRow, rowPos, INKS } from './pens/common.mjs'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
/** Light is bare; dark sits under the OS preference (unless the reader chose light) or the saved choice. */
const SCHEMES = [
  { dark: 0, prefix: '', media: null },
  { dark: 1, prefix: ':root:not([data-theme="light"]) ', media: '(prefers-color-scheme: dark)' },
  { dark: 1, prefix: ':root[data-theme="dark"] ', media: null },
]

/** What a rule does: pick the sprite row of its pen, per layer. */
function rules(dark) {
  const out = []
  for (const c of INKS) {
    for (let p = 0; p < 4; p++) {
      const i = hlRow(dark, c, p), [l, r, m] = [rowPos(i, HL_CAPS), rowPos(i + HL_ROWS, HL_CAPS), rowPos(i, HL_TILES)]
      out.push({ sels: [p, p + 4].map((q) => `mark[data-color="${c}"][data-pen="${q}"]:not([data-form])`), body: `background-position:left ${l}%,right ${r}%,0 ${m}%` })
    }
  }
  for (const k of ['ink', 'red']) {
    for (let p = 0; p < 8; p++) {
      const i = ringRow(dark, k, p), [l, r, f, m] = [rowPos(i, RING_CAPS), rowPos(i + RING_ROWS, RING_CAPS), rowPos(i, RING_CAPS), rowPos(i + RING_ROWS, RING_CAPS)]
      const sel = `mark[data-form="ring"]${k === 'red' ? '[data-color="red"]' : ':not([data-color])'}[data-pen="${p}"]`
      out.push({ sels: [sel], body: `background-position:left ${l}%,right ${r}%,center ${f}%,center ${m}%` })
    }
  }
  for (let p = 0; p < 4; p++) {
    out.push({ sels: [`u[data-pen="${p}"]`, `u[data-pen="${p + 4}"]`], body: `background-position:0 ${rowPos(HL_ROWS + ulRow(dark, p), HL_TILES)}%` })
  }
  return out
}

const render = (rs, prefix) => rs.map((r) => `${r.sels.map((s) => prefix + s).join(',')}{${r.body}}`).join('\n')

// Layout only (the rows are picked in pens/<style>.css, which a post with marks links). Highlight:
// caps as wide as the side padding (the margin takes it back, so an end stays in the mark's own box)
// and a 4em tile under the text. Ring: left cap, stretching middle, right cap, no border-image
// (WebKit draws a line across it); the side padding is the oval's room, the margin gives part of it
// back so the stroke clears its neighbours. The layers overlap a
// little at each join so no hairline shows between them.
// Ring height: the font box (1.4em) + 2 x (.405em pad + .07em border) = 2.35em, so the oval overflows the line (1.65em) like a pen circling on paper; vertical padding moves no line.
const RING_PAD = '.405em'
// Ring side padding: Chrome reserves no end padding for a cloned fragment when it breaks a line, so a
// wrapped ring runs past the column by that much. It stays under the room beside the column: the
// gutter on a phone, much more on a desktop (vw, not %: an inline box's % is its own block's width;
// 1rem spare for a scrollbar). Print has no gutter, only the page margin: 2rem of room there.
const RING_ROOM = 'max(var(--gutter,1rem),(100vw - var(--measure,100vw)) / 2 - 1rem)'
const RING_PRINT = '@media print{mark[data-form="ring"]{--room:2rem}}'
const RING_SIDE = 'min(1em,calc(var(--room) * .9))'
// End cap width (1.3em, its stroke about a quarter of that in from the box edge): narrower once the
// room limits large text (headings on a phone), so the stroke stays clear of the letters.
const RING_CAP = 'min(1.3em,calc(var(--room) * 1.2))'
const BASE = [
  `mark:not([data-form]){background:none;border-radius:0;padding:.1em .2em .08em;margin:0 -.2em;background-repeat:no-repeat,no-repeat,repeat-x;background-size:.2em ${HL_CAPS * 100}%,.2em ${HL_CAPS * 100}%,4em ${HL_TILES * 100}%;background-clip:padding-box,padding-box,content-box;background-origin:padding-box,padding-box,content-box;-webkit-box-decoration-break:clone;box-decoration-break:clone}`,
  'mark[data-form="ring"]{--room:RINGROOM;--cap:RINGCAP;--caps:calc(var(--cap) * 2 - .14em);background:none;border:0 solid transparent;border-block-width:.07em;border-radius:0;padding:RINGPAD RINGSIDE;margin:0 -.08em;background-origin:border-box;background-repeat:no-repeat;background-size:min(var(--cap),calc(50% + .04em)) 6400%,min(var(--cap),calc(50% + .04em)) 6400%,clamp(0px,calc((5em - (100% - var(--caps))) * 1000),calc(100% - var(--caps))) 6400%,clamp(0px,calc(((100% - var(--caps)) - 5em) * 1000),calc(100% - var(--caps))) 6400%;-webkit-box-decoration-break:clone;box-decoration-break:clone}',
  RING_PRINT,
  `u{text-decoration-color:transparent;padding-bottom:.2em;background-repeat:repeat-x;background-size:4em ${HL_TILES * 100}%;-webkit-box-decoration-break:clone;box-decoration-break:clone}`,
]

// A ringed headline: the ring is taller than a headline's line, so a wrapped one struck through the
// line above. It takes about the pitch of body text instead, and two empty boxes give the extra half
// leading back, so a one-line headline does not move. The half leading is a whole number of pixels, or
// the text would round to another place. That needs each headline's own line height: h1 from
// styles/<style>.css, the others from the text sheet. Book's h2 has its numeral as the first box (its
// em is .6 of the heading's). Writer keeps the core ring, so its sheet holds only this. All of it sits
// behind @supports: without round() (Chrome 105-124 has :has but not it) a rule with var() is not
// dropped but falls back to the inherited line height, so the old look would be lost.
const PITCH = 1.7
const H1_LINE = { writer: 1.18, book: 1.1, magazine: 1 }
function headline(style) {
  const has = ':has(mark[data-form="ring"])'
  const rule = (sel, line, more) => {
    const half = `round(up,${more},1px)`
    return `${sel}${has}{line-height:calc(${line} + 2 * ${half})}:where(${sel}${has})::before{content:"";display:table;margin-bottom:calc(-1 * ${half})}:where(${sel}${has})::after{content:"";display:table;margin-top:calc(-1 * ${half})}`
  }
  const h1 = H1_LINE[style]
  const out = [
    rule('.prose h1', `${h1}em`, `${+((PITCH - h1) / 2).toFixed(3)}em`),
    rule('.prose :is(h2,h3,h4)', 'var(--ty-line)', `(${PITCH}em - var(--ty-line)) / 2`),
  ]
  if (style === 'book') out.push(`.prose h2${has}::before{margin-bottom:calc(var(--u) * .5 - round(up,(${PITCH}em / .6 - var(--ty-line)) / 2,1px))}`)
  return `@supports (line-height:round(up,1px,1px)){\n${out.join('\n')}\n}`
}

/** Relative url()s: they resolve from the sheet's own folder, bundled or pushed. */
function picker(style) {
  const img = (n) => `url(${style}/${n}.svg)`
  const parts = [
    `mark:not([data-form]){background-image:${img('hl-c')},${img('hl-c')},${img('hl-m')}}`,
    `mark[data-form="ring"]{background-image:${img('ring-c')},${img('ring-c')},${img('ring-m')},${img('ring-m')}}`,
    `u{background-image:${img('hl-m')}}`,
  ]
  for (const s of SCHEMES) {
    const r = render(rules(s.dark), s.prefix)
    parts.push(s.media ? `@media ${s.media}{\n${r}\n}` : r)
  }
  return `/* Generated by tools/gen-spring-pens.mjs, do not edit. */\n${BASE.join('\n').replace('RINGPAD', RING_PAD).replaceAll('RINGSIDE', RING_SIDE).replace('RINGROOM', RING_ROOM).replace('RINGCAP', RING_CAP)}\n${headline(style)}\n${parts.join('\n')}\n`
}

function files(style) {
  return { ...fillFiles(style), ...ringFiles(style) }
}

const check = process.argv.includes('--check')
let stale = false
/** Compare or write one generated sheet. */
function single(file, css) {
  if (!check) writeFileSync(file, css)
  else if (!existsSync(file) || readFileSync(file, 'utf8') !== css) stale = true
}

// Writer's few heading rules go into the page: a linked sheet this small only holds back the first paint.
single(join(root, 'themes/spring/templates/pen-writer.html'), `{#- Generated by tools/gen-spring-pens.mjs, do not edit. #}\n<style>\n${headline('writer')}\n</style>\n`)
for (const style of ['book', 'magazine']) {
  const sheet = picker(style)
  const sheetFile = join(root, `themes/spring/assets/pens/${style}.css`)
  const dir = join(root, `themes/spring/assets/pens/${style}`)
  const want = files(style)
  const have = existsSync(dir) ? readdirSync(dir) : []
  const bytes = Object.values(want).reduce((n, s) => n + s.length, 0)
  console.log(`${style}: ${Object.keys(want).length} svg files, ${bytes} B; pens/${style}.css ${sheet.length} B raw, ${gzipSync(sheet, { level: 9 }).length} B gzip`)
  if (check) {
    const names = Object.keys(want).map((n) => `${n}.svg`)
    const same = names.every((n) => have.includes(n) && readFileSync(join(dir, n), 'utf8') === want[n.slice(0, -4)])
    const old = existsSync(sheetFile) ? readFileSync(sheetFile, 'utf8') : ''
    if (sheet !== old || !same || have.length !== names.length) stale = true
    continue
  }
  mkdirSync(dir, { recursive: true })
  for (const n of have) rmSync(join(dir, n))
  for (const [n, s] of Object.entries(want)) writeFileSync(join(dir, `${n}.svg`), s)
  writeFileSync(sheetFile, sheet)
}
if (stale) { console.error('generated pens are out of date: run node tools/gen-spring-pens.mjs'); process.exit(1) }
