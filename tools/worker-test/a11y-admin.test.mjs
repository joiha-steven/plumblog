// Accessibility gate, admin side (issue #654): axe on the main admin screens, signed in as the owner
// with real content (posts, tags, a series, comments, media), light and dark, at a phone and a desktop
// width; plus the signed-out sign-in screen and the empty Posts and Comments screens of a bare site.
// Zero serious or critical violations; tools/a11y-allow.json holds exceptions (a11y-lib.mjs).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";
import { assertGate, gate, scan, targetGate } from "./a11y-lib.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const WIDTHS = [375, 1440];
const SCHEMES = ["light", "dark"];
const en = (() => {
  const out = {};
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const m = /^\[(.+)\]$/.exec(line);
    if (m) section = m[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) out[`${section}.${kv[1]}`] = kv[2];
  }
  return out;
})();
const tx = (key) => (assert.ok(en[key], `locale key ${key}`), en[key]);
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const OWNER = randomBytes(32).toString("base64url");
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");

// [name, path, selector that says the screen has drawn]. Settings sections as tools/settings-layout.mjs lists them.
const SCREENS = [
  ["posts", "/admin/", "a.row"],
  ["pages", "/admin/pages", ".side"],
  ["tags", "/admin/tags", ".side"],
  ["series", "/admin/series", ".side"],
  ["comments", "/admin/comments", ".cmt"],
  ["media", "/admin/media", ".media .tile"],
  ["stats", "/admin/stats", ".side"],
  ["settings-general", "/admin/settings", "#set-site_title"],
  ["settings-people", "/admin/settings/users", ".usr"],
  ["settings-redirects", "/admin/settings/redirects", ".rd-path"],
  ["settings-webhooks", "/admin/settings/webhooks", "#wh-h"],
  ["settings-import", "/admin/settings/import", ".settings-main .btn.primary"],
  ["settings-update", "/admin/settings/update", "#upd-h"],
  ["settings-log", "/admin/settings/log", ".log-item"],
  ["settings-appearance", "/admin/settings/appearance", "#th-p-installed .pk-list"],
  ["settings-appearance-options", "/admin/settings/appearance?tab=options", "#app-excerpt_words"],
  ["settings-plugins", "/admin/settings/plugins", ".pk-list"],
];

let full, bare, browser, g;
const at = (w, path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', 'p1$1000$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA', NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(createHash("sha256").update(OWNER).digest("hex"))}, 1, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-a11y-1"))}, ${T}),
    ('site_comments', 'true', ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

async function call(w, method, path, body, headers = {}) {
  const res = await fetch(`${w.url}/api/v1${path}`, {
    method,
    headers: { cookie: `${COOKIE}=${OWNER}`, origin: at(w), "content-type": "application/json", ...headers },
    body: body instanceof Buffer ? body : body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  assert.ok(res.status < 300, `${method} ${path}: ${res.status} ${text}`);
  return text ? JSON.parse(text) : null;
}

before(async () => {
  full = await startWorker({ seedSql: seedFor });
  bare = await startWorker({ seedSql: seedFor });
  const tag = await call(full, "POST", "/tags", { slug: "plums", name: "Plums" });
  const series = await call(full, "POST", "/series", { slug: "orchard", title: "The Orchard", description: "Growing plums." });
  const post = (title, slug, extra) => call(full, "POST", "/posts", { lang: "en", slug, title, markdown: `${title} is here.\n\nA second paragraph with **bold** and a [link](https://example.com).\n`, ...extra });
  const harbour = await post("Harbour", "harbour", { status: "published", tags: [tag.id], series_id: series.id, series_position: 1 });
  await post("Draft thoughts", "draft-thoughts", { status: "draft" });
  await call(full, "POST", "/media?" + new URLSearchParams({ name: "dot.png", mime: "image/png", width: 1, height: 1 }), PNG, { "content-type": "application/octet-stream" });
  full.exec(
    `UPDATE posts SET comments_enabled = 1 WHERE id = ${harbour.id};
     INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES
       (${harbour.id}, 'Mia', 'Lovely harbour.', '<p>Lovely harbour.</p>', 'pending', ${T - 3000}),
       (${harbour.id}, 'Ilse', 'Already approved.', '<p>Already approved.</p>', 'approved', ${T - 2000});
     INSERT INTO redirects (from_path, to_path, created_at) VALUES ('/old-harbour', '/harbour', ${T});
     UPDATE site SET content_version = content_version + 1;`,
  );
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
  g = gate("admin");
});
after(async () => {
  await browser?.close();
  await Promise.all([full?.stop(), bare?.stop()]);
});

/** One context per scheme; `signedIn` false is the sign-in screen. */
const context = async (w, scheme, signedIn) => {
  // bypassCSP: the admin forbids inline script, which is how axe is injected; the scan is not a CSP test.
  const c = await browser.newContext({ colorScheme: scheme, viewport: { width: 1440, height: 900 }, locale: "en-US", timezoneId: "UTC", bypassCSP: true });
  if (signedIn) await c.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  return c;
};

/** Loads `path` afresh at each width (the phone layout is chosen by script at render), waits for `ready`, scans. */
async function visit(page, w, name, path, ready, scheme) {
  for (const width of WIDTHS) {
    await page.setViewportSize({ width, height: 900 });
    const res = await page.goto(at(w, path));
    assert.equal(res.status(), 200, `${path} answered ${res.status()}`);
    await page.locator(ready).first().waitFor({ timeout: 15_000 });
    await page.waitForLoadState("networkidle");
    g.add(await scan(page, name, `${scheme} | ${width}`));
  }
}

for (const scheme of SCHEMES) {
  test(`admin screens with content, ${scheme}`, async () => {
    const c = await context(full, scheme, true);
    const page = await c.newPage();
    try {
      for (const [name, path, ready] of SCREENS) await visit(page, full, name, path, ready, scheme);
      // The editor on a real post, reached from the list as a writer reaches it, then loaded afresh at each width.
      await page.goto(at(full, "/admin/"));
      await page.locator("a.row").first().click();
      await page.locator(".cm-content").waitFor({ timeout: 15_000 });
      const editor = new URL(page.url()).pathname;
      await visit(page, full, "editor", editor, ".cm-content", scheme);
      // Its preview: the theme's page in a sandboxed frame; axe goes into that frame too (a11y-lib.mjs).
      await page.locator("button", { hasText: new RegExp(`^${tx("admin.editor.mode.preview")}$`) }).first().click();
      // The frame on show and none still loading, then its own document. Not the page's
      // "networkidle": with the preview's sandboxed frame it once never came (30 s, CI run 49338599925).
      await page.locator("iframe.pv-frame:not([data-wait])").waitFor({ timeout: 15_000 });
      await page.locator("iframe.pv-frame[data-wait]").waitFor({ state: "detached", timeout: 15_000 });
      const preview = await (await page.locator("iframe.pv-frame").elementHandle()).contentFrame();
      await preview.waitForFunction(() => document.readyState === "complete" && document.fonts.status === "loaded", null, { timeout: 15_000 });
      const shot = await scan(page, "editor-preview", `${scheme} | ${page.viewportSize().width}`);
      assert.ok(shot.frames > 0 && shot.checked > 0, "axe judged the preview frame");
      g.add(shot);
    } finally {
      await c.close();
    }
  });

  test(`sign-in and empty screens, ${scheme}`, async () => {
    const out = await context(full, scheme, false);
    const outPage = await out.newPage();
    const empty = await context(bare, scheme, true);
    const emptyPage = await empty.newPage();
    try {
      await visit(outPage, full, "sign-in", "/admin/", "form input", scheme);
      await visit(emptyPage, bare, "posts-empty", "/admin/", ".side", scheme);
      await visit(emptyPage, bare, "comments-empty", "/admin/comments", ".side", scheme);
    } finally {
      await out.close();
      await empty.close();
    }
  });
}

// Touch targets: every visible control at least 44 x 44 CSS px under `(pointer: coarse)` (a11y-lib.mjs).
const TOUCH_WIDTHS = [320, 375, 768];
test("touch targets: every admin control is at least 44px", async () => {
  const t = targetGate();
  const touch = async (w, signedIn) => {
    const c = await browser.newContext({ viewport: { width: 375, height: 800 }, hasTouch: true, isMobile: true, locale: "en-US", timezoneId: "UTC", bypassCSP: true });
    if (signedIn) await c.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
    return c;
  };
  const measure = async (page, w, name, path, ready) => {
    for (const width of TOUCH_WIDTHS) {
      await page.setViewportSize({ width, height: 800 });
      const res = await page.goto(at(w, path));
      assert.equal(res.status(), 200, `${path} answered ${res.status()}`);
      await page.locator(ready).first().waitFor({ timeout: 15_000 });
      await page.waitForLoadState("networkidle");
      await t.add(page, name, String(width));
    }
  };
  const c = await touch(full, true);
  const page = await c.newPage();
  const out = await touch(full, false);
  const empty = await touch(bare, true);
  try {
    for (const [name, path, ready] of SCREENS) await measure(page, full, name, path, ready);
    await page.goto(at(full, "/admin/"));
    await page.locator("a.row").first().click();
    await page.locator(".cm-content").waitFor({ timeout: 15_000 });
    await measure(page, full, "editor", new URL(page.url()).pathname, ".cm-content");
    await measure(await out.newPage(), full, "sign-in", "/admin/", "form input");
    await measure(await empty.newPage(), bare, "posts-empty", "/admin/", ".side");
  } finally {
    await Promise.all([c.close(), out.close(), empty.close()]);
  }
  assert.equal(t.pages(), TOUCH_WIDTHS.length * (SCREENS.length + 3), "every planned screen was measured");
  assert.deepEqual(t.failures(), [], "touch targets under 44px");
});

test("the gate: no serious or critical violation outside the allow file", () => {
  // Per scheme: SCREENS + editor + sign-in + two empty screens at each width, plus one preview scan.
  assertGate(g, assert, SCHEMES.length * (WIDTHS.length * (SCREENS.length + 4) + 1));
});
