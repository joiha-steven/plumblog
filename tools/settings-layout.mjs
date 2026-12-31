// The Settings layout rules (docs/design.md, "Admin settings layout") in a real WebKit engine, against a
// served admin with the mock API (scripts/webkit-smoke runs it after the smoke test):
//
//   node tools/settings-layout.mjs http://localhost:8790
//
// Why: the rules are numbers (two columns only where each can be 320 px, gaps, help text at most 60ch), and the
// admin's own tests run in Node, which lays nothing out. Each screen named below must keep them, on both sides of
// every shell switch (phone, tablet, icon rail at 1024, full sidebar at 1100).
import { webkit } from "playwright-core";

const base = process.argv[2];
if (!base) {
  console.error("usage: node tools/settings-layout.mjs BASE_URL");
  process.exit(2);
}

const ADD = "button.btn.primary[aria-expanded]";
/** Screen, path, what must be on it before it is measured (something its data draws, never a heading that is there
 * while it loads: Update's switches went unmeasured, #879), a button that opens its form (or null), and whether
 * it has fields that pair (a screen of lists and full-width fields has none). */
const SCREENS = [
  ["General", "/admin/settings", "#set-site_title", null, true],
  ["People", "/admin/settings/users", ".usr", ADD, true],
  ["Redirects", "/admin/settings/redirects", ".rd-path", ADD, true],
  ["Webhooks", "/admin/settings/webhooks", ".wh-list", ADD, false],
  ["Update", "/admin/settings/update", "#upd-remember", null, false],
  ["System log", "/admin/settings/log", ".log-item", null, false],
  ["Appearance", "/admin/settings/appearance", "#th-p-installed .pk-list", null, false],
  ["Appearance options", "/admin/settings/appearance?tab=options", "#app-excerpt_words", null, true],
  ["Plugins", "/admin/settings/plugins", ".pk-list", null, false],
  ["Plugin options", "/admin/settings/plugins?tab=options", "#pk-p-options form", null, false],
];
const WIDTHS = [375, 768, 1023, 1024, 1100, 1232, 1440];
/** --sp-24 between the columns, --sp-16 between rows, --half-min the narrowest column. */
const GAP = 24;
const ROW_GAP = 16;
const HALF_MIN = 320;

/** A window `w` wide, without the admin's service worker: on every first visit it downloads the whole admin (over 300
 * files) while the page is still loading. On a busy machine the page's own last requests waited seconds behind those
 * (#964), and none of it is layout. webkit-smoke.mjs runs with the worker. */
const view = (w) => ({ viewport: { width: w, height: 900 }, serviceWorkers: "block" });

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failures.push(what);
};
const near = (a, b) => Math.abs(a - b) < 1.5;
/** The page's requests still without an answer, as text, for a failure's message. */
const watchRequests = (page) => {
  const open = new Map();
  page.on("request", (r) => open.set(r, Date.now()));
  for (const over of ["requestfinished", "requestfailed"]) page.on(over, (r) => open.delete(r));
  return () => [...open].map(([r, at]) => `${new URL(r.url()).pathname} for ${Date.now() - at} ms`).join(", ") || "none";
};
/** Waits for `step` (a goto or a selector) at most 10 s; a miss is a FAIL named `what`, never a thrown timeout that skips the rest.
 * `waiting` (watchRequests) adds what the page was still asking for. */
const ready = async (step, what, waiting) => {
  const why = await step().then(
    () => null,
    // The first lines name the call that gave up and what it waited for.
    (e) => e.message.split("\n").slice(0, 3).map((l) => l.trim()).join(" "),
  );
  if (why !== null) check(false, `${what}: not ready (${why})${waiting ? `; unanswered requests: ${waiting()}` : ""}`);
  return why === null;
};
const WAIT = { timeout: 10_000 };
/** `sel` is there, nothing on the page is still loading and its fonts are in: only then is its layout the final one. */
const drawn = async (page, sel) => {
  await page.waitForSelector(sel, WAIT);
  await page.waitForFunction(() => !document.querySelector('main [aria-busy="true"]') && document.fonts.status === "loaded", null, WAIT);
};

/** Every `.cols` box on the page (a section, or a form panel in one): its content box, gaps, each child's box, and its help text's widths. */
const measure = () =>
  // A box in a hidden tab panel has no layout to measure.
  [...document.querySelectorAll(".cols")].filter((sec) => sec.getClientRects().length > 0).map((sec) => {
    const cs = getComputedStyle(sec);
    const r = sec.getBoundingClientRect();
    const px = (k) => parseFloat(cs[k]);
    const left = r.left + px("borderLeftWidth") + px("paddingLeft");
    const width = r.width - px("borderLeftWidth") - px("paddingLeft") - px("paddingRight") - px("borderRightWidth");
    // 60ch in the help text's own font.
    const probe = document.createElement("span");
    probe.className = "hint";
    probe.style.setProperty("display", "block");
    probe.style.setProperty("width", "60ch");
    sec.append(probe);
    const ch60 = probe.getBoundingClientRect().width;
    probe.remove();
    const kids = [...sec.children]
      .filter((k) => k.getClientRects().length > 0)
      .map((k) => {
        const b = k.getBoundingClientRect();
        // The system log's filter row bleeds to the screen edge below 768 px on purpose, so it can scroll
        // (components.css, `.filters.inset`); from 768 up it is an ordinary field.
        const bleed = innerWidth < 768 && k.matches(".filters.inset");
        // Text and the tab bar (Appearance, Plugins) are as wide as their content, not the row.
        return { half: k.classList.contains("half"), solo: k.classList.contains("lone"), text: k.matches('.hint, .grp-help, .seg[role="tablist"]'), bleed, left: b.left, right: b.right, top: b.top, width: b.width };
      });
    const hints = [...sec.querySelectorAll(".hint, .grp-help")].filter((x) => x.getClientRects().length > 0).map((x) => x.getBoundingClientRect().width);
    const shown = (x) => x.getClientRects().length > 0;
    // A field, a segmented control or one of its buttons whose content is wider than its own box: a seg's buttons
    // shrink, so nowrap text in a half spills out of each button rather than out of the seg.
    const spill = [...sec.querySelectorAll(".field, .seg, .seg button")].filter((x) => shown(x) && x.scrollWidth > x.clientWidth + 1).map((x) => x.id || x.querySelector("[id]")?.id || x.className);
    // The right edge of each switch in a field (`.field`: a list row's switch is not one) drawn in this box, not in a nested one.
    const switches = [...sec.querySelectorAll(".field input[role=switch]")].filter((x) => shown(x) && x.closest(".cols") === sec).map((x) => x.getBoundingClientRect().right);
    return { left, width, ch60, kids, hints, spill, switches, rowGap: px("rowGap"), colGap: px("columnGap"), over: document.documentElement.scrollWidth - innerWidth };
  });

/** The rules for one screen at one width; `secs` from `measure`. */
function rules(at, w, secs, pairs = true) {
  check(secs.length > 0, `${at}: has .cols boxes`);
  check(secs.every((s) => s.over <= 0), `${at}: no sideways scroll`);
  check(secs.every((s) => s.kids.every((k) => k.bleed || (k.left >= s.left - 1 && k.right <= s.left + s.width + 1))), `${at}: every field stays inside its box`);
  // The one bleed reaches the screen edge and no further: it takes the gutter, not more.
  check(secs.every((s) => s.kids.every((k) => !k.bleed || (k.left >= -0.5 && k.right <= w + 0.5))), `${at}: the filter row bleeds to the screen edge only`);
  check(secs.every((s) => s.hints.every((x) => x <= s.ch60 + 1)), `${at}: help text at most 60ch wide`);
  const spill = secs.flatMap((s) => s.spill);
  check(spill.length === 0, `${at}: no field's content is wider than its box${spill.length ? ` (${spill.join(", ")})` : ""}`);
  // Switches stand in one line per column: each goes with its nearest column edge, and those of one column share
  // their right edge within 1 px (a phone insets them a little from the edge, all alike).
  const off = secs.flatMap((s) => {
    const col = (s.width - GAP) / 2;
    const edges = col >= HALF_MIN ? [s.left + col, s.left + s.width] : [s.left + s.width];
    return edges.flatMap((e) => {
      const mine = s.switches.filter((r) => edges.every((o) => Math.abs(r - e) <= Math.abs(r - o)));
      // One line per column, and that line at the column's edge: 0 to 6 px in (a phone insets every switch by 4).
      const apart = mine.length && Math.max(...mine) - Math.min(...mine) > 1;
      const away = mine.some((r) => e - r < -0.5 || e - r > 6);
      return apart || away ? [`${mine.map(Math.round).join(", ")} at ${Math.round(e)}`] : [];
    });
  });
  check(off.length === 0, `${at}: switches stand in one line at their column's right edge${off.length ? ` (${off.join("; ")})` : ""}`);
  check(secs.every((s) => s.rowGap === ROW_GAP && s.colGap === GAP), `${at}: rows ${ROW_GAP} px apart, columns ${GAP} px apart`);
  for (const s of secs) {
    const col = (s.width - GAP) / 2;
    const box = `a ${Math.round(s.width)} px box`;
    const halves = s.kids.filter((k) => k.half);
    if (col >= HALF_MIN) {
      check(halves.every((k) => near(k.width, col)), `${at}, ${box}: each .half is one of two ${Math.round(col)} px columns`);
      check(halves.every((k) => !k.solo || near(k.left, s.left)), `${at}, ${box}: an odd toggle keeps the left column`);
      if (halves.length > 1) check(halves.some((a) => halves.some((b) => near(a.top, b.top) && near(b.left - a.right, GAP))), `${at}, ${box}: two fields side by side, ${GAP} px apart`);
      check(s.kids.filter((k) => !k.half && !k.text && !k.bleed).every((k) => near(k.width, s.width)), `${at}, ${box}: every other field spans the row`);
    } else {
      check(s.kids.every((k) => k.bleed || (near(k.left, s.left) && (k.text || near(k.width, s.width)))), `${at}, ${box} (columns would be ${Math.round(col)} px): one column, every field full width`);
    }
  }
  if (w === 1440 && pairs) check(secs.some((s) => (s.width - GAP) / 2 >= HALF_MIN && s.kids.filter((k) => k.half).length > 1), `${at}: two columns somewhere (not two columns: the layout is missing)`);
}

async function screens(browser) {
  for (const [name, path, sel, open, pairs] of SCREENS) {
    for (const w of WIDTHS) {
      const page = await browser.newPage(view(w));
      const at = `${name} at ${w} px`;
      try {
        if (!(await ready(() => page.goto(base + path, WAIT).then(() => drawn(page, sel)), at))) continue;
        if (open) {
          if (!(await ready(() => page.click(open, WAIT).then(() => drawn(page, "form")), `${at}, its form`))) continue;
        }
        rules(at, w, await page.evaluate(measure), pairs);
      } finally {
        await page.close();
      }
    }
  }
}

/** The narrowest viewport from 1024 px at which the upload limit sits in one of two columns, or null. */
async function narrowestTwo(browser) {
  const page = await browser.newPage(view(1024));
  try {
    if (!(await ready(() => page.goto(base + "/admin/settings", WAIT).then(() => page.waitForSelector("#set-upload_daily_bytes", WAIT)), "General at 1024 px"))) return null;
    const paired = () =>
      page.evaluate(() => {
        const f = document.querySelector("#set-upload_daily_bytes");
        const half = f.closest(".half")?.getBoundingClientRect().width ?? 0;
        return half > 0 && half < f.closest(".cols").getBoundingClientRect().width / 2;
      });
    for (let w = 1024; w <= 1440; w++) {
      await page.setViewportSize({ width: w, height: 900 });
      if (await paired()) return w;
    }
    return null;
  } finally {
    await page.close();
  }
}

/** Whether the upload limit sits in one of two columns on General at `w` px. */
async function pairsAt(browser, w) {
  const page = await browser.newPage(view(w));
  try {
    const at = `General at ${w} px`;
    if (!(await ready(() => page.goto(base + "/admin/settings", WAIT).then(() => drawn(page, "#set-upload_daily_bytes")), at))) return;
    rules(at, w, await page.evaluate(measure));
    const paired = await page.evaluate(() => {
      const f = document.querySelector("#set-upload_daily_bytes");
      const half = f.closest(".half")?.getBoundingClientRect().width ?? 0;
      return half > 0 && half < f.closest(".cols").getBoundingClientRect().width / 2;
    });
    check(paired, `${at}: just above the switch, still two columns (fractional widths do not drop it to one)`);
  } finally {
    await page.close();
  }
}

/** Today's upload use, every answer (`?usage=` of the mock API; error shows Try again), in the longest languages at
 * the narrowest two columns and in one column at 1100 px: the line must fit the room it holds while loading, so
 * nothing below moves when it arrives. In a half the room is four lines and Try again is on a line of its own. */
async function usageHold(browser, w2) {
  // Odd widths just above the switch: layout units are fractional there.
  for (const w of [w2 + 1, w2 + 3]) await pairsAt(browser, w);
  for (const [w, lang] of [w2, 1100].flatMap((w) => ["vi", "es", "en"].map((l) => [w, l]))) {
    for (const answer of ["error", "off", "ok"]) {
      const ctx = await browser.newContext(view(w));
      await ctx.addCookies([{ name: "pb_lang", value: lang, url: base }]);
      const page = await ctx.newPage();
      const waiting = watchRequests(page);
      const at = `General at ${w} px, ${lang}, today's use "${answer}"`;
      try {
        const shown = answer === "error" ? "#set-upload-usage.act .linkbtn" : "#set-upload-usage:not(.act)";
        const loaded = () => page.waitForFunction(() => !/\u2026/.test(document.querySelector("#set-upload-usage").textContent), null, WAIT);
        if (!(await ready(() => page.goto(`${base}/admin/settings?usage=${answer}`, WAIT).then(() => page.waitForSelector(shown, WAIT)).then(loaded), at, waiting))) continue;
        const m = await page.evaluate(() => {
          const u = document.querySelector("#set-upload-usage");
          const cs = getComputedStyle(u);
          const text = u.querySelector("span")?.getBoundingClientRect();
          const btn = u.querySelector(".linkbtn")?.getBoundingClientRect();
          return { held: parseFloat(cs.minHeight), lh: parseFloat(cs.lineHeight), height: u.getBoundingClientRect().height, textBottom: text?.bottom, btnTop: btn?.top };
        });
        check(m.height <= m.held + 0.5, `${at}: fits the ${Math.round(m.held)} px it holds (${Math.round(m.height)} px)`);
        if (w === w2) check(near(m.held, 4 * m.lh), `${at}: in a half it holds four lines (${Math.round(m.held)} px, line ${m.lh} px)`);
        if (w === w2 && answer === "error") check(m.btnTop >= m.textBottom - 0.5, `${at}: Try again on a line of its own, under the text`);
      } finally {
        await ctx.close();
      }
    }
  }
}

/** The line under a field whose details sit behind its "?" stays one line, at the narrowest half and on a phone, in
 * the longest languages (docs/design.md, "Admin settings layout": one short line, the rest in the help). */
const SHORT = [
  ["/admin/settings", null, ["site_icon", "site_logo", "site_logo_dark", "site_image", "site_timezone", "upload_daily_bytes", "media_file_max_bytes", "cloudflare_plan", "anonymity"].map((k) => `#set-${k}-hint`)],
  ["/admin/settings/comments", null, ["#set-site_comments-hint"]],
  ["/admin/settings/redirects", ADD, ["#rd-from-hint"]],
];
async function shortHints(browser, w2) {
  for (const [w, lang] of [w2, 375].flatMap((w) => ["en", "vi", "es", "ja", "ko", "zh-hans", "zh-hant"].map((l) => [w, l]))) {
    const ctx = await browser.newContext(view(w));
    await ctx.addCookies([{ name: "pb_lang", value: lang, url: base }]);
    const page = await ctx.newPage();
    try {
      for (const [path, open, ids] of SHORT) {
        const at = `${path} at ${w} px, ${lang}`;
        if (!(await ready(() => page.goto(base + path, WAIT).then(() => (open ? page.click(open, WAIT) : null)).then(() => page.waitForSelector(ids[0], WAIT)), at))) continue;
        const lines = await page.evaluate((ids) => ids.map((id) => {
          const el = document.querySelector(id);
          if (!el) return [id, 0];
          const lh = parseFloat(getComputedStyle(el).lineHeight);
          return [id, Math.round(el.getBoundingClientRect().height / lh)];
        }), ids);
        for (const [id, n] of lines) check(n === 1, `${at}: ${id} is one line (${n})`);
      }
    } finally {
      await ctx.close();
    }
  }
}

/** Appearance's options in Spanish, the longest labels a theme ships: every rule, and segs wrap rather than clip. */
async function longLabels(browser) {
  for (const w of [375, 768, 1232]) {
    const ctx = await browser.newContext(view(w));
    await ctx.addCookies([{ name: "pb_lang", value: "es", url: base }]);
    const page = await ctx.newPage();
    const at = `Appearance options at ${w} px, es`;
    try {
      if (!(await ready(() => page.goto(base + "/admin/settings/appearance?tab=options", WAIT).then(() => drawn(page, "#app-excerpt_words")), at))) continue;
      rules(at, w, await page.evaluate(measure), true);
      // A theme may name a choice at length: a 60-character label, wider than a phone's track, wraps inside its key.
      const found = await page.evaluate(() => {
        const key = document.querySelector("#app-list_layout button:last-child");
        if (key) key.textContent = "Cuadr\u00edcula de tarjetas peque\u00f1as con portada, fecha y extracto";
        return key !== null;
      });
      check(found, `${at}: Spring's post list choice is there to take a 60-character label`);
      rules(`${at}, a 60-character label`, w, await page.evaluate(measure), true);
    } finally {
      await ctx.close();
    }
  }
}

const browser = await webkit.launch();
try {
  await screens(browser);
  await longLabels(browser);
  const w2 = await narrowestTwo(browser);
  check(w2 !== null, "General: the upload limit pairs at some width from 1024 px");
  if (w2 !== null) {
    await usageHold(browser, w2);
    await shortHints(browser, w2);
  }
} finally {
  await browser.close();
}
if (failures.length > 0) {
  console.error(`settings-layout: ${failures.length} failed`);
  process.exit(1);
}
console.log("settings-layout: all passed");
