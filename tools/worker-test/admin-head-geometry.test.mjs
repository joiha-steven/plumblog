// The page header's create button on a phone, a tablet and a desktop (real Worker, system Chrome): it keeps
// the header's top padding and its centre is level with the title's (the round + touched the top edge at 375).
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
    ('site_id', ${sq(JSON.stringify("site-head-geometry"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

const PAGES = ["/admin/", "/admin/settings/users", "/admin/settings/webhooks", "/admin/media"];
const INSET = 8; // the least space above a header control

for (const width of [375, 768, 1440]) {
  test(`header create button at ${width}px: ${INSET}px or more from the top, level with the title`, async () => {
    const context = await browser.newContext({ viewport: { width, height: 900 }, hasTouch: width < 768, locale: "en-US", timezoneId: "UTC" });
    await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
    const page = await context.newPage();
    for (const path of PAGES) {
      await page.goto(at(path));
      await page.locator("header.head .btn.primary").first().waitFor({ timeout: 15_000 });
      const g = await page.evaluate(() => {
        const mid = (r) => r.top + r.height / 2;
        const b = document.querySelector("header.head .btn.primary").getBoundingClientRect();
        return { top: b.top, off: Math.abs(mid(b) - mid(document.querySelector("header.head h1").getBoundingClientRect())) };
      });
      assert.ok(g.top >= INSET, `${path}: button ${g.top}px from the top, wants ${INSET}`);
      assert.ok(g.off <= 1, `${path}: button centre ${g.off}px off the title's`);
    }
    await context.close();
  });
}
