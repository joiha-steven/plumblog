// The row menu (three dots) on the admin Tags screen, driven with the real keyboard in the system
// Chrome: Enter and Space open it into the first item, Tab walks the items, Escape closes it and
// puts focus back on the button. happy-dom has no default key actions, so this cannot be faked there.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const owner = randomBytes(32).toString("base64url");

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
const call = async (path, body) => {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method: "POST",
    headers: { origin: at(), cookie: `${COOKIE}=${owner}`, "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const made = await res.json();
  assert.equal(res.status, 201, JSON.stringify(made));
  return made;
};

before(async () => {
  w = await startWorker({
    seedSql: (url) => `
      INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(createHash("sha256").update(owner).digest("hex"))}, 1, ${T}, ${T + 29 * DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES
        ('site_id', ${sq(JSON.stringify("site-rowmenu-1"))}, ${T}),
        ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`,
  });
  for (const slug of ["alpha", "beta"]) {
    const tag = await call("/tags", { slug, name: slug });
    await call("/posts", { lang: "en", slug: `p-${slug}`, title: `Post ${slug}`, markdown: "Words.", status: "published", published_at: T - DAY, tags: [tag.id] });
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

test("row menu: Enter and Space open into the first item, Tab walks the items, Escape returns focus to the button", async () => {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
  await context.addCookies([{ name: COOKIE, value: owner, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  try {
    await page.goto(at("/admin/tags"));
    await page.locator(".row-act").nth(1).waitFor();
    const button = page.locator(".row-act").first().locator("button.ib");
    const menu = page.locator(".pop[role=dialog]");
    const items = menu.locator(".menu-item");
    const onButton = () => button.evaluate((b) => b === document.activeElement);
    const onItem = (i) => items.nth(i).evaluate((b) => b === document.activeElement);

    await button.focus(); // only the starting place; every step after is a real key
    assert.ok(await onButton(), "focus starts on the first row's button");

    await page.keyboard.press("Enter");
    await menu.waitFor();
    assert.equal(await button.getAttribute("aria-expanded"), "true");
    assert.ok((await items.count()) >= 2, "the menu has at least two items");
    assert.ok(await onItem(0), "Enter: focus lands on the first item");

    await page.keyboard.press("Tab");
    assert.ok(await onItem(1), "Tab moves to the second item");
    await page.keyboard.press("Shift+Tab");
    assert.ok(await onItem(0), "Shift+Tab moves back");

    await page.keyboard.press("Escape");
    await menu.waitFor({ state: "detached" });
    assert.equal(await button.getAttribute("aria-expanded"), "false");
    assert.ok(await onButton(), "Escape: focus is back on the button");

    await page.keyboard.press("Space");
    await menu.waitFor();
    assert.ok(await onItem(0), "Space: focus lands on the first item");
    await page.keyboard.press("Tab");
    assert.ok(await onItem(1), "Tab moves to the second item after Space too");
    await page.keyboard.press("Escape");
    await menu.waitFor({ state: "detached" });
    assert.ok(await onButton(), "Escape after Space: focus is back on the button");
  } finally {
    await context.close();
  }
});
