// Preload for every admin test (`node --import ./admin-test/setup.mjs --test ...`, see AGENTS.md).
// Why: when assert.equal(domNode, other) fails, node builds its diff with util.inspect at depth 1000
// and customInspect off, so it walks the whole happy-dom tree and the process grows to GBs
// (a frozen 48 GB machine, 2026-12-05). We swap every DOM value (node, window, event, ...) for a
// short identity token before the real assertion runs: equality keeps its meaning, the message is short.
import assert from "node:assert/strict";
import legacy from "node:assert";

const MAX_DEPTH = 5;
const MAX_VISITS = 5000;
const ids = new WeakMap();
let nextId = 1;

const isDom = (v) =>
  v !== null &&
  typeof v === "object" &&
  (typeof v.nodeType === "number" ||
    "happyDOM" in v ||
    typeof v.ownerDocument === "object" ||
    typeof v.defaultView === "object" ||
    typeof v.addEventListener === "function" ||
    (typeof v.constructor === "function" && /Window|Event$|NodeList|HTMLCollection|DOMTokenList|CSSStyle|Collection$/.test(v.constructor.name)));

function describe(v) {
  if (!ids.has(v)) ids.set(v, nextId++);
  let d = v.constructor?.name ?? "Object";
  try {
    if (v.nodeType === 1) d = String(v.outerHTML).slice(0, 200);
    else if (v.nodeType === 3) d = `#text ${JSON.stringify(String(v.data).slice(0, 80))}`;
    else if (v.nodeType === 9) d = "#document";
  } catch {}
  return `[DOM#${ids.get(v)} ${d}]`;
}

// Returns the value with DOM objects replaced by tokens; the original when it holds none.
function clean(v, depth = 0, budget = { n: MAX_VISITS }) {
  if (v === null || typeof v !== "object") return v;
  if (isDom(v)) return describe(v);
  if (depth >= MAX_DEPTH || --budget.n < 0) return v;
  const proto = Object.getPrototypeOf(v);
  let out;
  if (Array.isArray(v)) out = v.map((x) => clean(x, depth + 1, budget));
  else if (proto === Object.prototype || proto === null) {
    out = {};
    for (const k of Object.keys(v)) out[k] = clean(v[k], depth + 1, budget);
  } else return v;
  const same = Array.isArray(v) ? out.every((x, i) => x === v[i]) : Object.keys(v).every((k) => out[k] === v[k]);
  return same ? v : out;
}

const METHODS = ["equal", "notEqual", "strictEqual", "notStrictEqual", "deepEqual", "notDeepEqual", "deepStrictEqual", "notDeepStrictEqual", "partialDeepStrictEqual"];
for (const target of [assert, legacy]) {
  for (const m of METHODS) {
    const orig = target[m];
    if (typeof orig !== "function") continue;
    target[m] = function (actual, expected, ...rest) {
      return orig.call(this, clean(actual), clean(expected), ...rest);
    };
  }
}

// Why: tests import the bundled admin as a `data:text/javascript;base64,...` URL, so every stack
// frame in it carried the whole bundle (about 2 MB). One logged error printed ~10 such lines, and
// the CI log grew to 50 MB, which looked like a 20-minute hang in shard 1 (2026-12-07). Frames now
// show `data:<N KB module>` instead; line and column stay, file:// frames are untouched.
const DATA_URL = /data:text\/javascript;base64,[A-Za-z0-9+/=]+/g;
const short = (s) => s.replace(DATA_URL, (u) => `data:<${Math.round(u.length / 1365)} KB module>`);
Error.prepareStackTrace = (err, frames) => {
  let head;
  try {
    head = String(err);
  } catch {
    head = "Error";
  }
  return short([head, ...frames.map((f) => `    at ${f}`)].join("\n"));
};

// The build embeds this map (scripts/admin-build `--define`); loadArea reads it for the page sheets, and no test area has one.
globalThis.AREA_HASHES = { langs: ["en"], areas: {} };
