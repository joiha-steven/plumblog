// The admin draws the PNG icons of an owner's `site_icon` (web/admin/src/settings-icons.ts) in the system Chrome
// against the real Worker: saving an icon uploads every stale size, the reader then links and
// serves them; without one the plum mark ships with the deploy and nothing is drawn.
// The upload API's refusals are in icon-png.test.mjs.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const S = { owner: randomBytes(32).toString("base64url") };

const en = (() => {
  const out = {};
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) out[`${section}.${kv[1]}`] = kv[2].replaceAll('\\"', '"');
  }
  return out;
})();
const tx = (key) => {
  assert.ok(en[key], `locale key ${key}`);
  return en[key];
};

const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(S.owner))}, 1, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-icons-1"))}, ${T}),
    ('site_title', ${sq(JSON.stringify("Plum Notes"))}, ${T}),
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

async function status() {
  const res = await fetch(`${w.url}/api/v1/site/icons`, { headers: { cookie: `${COOKIE}=${S.owner}` } });
  assert.equal(res.status, 200);
  return res.json();
}

/** The status once every size is current (under a hash other than `old` when given), or a failure after 15 s. */
async function fresh(old) {
  const until = Date.now() + 15_000;
  let s;
  while (Date.now() < until) {
    s = await status();
    if ((old === undefined || s.hash !== old) && s.sizes.every((x) => x.fresh)) return s;
    await new Promise((r) => setTimeout(r, 100));
  }
  assert.fail(`icons not uploaded: ${JSON.stringify(s)}\n${w.log().slice(-2000)}`);
}

/**
 * Click Save and wait until the Worker has answered the settings write. The "Saved" toast of an
 * earlier save lives 2.6 s, so on a slow machine it is still up and proves nothing about this one.
 */
async function saveAndWait(page, save, writes = 1) {
  const answered = [];
  const on = (r) => /\/api\/v1\/settings\//.test(r.url()) && r.request().method() !== "GET" && answered.push(r.status());
  page.on("response", on);
  await save.click();
  const until = Date.now() + 15_000;
  while (answered.length < writes && Date.now() < until) await new Promise((r) => setTimeout(r, 50));
  page.off("response", on);
  assert.equal(answered.length, writes, `settings writes answered: ${answered}`);
  assert.ok(answered.every((c) => c < 300), `settings writes: ${answered}`);
  await page.locator(".toast").getByText(tx("admin.settings.saved")).waitFor();
}

/** Width and height from a PNG's IHDR. */
function pngSize(buf) {
  assert.equal(buf.subarray(0, 8).toString("latin1"), "\x89PNG\r\n\x1a\n");
  assert.equal(buf.subarray(12, 16).toString("latin1"), "IHDR");
  return [buf.readUInt32BE(16), buf.readUInt32BE(20)];
}

async function touchIcon() {
  const res = await fetch(`${w.url}/apple-touch-icon.png`);
  assert.equal(res.status, 200);
  assert.equal(res.headers.get("content-type"), "image/png");
  return Buffer.from(await res.arrayBuffer());
}

const PLUM_180 = readFileSync(new URL("../../web/icons/site-180.png", import.meta.url));

test("without a site icon Settings draws nothing: the plum mark is already there", async () => {
  assert.ok((await status()).sizes.every((x) => x.fresh));
  assert.deepEqual(await touchIcon(), PLUM_180);

  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: S.owner, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  await context.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (e) => console.error(`CSPVIOLATION ${e.violatedDirective} ${e.blockedURI}`));
  });
  const page = await context.newPage();
  const problems = [];
  const uploads = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => {
    if (m.type() === "error") problems.push(`console: ${m.text()} ${m.location().url}`);
  });
  page.on("request", (r) => r.method() === "PUT" && r.url().includes("/api/v1/site/icons") && uploads.push(r.url()));
  const asked = page.waitForResponse((r) => r.url().endsWith("/api/v1/site/icons"));
  await page.goto(at("/admin/settings"));
  await page.locator("#set-site_title").waitFor();
  await asked;
  await page.locator("#set-site_title").fill("Zebra Notes");
  const again = page.waitForResponse((r) => r.url().endsWith("/api/v1/site/icons"));
  await page.getByRole("button", { name: tx("admin.settings.save") }).click();
  await page.locator(".toast").getByText(tx("admin.settings.saved")).waitFor(); // the Save row is gone with the last edit
  await again;
  // The Save row goes with the last edit (round 2): the confirmation is a toast.
  assert.equal((await page.locator(".toast").textContent()).trim(), tx("admin.settings.saved"));
  assert.deepEqual(uploads, []);
  assert.deepEqual(problems, []);
  await context.close();
});

// A 1x1 PNG.
const ONE_PIXEL_PNG = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

test("a site icon on another website: Settings says why, logs, and uploads nothing", async () => {
  const OFF = "https://icons.example/plum.png";
  const put = await fetch(`${w.url}/api/v1/settings/site_icon`, {
    method: "PUT",
    headers: { cookie: `${COOKIE}=${S.owner}`, origin: at(), "content-type": "application/json" },
    body: JSON.stringify({ value: OFF }),
  });
  assert.equal(put.status, 204, await put.text());
  const stale = await status();
  assert.ok(stale.sizes.every((x) => !x.fresh));
  assert.equal((await fetch(`${w.url}/apple-touch-icon.png`)).status, 404);

  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: S.owner, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  // The other website answers with a real image but no CORS header, as most hosts do.
  await context.route(OFF, (route) => route.fulfill({ status: 200, contentType: "image/png", body: Buffer.from(ONE_PIXEL_PNG, "base64") }).catch(() => route.abort()));
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(`page error: ${e}`));
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  await page.goto(at("/admin/settings"));
  // Nothing is edited, so there is no Save row (round 2): the icon field, the cause, says it.
  const err = page.locator("#set-site_icon-err");
  await err.filter({ hasText: tx("admin.settings.icons_cross_origin") }).waitFor();
  assert.equal((await err.textContent()).trim(), tx("admin.settings.icons_cross_origin"));
  assert.ok(errors.some((e) => e.startsWith("icons: drawing size=") && e.includes(OFF)), errors.join("\n"));
  assert.ok(!errors.some((e) => e.startsWith("page error")), errors.join("\n"));
  assert.ok((await status()).sizes.every((x) => !x.fresh), "nothing uploaded");
  await context.close();

  const del = await fetch(`${w.url}/api/v1/settings/site_icon`, { method: "DELETE", headers: { cookie: `${COOKIE}=${S.owner}`, origin: at() } });
  assert.equal(del.status, 204);
});

test("Settings sets the site icon and social image from Media, redraws the PNG icons, and clearing goes back", async () => {
  const headers = { cookie: `${COOKIE}=${S.owner}`, origin: at() };
  const q = new URLSearchParams({ name: "plum.png", mime: "image/png", width: "1", height: "1", alt: "A plum" });
  const up = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers, body: Buffer.from(ONE_PIXEL_PNG, "base64") });
  assert.equal(up.status, 201, await up.clone().text());
  const src = (await up.json()).src;
  assert.match(src, /^\/media\/\d+\/plum\.png$/);
  const re = (s) => s.replace(/[/.]/g, "\\$&");
  const stored = async () => (await (await fetch(`${w.url}/api/v1/settings`, { headers })).json()).settings;
  const home = async () => (await fetch(`${w.url}/`)).text();

  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: S.owner, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));
  await page.goto(at("/admin/settings"));
  await page.locator("#set-site_icon").waitFor();
  const start = await fresh();
  assert.match(await home(), /<link rel="icon" href="\/icon\.svg">/);

  const save = page.getByRole("button", { name: tx("admin.settings.save") });
  const choose = page.getByRole("button", { name: tx("admin.settings.choose") });
  // Pick the uploaded picture for the icon.
  await choose.nth(0).click();
  await page.locator(`.libpop .covers button[aria-label="A plum"]`).click();
  assert.equal(await page.locator("#set-site_icon").inputValue(), src);
  await saveAndWait(page, save);
  const icon = await fresh(start.hash);
  assert.ok(icon.sizes.every((x) => x.src.includes(src)), JSON.stringify(icon.sizes));
  assert.match(await home(), new RegExp(`<link rel="icon" href="${re(src)}">`));
  const owners = await touchIcon();
  assert.deepEqual(pngSize(owners), [180, 180]);
  assert.ok(!owners.equals(PLUM_180), "the owner's icon, not the plum mark");
  const manifest = await (await fetch(`${w.url}/manifest.webmanifest`)).json();
  assert.deepEqual(manifest.icons.filter((i) => i.type === "image/png").map((i) => i.sizes), ["192x192", "512x512"]);
  assert.equal((await stored()).site_icon, src);

  // The social image: typed, previewed at 1.91:1, saved.
  await page.locator("#set-site_image").fill(src);
  await page.locator("#set-site_image").blur();
  await page.locator(".img-card img").waitFor();
  const box = await page.locator(".img-card").boundingBox();
  assert.ok(Math.abs(box.width / box.height - 1.91) < 0.02, `card ratio ${box.width / box.height}`);
  // A slow Worker (a loaded CI machine): the icon's "Saved" toast (2.6 s) is still up, so it proves nothing about this save.
  await page.route("**/api/v1/settings/site_image", async (route) => {
    await new Promise((r) => setTimeout(r, 1200));
    await route.continue();
  });
  await saveAndWait(page, save);
  assert.match(await home(), new RegExp(`og:image" content="${re(at(src))}"`));

  // A bad address: named on the field, nothing saved.
  await page.locator("#set-site_icon").fill("http://x.test/i.png");
  await page.locator("#set-site_icon").blur();
  await page.getByText(tx("admin.settings.err_image")).waitFor();
  assert.equal(await page.locator("#set-site_icon").getAttribute("aria-invalid"), "true");
  await save.click();
  assert.equal((await stored()).site_icon, src, "the bad address was not sent");
  assert.match(await home(), new RegExp(`<link rel="icon" href="${re(src)}">`));

  // Clearing both goes back to the plum mark and no social image.
  await page.locator("#set-site_icon").fill("");
  await page.locator("#set-site_image").fill("");
  await saveAndWait(page, save, 2);
  await fresh(icon.hash);
  assert.deepEqual(await touchIcon(), PLUM_180);
  const after = await stored();
  assert.equal(after.site_icon, undefined);
  assert.equal(after.site_image, undefined);
  const html = await home();
  assert.match(html, /<link rel="icon" href="\/icon\.svg">/);
  assert.doesNotMatch(html, /og:image/);
  assert.deepEqual(problems, []);
  await context.close();
});
