// The stats plugin's beacon (plugins/stats/partials/body_end.html) against the wire contract:
// runs the real inline script in a vm with a small stand-in browser (events, clock, timers,
// layout), so depth math, hide/load rules and suppression are tested on the shipped bytes.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { gzipSync } from "node:zlib";
import vm from "node:vm";

const PARTIAL = readFileSync(new URL("../../plugins/stats/partials/body_end.html", import.meta.url), "utf8");
const SCRIPT = /<script>([\s\S]*)<\/script>/.exec(PARTIAL)[1];
const code = (dnt) => SCRIPT.replace(/\{\{[^}]*\}\}/, dnt ? "1" : "0");

class Target {
  #l = new Map();
  addEventListener(type, fn, opts) {
    const list = this.#l.get(type) ?? [];
    list.push({ fn, once: typeof opts === "object" && opts.once });
    this.#l.set(type, list);
  }
  removeEventListener(type, fn) {
    this.#l.set(type, (this.#l.get(type) ?? []).filter((x) => x.fn !== fn));
  }
  fire(type, ev = {}) {
    for (const x of [...(this.#l.get(type) ?? [])]) {
      if (x.once) this.removeEventListener(type, x.fn);
      x.fn({ type, ...ev });
    }
  }
  count(type) {
    return (this.#l.get(type) ?? []).length;
  }
}

// `body`: where the post body sits in the document, as {top, height}.
function page(opts = {}) {
  const w = new Target();
  const d = new Target();
  const elements = { body: opts.body ?? { top: 0, height: 3000 } };
  for (const key of ["data-pb-body", "article", "main", "no-results"]) if (opts[key]) elements[key] = opts[key];
  const box = (el) => ({ top: el.top - w.scrollY, height: el.height });
  const node = (el) => ({ getBoundingClientRect: () => box(el) });
  Object.assign(w, { scrollY: 0, innerHeight: 800 });
  w.self = w;
  w.top = opts.iframe ? {} : w;
  Object.assign(d, {
    visibilityState: opts.hidden ? "hidden" : "visible",
    prerendering: !!opts.prerendering,
    referrer: opts.referrer ?? "",
    documentElement: { lang: opts.lang ?? "en" },
    body: node(elements.body),
    querySelector(sel) {
      if (sel === "[data-pb-body]") return elements["data-pb-body"] && node(elements["data-pb-body"]);
      if (sel === "article") return elements.article && node(elements.article);
      if (sel === "main") return elements.main && node(elements.main);
      if (sel === "[data-pb-no-results]") return elements["no-results"] ? {} : null;
      return null;
    },
  });
  const env = { clock: 1_000_000, sent: [], fetched: [], intervals: new Map(), nextId: 1, w, d, elements };
  const nav = { webdriver: false, doNotTrack: null, globalPrivacyControl: undefined, ...opts.nav };
  if (opts.beacon !== null) {
    nav.sendBeacon = (url, body) => {
      env.sent.push({ url, body, json: JSON.parse(body) });
      return opts.beacon ?? true;
    };
  }
  const sandbox = {
    window: w,
    document: d,
    navigator: nav,
    location: { pathname: opts.path ?? "/p/x", search: opts.search ?? "" },
    Date: { now: () => env.clock },
    fetch: (url, init) => {
      env.fetched.push({ url, init });
      return opts.fetch ? opts.fetch() : Promise.resolve();
    },
    setInterval: (fn) => (env.intervals.set(env.nextId, fn), env.nextId++),
    clearInterval: (id) => env.intervals.delete(id),
    JSON,
    Math,
  };
  vm.runInNewContext(code(opts.dnt), sandbox);
  env.hits = () => env.sent.map((s) => s.json);
  env.advance = (ms) => {
    for (let t = 0; t < ms; t += 1000) {
      env.clock += 1000;
      for (const fn of [...env.intervals.values()]) fn();
    }
  };
  env.scrollTo = (y) => {
    w.scrollY = y;
    w.fire("scroll");
  };
  env.setVisible = (v) => {
    d.visibilityState = v;
    d.fire("visibilitychange");
  };
  return env;
}

test("size: the rendered script is at most 900 bytes gzipped", () => {
  const bytes = gzipSync(`<script>${code(false)}</script>`, { level: 9 }).length;
  console.log(`stats beacon: ${bytes} B gzipped`);
  assert.ok(bytes <= 900, `${bytes} B`);
});

test("load hit carries path, lang, referrer, search and no-results; omits empties", () => {
  const a = page({ path: "/p/x", lang: "vi", referrer: "https://r.example/a", search: "?utm_source=x", "no-results": {} });
  assert.deepEqual(a.hits(), [{ k: "v", p: "/p/x", l: "vi", r: "https://r.example/a", s: "?utm_source=x", z: 1 }]);
  assert.equal(a.sent[0].url, "/_pb/hit");
  assert.equal(typeof a.sent[0].body, "string");
  const b = page({ lang: "" });
  assert.deepEqual(b.hits(), [{ k: "v", p: "/p/x", l: "" }]);
});

test("depth: a body shorter than the viewport and fully visible is 100", () => {
  const e = page({ body: { top: 100, height: 300 } });
  e.w.fire("pagehide");
  assert.deepEqual(e.hits()[1], { k: "h", p: "/p/x", d0: 0, d1: 100, e: 0 });
});

test("depth: middle, bottom and clamping", () => {
  const e = page({ body: { top: 0, height: 3000 } });
  e.scrollTo(1000); // viewport bottom at 1800 of 3000
  e.setVisible("hidden");
  assert.equal(e.hits()[1].d1, 60);

  const bottom = page({ body: { top: 0, height: 3000 } });
  bottom.scrollTo(5000); // far past the end
  bottom.w.fire("pagehide");
  assert.equal(bottom.hits()[1].d1, 100);

  // The body starts below the viewport bottom: depth 0 clamps, so no hide hit at all.
  const below = page({ body: { top: 1500, height: 2000 } });
  below.w.fire("pagehide");
  assert.equal(below.sent.length, 1);

  // A zero-height body counts as fully seen.
  const flat = page({ body: { top: 0, height: 0 } });
  flat.w.fire("pagehide");
  assert.equal(flat.hits()[1].d1, 100);
});

// Post body: [data-pb-body], else <article>, else <main>, else the document body. Each case has
// the lower-priority elements present too, so a wrong order changes the depth.
const pick = (extra) => {
  const e = page({ body: { top: 0, height: 8000 }, ...extra });
  e.w.fire("pagehide");
  return e.hits()[1]?.d1;
};
const MAIN = { top: 0, height: 1600 }; // 800 / 1600 = 50
const ARTICLE = { top: 0, height: 3200 }; // 25
const MARKED = { top: 0, height: 4000 }; // 20
test("depth: [data-pb-body] wins over article and main", () => {
  assert.equal(pick({ main: MAIN, article: ARTICLE, "data-pb-body": MARKED }), 20);
});
test("depth: without [data-pb-body], <article> wins over main", () => {
  assert.equal(pick({ main: MAIN, article: ARTICLE }), 25);
});
test("depth: without [data-pb-body] or <article>, <main>", () => {
  assert.equal(pick({ main: MAIN }), 50);
});
test("depth: none of them, the document body", () => {
  assert.equal(pick({}), 10); // 800 / 8000
});

test("hide hit only when depth grew; pagehide after visibilitychange adds nothing", () => {
  const e = page();
  e.setVisible("hidden"); // depth 27 > 0
  assert.equal(e.sent.length, 2);
  e.w.fire("pagehide"); // same depth
  assert.equal(e.sent.length, 2);
  e.setVisible("visible");
  e.setVisible("hidden"); // came back, did not go deeper
  assert.equal(e.sent.length, 2);
});

test("second hide after return carries the previous depth as d0 and the engaged time since the last hide", () => {
  const e = page();
  e.scrollTo(500); // bottom 1300 -> 43
  e.advance(4000); // input at t0, so 4 s engaged
  e.setVisible("hidden");
  assert.deepEqual(e.hits()[1], { k: "h", p: "/p/x", d0: 0, d1: 43, e: 4000 });
  e.setVisible("visible");
  e.scrollTo(2200); // bottom 3000 -> 100
  e.advance(2000);
  e.setVisible("hidden");
  assert.deepEqual(e.hits()[2], { k: "h", p: "/p/x", d0: 43, d1: 100, e: 2000 });
});

test("engaged time is counted only for input in the last 15 s and not while hidden", () => {
  const e = page();
  e.advance(5000);
  e.w.fire("pointermove");
  e.advance(20_000);
  e.scrollTo(900); // input again, resets the 15 s window
  e.advance(1000);
  e.setVisible("hidden");
  assert.equal(e.hits()[1].e, 14_000 + 1000);
  e.w.fire("keydown");
  e.advance(5000); // hidden: nothing counted
  e.setVisible("visible");
  e.scrollTo(2200);
  e.setVisible("hidden");
  assert.equal(e.hits()[2].e, 0);
  e.w.fire("pageshow", { persisted: true });
  assert.equal(e.intervals.size, 1, "a restored view does not stack a second timer");
});

test("input listeners are passive and one set", () => {
  const e = page();
  for (const t of ["scroll", "pointerdown", "keydown", "pointermove"]) assert.equal(e.w.count(t), 1, t);
});

test("bfcache restore is a new view: new load hit, depth back to 0", () => {
  const e = page();
  e.scrollTo(2200);
  e.w.fire("pagehide"); // d1 100
  e.w.fire("pageshow", { persisted: false });
  assert.equal(e.sent.length, 2, "a normal pageshow is not a new view");
  e.w.scrollY = 0;
  e.w.fire("pageshow", { persisted: true });
  assert.equal(e.hits()[2].k, "v");
  e.scrollTo(500);
  e.w.fire("pagehide");
  assert.deepEqual(e.hits()[3], { k: "h", p: "/p/x", d0: 0, d1: 43, e: 0 });
});

test("a prerendered page sends nothing until it is activated", () => {
  const e = page({ prerendering: true });
  e.w.fire("pagehide");
  assert.equal(e.sent.length, 0);
  e.d.prerendering = false;
  e.d.fire("prerenderingchange");
  assert.equal(e.hits().length, 1);
  assert.equal(e.hits()[0].k, "v");
});

test("a page opened in a hidden tab sends its load hit at the first visible moment, once", () => {
  const e = page({ hidden: true });
  assert.equal(e.sent.length, 0);
  e.setVisible("visible");
  assert.equal(e.hits().length, 1);
  e.setVisible("hidden");
  e.setVisible("visible");
  assert.equal(e.hits().filter((h) => h.k === "v").length, 1);
});

test("suppressed: webdriver, iframe; DNT and GPC only when the option is on", () => {
  assert.equal(page({ nav: { webdriver: true } }).sent.length, 0);
  assert.equal(page({ iframe: true }).sent.length, 0);
  assert.equal(page({ dnt: true, nav: { doNotTrack: "1" } }).sent.length, 0);
  assert.equal(page({ dnt: true, nav: { globalPrivacyControl: true } }).sent.length, 0);
  assert.equal(page({ dnt: false, nav: { doNotTrack: "1" } }).sent.length, 1);
  assert.equal(page({ dnt: false, nav: { globalPrivacyControl: true } }).sent.length, 1);
  assert.equal(page({ dnt: true, nav: { doNotTrack: "0" } }).sent.length, 1);
  const quiet = page({ nav: { webdriver: true } });
  assert.equal(quiet.w.count("pagehide"), 0, "a suppressed beacon installs nothing");
});

test("payload stays within 1024 bytes; long referrer and search are cut", () => {
  const long = "a".repeat(3000);
  const e = page({ path: "/" + "p".repeat(511), referrer: "https://r.example/" + long, search: "?q=" + long, lang: "x".repeat(40) });
  const [hit] = e.hits();
  assert.ok(e.sent[0].body.length <= 1024, `${e.sent[0].body.length} B`);
  assert.equal(hit.p.length, 512);
  assert.ok(hit.r.length <= 512 && hit.s.length <= 512);
  assert.ok(hit.l.length <= 16);
  assert.ok(hit.r.startsWith("https://r.example/"), "the host part survives");
  assert.deepEqual(Object.keys(hit).sort(), ["k", "l", "p", "r", "s"]);

  const moderate = page({ referrer: "https://r.example/" + "b".repeat(300), search: "?utm_source=" + "c".repeat(300) });
  assert.equal(moderate.hits()[0].r.length, 318, "short enough is sent whole");
  assert.equal(moderate.hits()[0].s.length, 312);
});

test("delivery falls back to fetch with keepalive when sendBeacon is missing or refuses", () => {
  for (const beacon of [null, false]) {
    const e = page({ beacon });
    assert.equal(e.fetched.length, 1);
    assert.equal(e.fetched[0].url, "/_pb/hit");
    assert.equal(e.fetched[0].init.method, "POST");
    assert.equal(e.fetched[0].init.keepalive, true);
    assert.equal(JSON.parse(e.fetched[0].init.body).k, "v");
  }
  assert.equal(page().fetched.length, 0);
});

test("depth is the deepest point reached, not where the reader hid the page", () => {
  const e = page();
  e.scrollTo(2200); // bottom of the body: 100
  e.scrollTo(0); // back to the top
  e.setVisible("hidden");
  assert.deepEqual(e.hits()[1], { k: "h", p: "/p/x", d0: 0, d1: 100, e: 0 });
  // The maximum is per sent hit: after it, a shallower return sends nothing.
  e.setVisible("visible");
  e.scrollTo(0);
  e.setVisible("hidden");
  assert.equal(e.sent.length, 2);
});

test("the serialized body fits 1024 bytes even when escaping doubles the characters", () => {
  for (const ch of ["\\", '"', "\n"]) {
    const e = page({ search: "?q=" + ch.repeat(600), referrer: "https://r.example/" + ch.repeat(600) });
    const bytes = (s) => Buffer.byteLength(s);
    assert.ok(bytes(e.sent[0].body) <= 1024, `load body with ${JSON.stringify(ch)}: ${bytes(e.sent[0].body)} B`);
    assert.equal(e.hits()[0].k, "v");
    assert.ok(e.hits()[0].r.startsWith("https://r.example/"), "the referrer host survives");
    e.scrollTo(2200);
    e.w.fire("pagehide");
    assert.ok(bytes(e.sent[1].body) <= 1024, "hide body");
  }
  const long = page({ path: "/" + "p".repeat(511), search: "?q=" + "\\".repeat(600), "no-results": {} });
  assert.ok(Buffer.byteLength(long.sent[0].body) <= 1024);
});

test("offline: a rejected fallback fetch leaves no unhandled rejection", async () => {
  const seen = [];
  const on = (e) => seen.push(e);
  process.on("unhandledRejection", on);
  try {
    const e = page({ beacon: null, fetch: () => Promise.reject(new TypeError("Failed to fetch")) });
    assert.equal(e.fetched.length, 1);
    for (let i = 0; i < 3; i++) await new Promise((ok) => setImmediate(ok));
  } finally {
    process.off("unhandledRejection", on);
  }
  assert.deepEqual(seen, []);
});
