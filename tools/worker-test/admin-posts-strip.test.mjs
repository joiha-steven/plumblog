// The posts list with drafts kept on this device (real Worker, system Chrome): the strip and the list
// appear together, so nothing already drawn in the main area is pushed down (layout shift 0), and the
// screen's frame shows at once: only the rows wait for the local read.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = randomBytes(32).toString("base64url");

const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(OWNER))}, 1, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-posts-strip"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  for (let i = 0; i < 8; i++) {
    const res = await fetch(`${w.url}/api/v1/posts`, {
      method: "POST",
      headers: { origin: at(), cookie: `${COOKIE}=${OWNER}`, "content-type": "application/json" },
      body: JSON.stringify({ lang: "en", slug: `strip-${i}`, title: `Strip post ${i}`, markdown: "Words." }),
    });
    assert.equal(res.status, 201, await res.clone().text());
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

const keepDrafts = (page) =>
  page.evaluate(
    () =>
      new Promise((resolve, reject) => {
        const req = indexedDB.open("plumblog-admin", 2);
        req.onupgradeneeded = () => {
          if (req.result.objectStoreNames.contains("drafts")) req.result.deleteObjectStore("drafts");
          req.result.createObjectStore("drafts");
        };
        req.onerror = () => reject(req.error);
        req.onsuccess = () => {
          const db = req.result;
          const tx = db.transaction("drafts", "readwrite");
          const put = (key, title, min) => tx.objectStore("drafts").put({ title, body: "Kept words.", base: null, rev: 1, savedAt: Date.now() - min * 60000 }, key);
          put("1:new-keptaaaaaaaa0001", "Kept one", 5);
          put("1:new-keptbbbbbbbb0002", "Kept two", 60);
          tx.oncomplete = () => (db.close(), resolve());
          tx.onerror = () => reject(tx.error);
        };
      }),
  );

for (const width of [768, 1440]) {
  test(`posts list with kept drafts at ${width}px: the strip and the list arrive together, layout shift 0`, async () => {
    const context = await browser.newContext({ viewport: { width, height: 900 }, locale: "en-US", timezoneId: "UTC" });
    await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
    await context.addInitScript(() => {
      window.__shifts = [];
      // Each shift with what moved, so a failure names the element instead of only a score.
      const what = (n) => (n?.nodeType === 1 ? `${n.tagName.toLowerCase()}.${[...n.classList].join(".")}` : n?.nodeName ?? "?");
      new PerformanceObserver((l) =>
        l.getEntries().forEach(
          (e) =>
            e.hadRecentInput ||
            window.__shifts.push({ value: e.value, moved: e.sources.map((x) => what(x.node)).join(" "), main: e.sources.some((x) => !!x.node?.closest?.("#main")) }),
        ),
      ).observe({ type: "layout-shift", buffered: true });
    });
    const page = await context.newPage();
    const problems = [];
    page.on("pageerror", (e) => problems.push(`page error: ${e}`));
    try {
      await page.goto(at("/admin/"), { waitUntil: "networkidle" });
      await keepDrafts(page);
      // The local read finishes only after the list's data has arrived (as a cold database can): the
      // order that used to push the list down. Held by events, not a delay, so a busy machine cannot
      // reorder it. When it is let go, the screen's frame (filters, loading rows) must already show.
      await context.addInitScript(() => {
        const listIn = new Promise((resolve) => {
          const fetch0 = window.fetch;
          window.fetch = (...a) => {
            const p = fetch0(...a);
            if (String(a[0]?.url ?? a[0]).includes("/api/v1/posts")) p.then(() => requestAnimationFrame(() => requestAnimationFrame(resolve)));
            return p;
          };
        });
        void listIn.then(() => {
          const frame = document.querySelector("#main .rows .row[aria-hidden=true]");
          window.__frameShown = !!frame && frame.checkVisibility();
        });
        const open = IDBFactory.prototype.open;
        IDBFactory.prototype.open = function (...a) {
          const req = open.apply(this, a);
          Object.defineProperty(req, "onsuccess", { set: (f) => req.addEventListener("success", (e) => void listIn.then(() => f.call(req, e))) });
          return req;
        };
      });
      // Every posts answer (the list's early request and the sidebar's count) lands only after the
      // filter row is drawn, as on a busy machine: the counts must not widen the buttons in place.
      await page.route(/\/api\/v1\/posts\?/, async (route) => {
        await page.waitForFunction(() => document.querySelector("#main .seg")).catch(() => {});
        await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))).catch(() => {});
        await route.continue();
      });
      await page.reload({ waitUntil: "networkidle" });
      await page.locator(".device .row").first().waitFor();
      await page.locator(".rows .row .row-title", { hasText: "Strip post" }).first().waitFor();
      await page.waitForTimeout(1500);
      assert.equal(await page.locator(".device .row").count(), 2);
      assert.equal(await page.evaluate(() => window.__frameShown), true, "the loading rows showed while the local read was still out");
      const shifts = await page.evaluate(() => window.__shifts);
      // Only the main area: this test is about the strip and the list. The sidebar's own shift (its
      // Trash item before counts arrive) is issue #240.
      const inMain = shifts.filter((x) => x.main);
      assert.equal(inMain.reduce((a, b) => a + b.value, 0), 0, `layout shifts in the main area ${JSON.stringify(inMain)}`);
      assert.deepEqual(problems, []);
    } finally {
      await context.close();
    }
  });
}

test("posts list whose counts fail: the filter row still shows, without numbers", async () => {
  const context = await browser.newContext({ viewport: { width: 768, height: 900 }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  try {
    await page.route(/\/api\/v1\/posts\?/, (route) => route.fulfill({ status: 500, contentType: "application/json", body: JSON.stringify({ error: { code: "internal", message: "boom" } }) }));
    page.on("console", () => {});
    await page.goto(at("/admin/"), { waitUntil: "networkidle" });
    await page.locator("#main .seg").waitFor();
    await page.waitForFunction(() => getComputedStyle(document.querySelector("#main .seg")).visibility === "visible", null, { timeout: 5000 });
    assert.deepEqual(await page.locator("#main .seg .n").allTextContents(), ["", "", "", "", ""]);
  } finally {
    await context.close();
  }
});
