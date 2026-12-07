// Files and videos in the media library screen (issue #286, real Worker, D1, R2, system Chrome):
// a PDF and an MP4 show as type tiles (no picture), the Pictures and Files filters split them, the
// details offer Download or a player, and the picker uploads a PDF.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { mkdirSync, readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = randomBytes(32).toString("base64url");
const PDF = Buffer.concat([Buffer.from("%PDF-1.7\n"), randomBytes(2000)]);
// A real one-second video (1.6 kB), so the browser draws its player the way a writer sees it.
const MP4 = readFileSync(new URL("./fixtures/clip.mp4", import.meta.url));
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");
// A folder: also save screenshots there (evidence); unset in CI.
const SHOTS = process.env.MEDIA_FILES_SHOTS;

const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(OWNER))}, 1, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-media-files"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

async function api(name, mime, bytes, extra = {}) {
  const q = new URLSearchParams({ name, mime, ...extra });
  const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: { cookie: `${COOKIE}=${OWNER}`, origin: at() }, body: bytes });
  const text = await res.text();
  assert.equal(res.status, 201, text);
  return JSON.parse(text);
}

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
  if (SHOTS) mkdirSync(SHOTS, { recursive: true });
  await api("Guide.pdf", "application/pdf", PDF);
  await api("clip.mp4", "video/mp4", MP4);
  await api("dot.png", "image/png", PNG, { width: 1, height: 1 });
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

async function open(width, { scheme = "light", lang = "en" } = {}) {
  const context = await browser.newContext({ viewport: { width, height: 900 }, locale: "en-US", timezoneId: "UTC", colorScheme: scheme });
  await context.addCookies([
    { name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" },
    { name: "pb_lang", value: lang, domain: "localhost", path: "/" },
  ]);
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  return { context, page, problems };
}

const names = (page) => page.locator(".media .tile .fname").allInnerTexts().then((l) => l.sort());

test("a PDF and a video are type tiles, and the filters split them from pictures", async () => {
  const { context, page, problems } = await open(1440);
  try {
    await page.goto(at("/admin/media"));
    await page.locator(".media .tile").first().waitFor();
    assert.equal((await names(page)).length, 3);
    // No picture for a file: a type label in the tile instead of an <img>.
    const pdf = page.locator(".tile", { hasText: "Guide" });
    assert.equal(await pdf.locator("img").count(), 0);
    assert.equal(await pdf.locator(".tile-file b").innerText(), "PDF");
    assert.equal(await page.locator(".tile", { hasText: "clip" }).locator(".tile-file b").innerText(), "MP4");

    await page.getByRole("button", { name: "Files", exact: true }).click();
    await page.locator(".media .tile", { hasText: "Guide" }).waitFor();
    assert.deepEqual((await names(page)).map((n) => n.replace(/\..*$/, "").toLowerCase()), ["clip", "guide"]);
    await page.getByRole("button", { name: "Pictures", exact: true }).click();
    await page.locator(".media .tile", { hasText: "dot" }).waitFor();
    assert.equal((await names(page)).length, 1);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a PDF's details offer Download, and a video's show a player that reads only its header", async () => {
  const { context, page, problems } = await open(1440);
  try {
    await page.goto(at("/admin/media?show=files"));
    await page.locator(".tile", { hasText: "Guide" }).click();
    const download = page.locator(".inspector a[download]");
    await download.waitFor();
    assert.match(await download.getAttribute("href"), /\/media\//);
    assert.equal(await page.locator(".inspector video").count(), 0);
    // The file really downloads, as an attachment.
    const res = await fetch(w.url + new URL(await download.getAttribute("href"), at("/")).pathname, { headers: { cookie: `${COOKIE}=${OWNER}` } });
    assert.equal(res.status, 200);
    assert.match(res.headers.get("content-disposition") ?? "", /^attachment;/);

    await page.locator(".tile", { hasText: "clip" }).click();
    const video = page.locator(".inspector video");
    await video.waitFor();
    assert.equal(await video.getAttribute("preload"), "metadata");
    assert.equal(await page.locator(".inspector video").getAttribute("controls"), "");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("the picker uploads a PDF: a file tile at the top and a row of kind file; a refused type is named", async () => {
  const { context, page, problems } = await open(1440);
  try {
    await page.goto(at("/admin/media"));
    await page.locator(".media .tile").first().waitFor();
    const input = page.locator(".up-add input[type=file]");
    const body = Buffer.concat([Buffer.from("%PDF-1.4\n"), randomBytes(500)]);
    await input.setInputFiles({ name: "Upload.pdf", mimeType: "application/pdf", buffer: body });
    await page.locator(".media .tile", { hasText: "Upload" }).waitFor();
    assert.equal(await page.locator(".tile", { hasText: "Upload" }).locator(".tile-file b").innerText(), "PDF");
    assert.deepEqual(w.query("SELECT kind, mime FROM media WHERE r2_key LIKE '%.pdf' ORDER BY id DESC LIMIT 1"), [{ kind: "file", mime: "application/pdf" }]);

    // A program is not a file type the library takes: refused before anything is sent.
    const before = w.query("SELECT COUNT(*) AS n FROM media")[0].n;
    await input.setInputFiles({ name: "run.exe", mimeType: "application/x-msdownload", buffer: Buffer.from("MZ....") });
    await page.locator(".tray-msg", { hasText: "is not a file type the library takes" }).waitFor();
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media")[0].n, before);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a 21 MiB PDF goes up in parts through the admin and shows in the library", async () => {
  const { context, page, problems } = await open(1440);
  try {
    await page.goto(at("/admin/media"));
    await page.locator(".media .tile").first().waitFor();
    const body = Buffer.concat([Buffer.from("%PDF-1.4\n"), randomBytes(21 * 1024 * 1024)]);
    const parts = [];
    page.on("request", (r) => r.method() === "PUT" && /\/media\/uploads\/\d+\/parts\/\d+$/.test(r.url()) && parts.push(r.url().split("/").pop()));
    await page.locator(".up-add input[type=file]").setInputFiles({ name: "Big.pdf", mimeType: "application/pdf", buffer: body });
    await page.locator(".media .tile", { hasText: "Big" }).waitFor({ timeout: 90_000 });
    assert.equal(await page.locator(".tile", { hasText: "Big" }).locator(".tile-file b").innerText(), "PDF");
    assert.deepEqual(parts, ["1", "2", "3"], "10 MiB, 10 MiB and the rest, one after the other");
    const row = w.query("SELECT kind, mime, bytes FROM media WHERE r2_key LIKE '%Big%' OR r2_key LIKE '%big%' ORDER BY id DESC LIMIT 1")[0];
    assert.deepEqual(row, { kind: "file", mime: "application/pdf", bytes: body.length });
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

if (SHOTS)
  test("screenshots", async () => {
    // Each shot is taken once "Used in" has loaded, never while it still says "Loading".
    const settled = (page) => page.waitForFunction(() => !/Loading/.test(document.querySelector(".inspector")?.innerText ?? "Loading"));
    for (const width of [375, 768, 1440])
      for (const scheme of ["light", "dark"]) {
        const { context, page } = await open(width, { scheme });
        try {
          await page.goto(at("/admin/media"));
          await page.locator(".media .tile").first().waitFor();
          await page.waitForTimeout(400);
          await page.screenshot({ path: `${SHOTS}/library-${width}-${scheme}.png` });
          for (const [kind, name, ready] of [["pdf", "Guide", ".inspector a[download]"], ["video", "clip", ".inspector video"]]) {
            // At 768 px and below the details cover the grid, so each opens from a fresh load.
            await page.goto(at("/admin/media"));
            await page.locator(".tile", { hasText: name }).click();
            await page.locator(ready).waitFor();
            await settled(page);
            // The player draws a spinner until it has read the header; shoot it ready, as a writer sees it after a moment.
            if (kind === "video") await page.waitForFunction(() => document.querySelector(".inspector video")?.readyState >= 3);
            if (kind === "video") await page.waitForTimeout(1500);
            await page.waitForTimeout(300);
            await page.screenshot({ path: `${SHOTS}/details-${kind}-${width}-${scheme}.png` });
          }
        } finally {
          await context.close();
        }
      }
  });
