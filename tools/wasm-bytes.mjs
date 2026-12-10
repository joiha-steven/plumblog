// Groups `twiggy top` CSV rows by feature. Shallow sizes only: what each symbol itself holds.
// Generic code (core, alloc, serde) is counted under "Runtime and libraries", and a route
// handler's async state machine is counted under its router (api), not under the feature it
// serves: both are limits of reading symbol names, and the table says so.
import { readFileSync } from 'node:fs'

const FEATURES = [
  ['Router and API handlers (all routes, admin and public)', ['plumblog_worker::api', 'plumblog_worker::handle', 'plumblog_worker::admin', 'plumblog_worker::limit_key']],
  ['Reader pages', ['plumblog_worker::pages']],
  ['Storage (D1 queries, store traits)', ['plumblog_worker::d1', 'plumblog_store']],
  ['Theme engine (templates, render)', ['minijinja', 'plumblog_render', 'plumblog_worker::theme_runtime', 'plumblog_worker::theme_package', 'plumblog_cache']],
  ['Markdown', ['pulldown_cmark', 'plumblog_markdown']],
  ['Math (LaTeX to MathML)', ['pulldown_latex']],
  ['Auth and tokens', ['plumblog_auth', 'plumblog_worker::webcrypto']],
  ['Stats', ['plumblog_worker::stats']],
  ['Comments', ['plumblog_worker::comments', 'plumblog_comments']],
  ['Outgoing webhooks', ['plumblog_webhook', 'plumblog_worker::webhooks']],
  ['Cron jobs, package updates, plugin packages', ['plumblog_worker::jobs', 'plumblog_worker::package_updates', 'plumblog_worker::plugin_package', 'plumblog_worker::lazy_js']],
  ['Media', ['plumblog_worker::media']],
  ['System log, i18n, model types', ['plumblog_syslog', 'plumblog_i18n', 'plumblog_model']],
  ['Runtime and libraries (core, alloc, serde, url, js bindings)', ['core', 'alloc', 'std', 'hashbrown', 'serde_json', 'serde_wasm_bindgen', 'url', 'idna', 'unicode_normalization', 'unicase', 'js_sys', 'web_sys', 'wasm_bindgen', 'worker', 'dlmalloc', 'compiler_builtins']],
]
// Sections a release build strips or that are not code: left out of the shares.
const NOT_SHIPPED = /^("function names" subsection|custom section|"?__wbindgen_describe)/
const rows = readFileSync(process.argv[2], 'utf8').trim().split('\n').slice(1).map(parseRow)

function parseRow(line) {
  const m = line.match(/^(.*),(\d+),[\d.]+,[^,]*,[^,]*$/)
  return { name: m[1].replace(/^"|"$/g, '').replace(/""/g, '"'), size: Number(m[2]) }
}
// `<crate[hash]::path as Trait>::f` or `crate[hash]::path`: the crate, then the first module.
function symbolKey(name) {
  const m = name.match(/^<*\(*(?:&(?:mut )?)?([A-Za-z_0-9]+)\[[0-9a-f]+\]::([A-Za-z_0-9]+)?/)
  if (!m) return null
  return m[1] === 'plumblog_worker' ? `${m[1]}::${m[2] ?? ''}` : m[1]
}

const bytes = new Map(FEATURES.map(([n]) => [n, 0]))
let rodata = 0, unmatched = 0, imports = 0, notShipped = 0
for (const { name, size } of rows) {
  if (name.startsWith('data segment')) { rodata += size; continue }
  if (/^(export|import) /.test(name) || name === 'export' || name === 'import') { imports += size; continue }
  if (NOT_SHIPPED.test(name)) { notShipped += size; continue }
  const key = symbolKey(name)
  const hit = key && FEATURES.find(([, prefixes]) => prefixes.includes(key))
  if (hit) bytes.set(hit[0], bytes.get(hit[0]) + size)
  else unmatched += size
}
const code = [...bytes.values()].reduce((a, b) => a + b, 0) + unmatched
const total = code + rodata + imports
const kb = (n) => (n / 1024).toFixed(0).padStart(6)
const pct = (n) => ((100 * n) / total).toFixed(1).padStart(5)
console.log('| Feature | KB | Share |\n|---|---:|---:|')
for (const [name, n] of [...bytes].sort((a, b) => b[1] - a[1])) console.log(`| ${name} | ${kb(n)} | ${pct(n)}% |`)
console.log(`| Code no name rule matched (closures, other crates) | ${kb(unmatched)} | ${pct(unmatched)}% |`)
console.log(`| Data (strings, embedded theme and locales, tables) | ${kb(rodata)} | ${pct(rodata)}% |`)
console.log(`| Imports and exports | ${kb(imports)} | ${pct(imports)}% |`)
console.log(`| **Total counted** | ${kb(total)} | 100% |`)
console.log(`\nLeft out (stripped in a release): ${(notShipped / 1024).toFixed(0)} KB of names, debug and binding metadata.`)
