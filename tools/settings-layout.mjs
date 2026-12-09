// The Settings layout rules (docs/design.md, "Admin settings layout") in a real WebKit engine, against a
// served admin with the mock API (scripts/webkit-smoke runs it after the smoke test):
//
//   node tools/settings-layout.mjs http://localhost:8790
//
// Why: the rules are numbers (two columns from 1024 px, one below, help text at most 60ch), and the admin's
// own tests run in Node, which lays nothing out. Each screen named below must keep them.
import { webkit } from "playwright-core";

const base = process.argv[2];
if (!base) {
  console.error("usage: node tools/settings-layout.mjs BASE_URL");
  process.exit(2);
}

const ADD = "button.btn.primary[aria-expanded]";
/** Screen, path, what must be on it before it is measured, and a button that opens its form (or null). */
const SCREENS = [
  ["General", "/admin/settings", "#set-site_title", null],
  ["People", "/admin/settings/users", ".usr", ADD],
  ["Redirects", "/admin/settings/redirects", ".rd-path", ADD],
];
/** The column gap of a `.cols` box, --sp-24. */
const GAP = 24;

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failures.push(what);
};

/** Every `.cols` box on the page (a section, or a form panel in one): each child's box, whether it is `.half`, and its help text's widths. */
const measure = () =>
  [...document.querySelectorAll(".cols")].map((sec) => {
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
        return { half: k.classList.contains("half"), text: k.matches(".hint, .grp-help"), left: b.left, right: b.right, top: b.top, width: b.width };
      });
    const hints = [...sec.querySelectorAll(".hint, .grp-help")].filter((x) => x.getClientRects().length > 0).map((x) => x.getBoundingClientRect().width);
    return { left, width, ch60, kids, hints, over: document.documentElement.scrollWidth - innerWidth };
  });

const near = (a, b) => Math.abs(a - b) < 1.5;

const browser = await webkit.launch();
try {
  for (const [name, path, ready, open] of SCREENS) {
    for (const [w, h] of [
      [1440, 900],
      [375, 812],
    ]) {
      const page = await browser.newPage({ viewport: { width: w, height: h } });
      await page.goto(base + path);
      await page.waitForSelector(ready);
      if (open) {
        await page.click(open);
        await page.waitForSelector("form.cols");
      }
      const secs = await page.evaluate(measure);
      const at = `${name} at ${w} px`;
      check(secs.length > 0, `${at}: has .cols boxes`);
      check(secs.every((s) => s.over <= 0), `${at}: no sideways scroll`);
      check(secs.every((s) => s.kids.every((k) => k.left >= s.left - 1 && k.right <= s.left + s.width + 1)), `${at}: every field stays inside its section`);
      check(secs.every((s) => s.hints.every((x) => x <= s.ch60 + 1)), `${at}: help text at most 60ch wide`);
      if (w >= 1024) {
        const halves = secs.flatMap((s) => s.kids.filter((k) => k.half).map((k) => ({ ...k, col: (s.width - GAP) / 2 })));
        check(halves.every((k) => near(k.width, k.col)), `${at}: each .half field is one of two columns, ${GAP} px apart`);
        check(halves.some((a) => halves.some((b) => b !== a && near(a.top, b.top) && b.left > a.right)), `${at}: two fields side by side in a row`);
        check(secs.every((s) => s.kids.filter((k) => !k.half && !k.text).every((k) => near(k.width, s.width))), `${at}: every other field spans both columns`);
      } else {
        check(secs.every((s) => s.kids.every((k) => near(k.left, s.left) && (k.text || near(k.width, s.width)))), `${at}: one column, every field full width`);
      }
      await page.close();
    }
  }
} finally {
  await browser.close();
}
if (failures.length > 0) {
  console.error(`settings-layout: ${failures.length} failed`);
  process.exit(1);
}
console.log("settings-layout: all passed");
