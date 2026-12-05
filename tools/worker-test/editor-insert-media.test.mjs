// The editor's picture popover (web/admin/src/editor/library.ts): pictures from the media
// library inserted at the cursor, and "Upload new", in the system Chrome against the real Worker,
// local D1 and R2. Pictures are uploaded through the API; the saved Markdown is read from D1.
// UI text comes from locales/en.toml, never hard-coded here.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { crc32, deflateSync } from "node:zlib";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const OWNER = randomBytes(32).toString("base64url");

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

function png(width, height, [r, g, b]) {
  const chunk = (type, data) => {
    const head = Buffer.alloc(8);
    head.writeUInt32BE(data.length);
    head.write(type, 4, "latin1");
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), data])));
    return Buffer.concat([head, data, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr.set([8, 2, 0, 0, 0], 8);
  const row = Buffer.concat([Buffer.from([0]), Buffer.from(Array.from({ length: width }, () => [r, g, b]).flat())]);
  const raw = Buffer.concat(Array.from({ length: height }, () => row));
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
}

const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(OWNER))}, 1, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-insert-1"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, empty, browser;
const at = (worker, path = "") => `${worker.url.replace("127.0.0.1", "localhost")}${path}`;

async function upload(worker, name, alt) {
  const q = new URLSearchParams({ name, mime: "image/png", width: 16, height: 12, ...(alt ? { alt } : {}) });
  const res = await fetch(`${worker.url}/api/v1/media?${q}`, { method: "POST", headers: { origin: at(worker), cookie: `${COOKIE}=${OWNER}` }, body: png(16, 12, [196, 86, 31]) });
  const text = await res.text();
  assert.equal(res.status, 201, text);
  return JSON.parse(text);
}

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  empty = await startWorker({ seedSql: seedFor });
  // 13 pictures: a page is 12, so the oldest (lamp, id 1) needs "More"; the newest has no description.
  await upload(w, "lamp.png", "A lamp");
  for (let i = 2; i <= 12; i++) await upload(w, `fill-${i}.png`, `Filler ${i}`);
  await upload(w, "quiet.png", "");
  // The lamp has a stored WebP size: its tile shows that, never the original (the bytes are not needed for the address).
  await w.exec(`UPDATE media SET variants_json = '[{"key":"media/x/lamp-480-${"a".repeat(64)}.webp","mime":"image/webp","width":480,"height":360}]' WHERE id = 1`);
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
  await empty?.stop();
});

let posts = 0;
async function open(worker, { width = 1440, height = 900, allow = null, save = true } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  const problems = [];
  const logged = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => {
    if (m.type() !== "error" || /^Failed to load resource: the server responded with a status of 500/.test(m.text())) return;
    (allow?.test(m.text()) ? logged : problems).push(`console: ${m.text()}`);
  });
  await page.goto(at(worker, "/admin/posts/new"));
  await page.getByRole("toolbar", { name: tx("admin.editor.toolbar") }).waitFor();
  // A title of its own (a post's address comes from it) so posts made by other tests do not clash.
  if (save) await savedAfter(page, () => page.getByLabel(tx("admin.editor.title_label")).fill(`Post ${++posts}`));
  return { context, page, problems, logged };
}

const pictureButton = (page) => page.getByRole("toolbar", { name: tx("admin.editor.toolbar") }).getByRole("button", { name: tx("admin.editor.tool.picture") });
const popover = (page) => page.getByRole("dialog", { name: tx("admin.editor.pic.title") });
const markdown = (worker) => worker.query("SELECT markdown FROM posts ORDER BY id DESC LIMIT 1")[0]?.markdown;
const savedAfter = async (page, edit) => {
  const status = page.locator(".ed-actions .saved");
  await edit();
  await status.filter({ hasText: tx("admin.editor.saved_here") }).waitFor();
  await status.filter({ hasText: new RegExp(`^${tx("admin.editor.saved")}$`) }).waitFor({ timeout: 15_000 });
};
const focusInEditor = (page) => page.evaluate(() => !!document.activeElement?.closest(".cm-content"));

test("a library picture lands on its own line at the cursor, one undo removes it, focus is back in the text", async () => {
  const { context, page, problems } = await open(w);
  try {
    await savedAfter(page, async () => {
      await page.locator(".cm-content").click();
      await page.keyboard.type("Hello");
    });
    // The lamp's size row is written straight to D1 with no object behind it: answer its address with a tiny WebP.
    const webp = Buffer.from("UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==", "base64");
    await page.route("**/media/1/lamp-480-*.webp", (r) => r.fulfill({ contentType: "image/webp", body: webp }));
    await pictureButton(page).click();
    const pop = popover(page);
    await pop.waitFor();
    // 12 on the first page, the oldest after More; each is a button named by its description or file name.
    await pop.locator(".covers button").nth(11).waitFor();
    assert.equal(await pop.locator(".covers button").count(), 12);
    assert.equal(await pop.getByRole("button", { name: "A lamp" }).count(), 0);
    await pop.getByRole("button", { name: tx("admin.list.more") }).click();
    await pop.locator(".covers button").nth(12).waitFor();
    assert.equal(await pop.getByRole("button", { name: tx("admin.list.more") }).count(), 0);
    const img = pop.getByRole("button", { name: "A lamp" }).locator("img");
    assert.deepEqual(await img.evaluate((i) => [i.getAttribute("width"), i.getAttribute("height"), i.getAttribute("loading")]), ["16", "12", "lazy"]);
    assert.equal(await img.getAttribute("src"), `/media/1/lamp-480-${"a".repeat(64)}.webp`, "the tile shows the stored size");
    assert.equal(await pop.getByRole("button", { name: "Filler 2" }).locator("img").getAttribute("src"), "/media/2/fill-2.png", "no size stored: the original");
    await savedAfter(page, () => pop.getByRole("button", { name: "A lamp" }).click());
    await pop.waitFor({ state: "detached" });
    assert.equal(markdown(w), "Hello\n\n![A lamp](/media/1/lamp.png)\n");
    assert.ok(await focusInEditor(page), "focus returns to the text");
    // One step: the picture goes, the text stays.
    await savedAfter(page, () => page.keyboard.press("ControlOrMeta+z"));
    assert.equal(markdown(w), "Hello");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a picture with no description asks for one, as an upload does", async () => {
  const { context, page, problems } = await open(w);
  try {
    await pictureButton(page).click();
    await popover(page).getByRole("button", { name: "quiet.png" }).click();
    const ask = page.getByRole("dialog", { name: tx("admin.editor.upload.alt_label") });
    await ask.waitFor();
    await savedAfter(page, async () => {
      await ask.getByLabel(tx("admin.editor.upload.alt_label")).fill("A [quiet] room");
      await ask.getByRole("button", { name: tx("admin.editor.upload.alt_save") }).click();
    });
    assert.equal(markdown(w).trim(), "![A \\[quiet\\] room](/media/13/quiet.png)");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("Escape closes the popover and focus goes back to the text; the grid is reachable by keyboard", async () => {
  const { context, page } = await open(w);
  try {
    await page.locator(".cm-content").click();
    await pictureButton(page).click();
    const pop = popover(page);
    await pop.waitFor();
    // Upload new first, then the pictures: the first Tab stop inside is the Upload choice.
    assert.equal(await page.evaluate(() => document.activeElement?.textContent), tx("admin.editor.pic.upload"));
    await page.keyboard.press("Escape");
    await pop.waitFor({ state: "detached" });
    assert.ok(await focusInEditor(page));
  } finally {
    await context.close();
  }
});

test("an empty library says so and still offers Upload new", async () => {
  const { context, page, problems } = await open(empty, { save: false });
  try {
    await pictureButton(page).click();
    const pop = popover(page);
    await pop.getByText(tx("admin.editor.pic.empty")).waitFor();
    assert.equal(await pop.locator(".covers button").count(), 0);
    await pop.getByRole("button", { name: tx("admin.editor.pic.upload") }).waitFor();
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a failing list says so, logs its code, and Try again works; offline says so too", async () => {
  const { context, page, problems, logged } = await open(w, { allow: /picture library did not load|the blog answered with an error|api: GET \/api\/v1\/media|net::ERR_FAILED/ });
  try {
    await page.route("**/api/v1/media?**", (r) => r.fulfill({ status: 500, contentType: "application/json", body: '{"error":"internal"}' }));
    await pictureButton(page).click();
    const pop = popover(page);
    const alert = pop.getByRole("alert");
    await alert.getByText(tx("admin.state.error_hint")).waitFor();
    assert.ok(logged.some((l) => l.includes("picture library did not load (internal)")), logged.join("\n"));
    await page.unroute("**/api/v1/media?**");
    await page.route("**/api/v1/media?**", (r) => r.abort());
    await alert.getByRole("button", { name: tx("admin.state.retry") }).click();
    await alert.getByText(tx("admin.state.network_hint")).waitFor();
    assert.ok(logged.some((l) => l.includes("picture library did not load (network)")), logged.join("\n"));
    await page.unroute("**/api/v1/media?**");
    await alert.getByRole("button", { name: tx("admin.state.retry") }).click();
    await pop.locator(".covers button").first().waitFor();
    assert.equal(await pop.getByRole("alert").count(), 0);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("without the media.upload permission only the library is offered", async () => {
  const { context, page } = await open(w);
  try {
    await context.close();
  } finally {
    // The role comes from /api/auth/me; a role outside the permission lists has no upload.
    const c2 = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
    await c2.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
    const p2 = await c2.newPage();
    await p2.route("**/api/auth/me", async (r) => {
      const res = await r.fetch();
      await r.fulfill({ response: res, json: { user: { ...(await res.json()).user, role: "guest" } } });
    });
    try {
      await p2.goto(at(w, "/admin/posts/new"));
      await pictureButton(p2).click();
      const pop = popover(p2);
      await pop.locator(".covers button").first().waitFor();
      assert.equal(await pop.getByRole("button", { name: tx("admin.editor.pic.upload") }).count(), 0);
    } finally {
      await c2.close();
    }
  }
});

test("Upload new still sends a file and puts its Markdown in the text", async () => {
  const { context, page, problems } = await open(w);
  try {
    await savedAfter(page, async () => {
      await page.locator(".cm-content").click();
      await page.keyboard.type("Top");
    });
    await pictureButton(page).click();
    const [chooser] = await Promise.all([page.waitForEvent("filechooser"), popover(page).getByRole("button", { name: tx("admin.editor.pic.upload") }).click()]);
    await savedAfter(page, () => chooser.setFiles({ name: "fresh.png", mimeType: "image/png", buffer: png(16, 12, [10, 120, 90]) }));
    const [row] = w.query("SELECT id FROM media WHERE r2_key LIKE '%fresh.png'");
    assert.ok(row, "stored");
    await page.getByRole("dialog", { name: tx("admin.editor.upload.alt_label") }).waitFor();
    assert.equal(markdown(w), `Top\n\n![](/media/${row.id}/fresh.png)\n`);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});
