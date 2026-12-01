// The admin sidebar when its counts and top tags land after the first paint (real Worker, system
// Chrome): nothing in nav.side moves, whatever the counts are (issue #240).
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
    ('site_id', ${sq(JSON.stringify("site-sidebar-cls"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  // Posts, none trashed: the counts that used to remove the Trash item.
  for (let i = 0; i < 3; i++) {
    const res = await fetch(`${w.url}/api/v1/posts`, {
      method: "POST",
      headers: { origin: at(), cookie: `${COOKIE}=${OWNER}`, "content-type": "application/json" },
      body: JSON.stringify({ lang: "en", slug: `side-${i}`, title: `Side post ${i}`, markdown: "Words." }),
    });
    assert.equal(res.status, 201, await res.clone().text());
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

for (const width of [768, 1440]) {
  for (const path of ["/admin/", "/admin/settings/plugins"]) {
    test(`sidebar at ${width}px on ${path}: counts and tags landing late move nothing, layout shift 0`, async () => {
      const context = await browser.newContext({ viewport: { width, height: 900 }, locale: "en-US", timezoneId: "UTC" });
      await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
      await context.addInitScript(() => {
        window.__shifts = [];
        const what = (n) => (n?.nodeType === 1 ? `${n.tagName.toLowerCase()}.${[...n.classList].join(".")}` : (n?.nodeName ?? "?"));
        new PerformanceObserver((l) =>
          l.getEntries().forEach(
            (e) =>
              e.hadRecentInput ||
              window.__shifts.push({ value: e.value, moved: e.sources.map((x) => what(x.node)).join(" "), side: e.sources.some((x) => !!x.node?.closest?.("nav.side")) }),
          ),
        ).observe({ type: "layout-shift", buffered: true });
      });
      const page = await context.newPage();
      const problems = [];
      page.on("pageerror", (e) => problems.push(`page error: ${e}`));
      try {
        // Counts (the list's and the sidebar's request) and top tags land well after the first paint.
        let late = 0;
        const slow = async (route) => {
          late++;
          await new Promise((r) => setTimeout(r, 800));
          await route.continue().catch(() => {});
        };
        await page.route(/\/api\/v1\/posts\?/, slow);
        await page.route(/\/api\/v1\/tags\/top/, slow);
        await page.goto(at(path), { waitUntil: "networkidle" });
        await page.locator("nav.side").waitFor();
        await page.waitForTimeout(1200);
        const shifts = await page.evaluate(() => window.__shifts);
        const side = shifts.filter((x) => x.side);
        // The rail (under 1100 px) asks for counts only where a screen shows them: the posts list.
        if (width >= 1100 || path === "/admin/") assert.ok(late > 0, "the counts request was held");
        assert.equal(side.reduce((a, b) => a + b.value, 0), 0, `layout shifts inside nav.side ${JSON.stringify(side)}`);
        assert.equal(shifts.reduce((a, b) => a + b.value, 0), 0, `layout shifts ${JSON.stringify(shifts)}`);
        if (width >= 1100) assert.equal(await page.locator("nav.side a.sub").count(), 4, "all four status sub-items");
        assert.deepEqual(problems, []);
      } finally {
        await context.close();
      }
    });
  }
}
