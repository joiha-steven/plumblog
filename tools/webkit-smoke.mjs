// The admin in a real WebKit engine (what Safari runs), against a served admin with the mock API
// (scripts/admin-dev, or scripts/webkit-smoke which starts one):
//
//   node tools/webkit-smoke.mjs http://localhost:8790
//
// Why: the admin's own tests run in Node and Chromium, so a Safari-only failure (Safari rejected the
// time zone CST6CDT, #403) reached a person first. This catches page errors and layout that break
// only in WebKit, and the layout of a window that changes size while open, which is what the
// iPhone Duo does when it is opened or folded (docs/decisions/2026-12-06-mobile-and-foldables.md).
// One small set on purpose: it is a smoke test, not a second copy of the admin tests.
import { importSample } from "./import-sample.mjs";
import { devices, webkit } from "playwright-core";

const base = process.argv[2];
if (!base) {
  console.error("usage: node tools/webkit-smoke.mjs BASE_URL");
  process.exit(2);
}

const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failures.push(what);
};

const browser = await webkit.launch();
const context = await browser.newContext({ ...devices["iPhone 13"] });
const page = await context.newPage();
const errors = [];
page.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`));
// The service worker cannot register on every runner; that is not what this test is about.
page.on("console", (m) => m.type() === "error" && !/service ?worker/i.test(m.text()) && errors.push(`console: ${m.text()}`));

// What the network did, printed only when something fails: a console error such as "Importing a module
// script failed" names no file, so a failed run must say which request broke and how.
const net = [];
page.on("requestfailed", (r) => net.push(`failed ${r.url()} ${r.failure()?.errorText ?? ""}`));
page.on("response", (r) => r.status() >= 400 && net.push(`${r.status()} ${r.url()}`));

const rows = () => page.locator("a.row").count();
const state = () =>
  page.evaluate(() => ({
    over: document.documentElement.scrollWidth - innerWidth,
    nav: getComputedStyle(document.querySelector(".side")).position,
    w: innerWidth,
  }));

await page.goto(`${base}/admin/`);
await page.waitForSelector("a.row");
check((await rows()) >= 3, "posts list draws its rows");
const phone = await state();
check(phone.over <= 0, `no sideways scroll at ${phone.w} px`);
check(phone.nav === "fixed", "bottom navigation at phone width");

// The window changes size while open: phone, then a wide screen, then the phone again.
const sized = [];
for (const [w, h] of [[466, 700], [951, 669], [466, 700]]) {
  await page.setViewportSize({ width: w, height: h });
  await page.waitForTimeout(400);
  sized.push(await state());
}
check(sized.every((s) => s.over <= 0), "no sideways scroll at 466, 951 and back at 466");
check(sized[0].nav === "fixed" && sized[1].nav !== "fixed" && sized[2].nav === "fixed", "navigation follows the width live (bar, rail, bar)");
check((await rows()) >= 3, "the list survives the resize");
// The nav is a list of links: its `li` are `display: contents` under `list-style: none`, which WebKit can read as no
// list at all, so the roles are explicit (audit 2026-12-09). On the rail (951 px) every item is there and named.
await page.setViewportSize({ width: 951, height: 669 });
const items = page.locator("nav.side").getByRole("list").first().getByRole("listitem");
check((await items.count()) >= 7 && (await items.getByRole("link").count()) === (await items.count()), "the rail's nav is a list of named links");
await page.setViewportSize({ width: 466, height: 700 });

// An in-app open (no page load): the editor asks for the theme's type itself, so it is there too. The
// sheet is answered by the test (a different measure each time it is asked), standing for a theme switch
// between two opens: each open must show the sheet of its own time, not the first one. Its own context
// without the service worker: the admin's worker answers the sheet's request before a test's route can
// see it (found by running this with a real sheet: the route never fired).
const routed = await browser.newContext({ ...devices["iPhone 13"], serviceWorkers: "block" });
const rp = await routed.newPage();
rp.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`));
const seen = [];
rp.on("console", (m) => seen.push(`${m.type()}: ${m.text()}`));
rp.on("requestfailed", (r) => seen.push(`request failed: ${r.url()} ${r.failure()?.errorText}`));
// The editor of an in-app open. A flake here (CI runs 48803463164, 48833915629: no .cm-content in 30 s, passed on rerun)
// left only the timeout in the log, so a miss now says what the page showed and logged.
const editorOpen = async () => {
  try {
    await rp.waitForSelector(".cm-content", { timeout: 30000 });
  } catch (e) {
    const shown = await rp.locator("body").innerText().catch(() => "(unreadable)");
    throw new Error(`${e.message.split("\n")[0]}\n  page: ${rp.url()}\n  text: ${shown.slice(0, 300).replace(/\n/g, " / ")}\n  console and failed requests:\n    ${seen.slice(-15).join("\n    ")}`);
  }
};
let sheets = 0;
await rp.route("**/admin/editor-type.css*", (route) => {
  sheets++;
  return route.fulfill({ contentType: "text/css", body: `:root{--ty-measure:${40 + sheets}ch;}` });
});
const measure = () => rp.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--ty-measure").trim());
await rp.goto(`${base}/admin/`);
await rp.waitForSelector("a.row");
await rp.locator("a.row").first().click();
await editorOpen();
const first = await measure();
check(/^4\dch$/.test(first), `the editor opened from the list has the theme's type (${first})`);
await rp.goBack();
await rp.waitForSelector("a.row");
await rp.locator("a.row").first().click();
await editorOpen();
const second = await measure();
check(/^4\dch$/.test(second) && second !== first, `after a theme switch the next open shows the new type (${first} then ${second})`);
check((await rp.locator("link[data-editor-type]").count()) === 1, "one theme-type link in the page after two opens");
await routed.close();

await page.setViewportSize({ width: 390, height: 700 });
await page.goto(`${base}/admin/posts/1`);
await page.waitForSelector(".cm-content");
// Let the editor finish loading (its server-sync chunk is fetched after it draws) before leaving:
// a fetch cut off by the next navigation is a TypeError in the console that says nothing about the
// admin, and CI's slower runner hit it while the fast Mac did not.
await page.waitForFunction(() => !document.querySelector('.tools[aria-busy="true"]'));
await page.waitForLoadState("networkidle");
// The toast and popover chunk is asked for after the first paint, which can fall after the idle
// window above on a slow runner; leaving while it is in flight makes WebKit cancel it and the admin log
// "failed to load" (runs 48436614457, 48422563329, 48398819899). Wait until it has fully arrived.
await page.waitForFunction(() => performance.getEntriesByType("resource").some((e) => e.name.includes("/chunks/ui-extra") && e.responseEnd > 0), null, { timeout: 15000 });
const tools = await page.locator(".tools").first().boundingBox();
check(!!tools && tools.y >= 0 && tools.y + tools.height <= 700 + 1, "editor and its toolbar draw inside the screen");

// Settings builds a formatter for every time zone the Worker lists; Safari threw on CST6CDT and left the
// form on its skeleton for good (#403). The form must draw, and nothing may throw.
await page.goto(`${base}/admin/settings`);
const form = await page
  .waitForFunction(() => document.querySelectorAll("main input").length >= 3, null, { timeout: 15000 })
  .then(() => true, () => false);
check(form, "Settings draws its general form");

const zone = await page.evaluate(() => {
  try {
    new Intl.DateTimeFormat("en", { timeZone: "CST6CDT" });
    return "accepted";
  } catch (e) {
    return e.name;
  }
});
console.log(`info WebKit and the time zone CST6CDT: ${zone} (the admin must cope either way, #403)`);

// A page sheet loads with its screen (web/admin/src/sheet.ts, #587): the screen waits for it, so it is never drawn
// unstyled, and a sheet that cannot load shows the "could not load" state. Its own context without the service
// worker, so the test's routes see the request. The sheet is held back 1.2 s; every time Settings' layout
// appears in the page it must already be styled.
// Settings and Media, so the pattern holds beyond one screen.
for (const [route, sheet, sel, want] of [["settings", "settings", ".settings", "grid"], ["media", "media", ".media-layout", "grid"]]) {
  const sheetCtx = await browser.newContext({ ...devices["iPhone 13"], serviceWorkers: "block" });
  const sp = await sheetCtx.newPage();
  await sp.addInitScript((q) => {
    window.__styled = [];
    new MutationObserver((list) => {
      for (const m of list) for (const n of m.addedNodes) {
        const el = n instanceof Element ? (n.matches(q) ? n : n.querySelector(q)) : null;
        if (el) window.__styled.push(getComputedStyle(el).display);
      }
    }).observe(document, { childList: true, subtree: true });
  }, sel);
  await sp.route(`**/admin/css/${sheet}-*.css`, async (route) => {
    await new Promise((r) => setTimeout(r, 1200));
    await route.continue();
  });
  await sp.goto(`${base}/admin/${route}`);
  await sp.waitForSelector(sel, { timeout: 15000 });
  const styled = await sp.evaluate(() => window.__styled);
  check(styled.length > 0 && styled.every((d) => d === want), `${route} is never drawn before its sheet (display at insertion: ${styled.join(",")})`);
  await sheetCtx.close();
}

const brokenCtx = await browser.newContext({ ...devices["iPhone 13"], serviceWorkers: "block" });
const bp = await brokenCtx.newPage();
await bp.route("**/admin/css/settings-*.css", (route) => route.abort());
await bp.goto(`${base}/admin/settings`);
const broken = await bp
  .waitForSelector('.settings-box [role="alert"]', { timeout: 15000 })
  .then(() => true, () => false);
check(broken && (await bp.locator(".settings").count()) === 0, "a Settings sheet that cannot load shows the could-not-load state");
await brokenCtx.close();

// The WordPress import reads a file, keeps its place in IndexedDB and holds a lock: three things Safari does its own way.
await page.goto(`${base}/admin/settings/import`);
await page.waitForSelector(".settings-main .btn.primary");
await page.setInputFiles(".settings-main input[type=file]", importSample(3));
const planned = await page.waitForSelector(".imp-grp", { timeout: 30000 }).then(() => true, () => false);
check(planned, "the import reads a WordPress file and shows what would come");
if (planned) {
  const spare = await page.evaluate(() => document.documentElement.scrollHeight - innerHeight);
  check(spare <= 1, `a long preview scrolls inside the admin, not the page (${spare} px over)`);
  await page.locator(".settings-main .btn.primary").click();
  const done = await page.waitForSelector('.settings-main a.btn.primary[href="/admin/"]', { timeout: 60000 }).then(() => true, () => false);
  check(done, `the import runs to its end${done ? "" : `: ${(await page.locator(".settings-main").innerText()).slice(0, 300)}`}`);
}

if (errors.length) for (const n of net.slice(0, 12)) console.log(`net  ${n}`);
check(errors.length === 0, `no page errors${errors.length ? `: ${errors.slice(0, 3).join(" | ")}` : ""}`);
await browser.close();
if (failures.length) {
  console.error(`webkit-smoke: ${failures.length} failed`);
  process.exit(1);
}
console.log("webkit-smoke: ok");
