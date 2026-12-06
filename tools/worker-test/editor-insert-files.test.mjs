// The editor's library popover with files and videos (issue #286): a file is inserted as a link
// whose text names its type and size, a video as image syntax, a picture as before; the cover
// still lists pictures only. System Chrome against the real Worker, local D1 and R2; the saved
// Markdown is read from D1. UI text comes from locales/en.toml, never hard-coded here.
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

const PDF = Buffer.concat([Buffer.from("%PDF-1.7\n"), randomBytes(2100)]);
const MP4 = readFileSync(new URL("./fixtures/clip.mp4", import.meta.url));
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");

const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(OWNER))}, 1, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-insert-files"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
async function upload(name, mime, bytes, alt) {
  const q = new URLSearchParams({ name, mime, ...(alt ? { alt } : {}), ...(mime.startsWith("image/") ? { width: 1, height: 1 } : {}) });
  const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: { origin: at(), cookie: `${COOKIE}=${OWNER}` }, body: bytes });
  const text = await res.text();
  assert.equal(res.status, 201, text);
  return JSON.parse(text);
}
before(async () => {
  w = await startWorker({ seedSql: seedFor });
  await upload("guide.pdf", "application/pdf", PDF, "Setup guide");
  await upload("clip.mp4", "video/mp4", MP4, "How it works");
  await upload("dot.png", "image/png", PNG, "A dot");
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

async function open() {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  await page.goto(at("/admin/posts/new"));
  await page.getByRole("toolbar", { name: tx("admin.editor.toolbar") }).waitFor();
  await savedAfter(page, () => page.getByLabel(tx("admin.editor.title_label")).fill("Files post"));
  return { context, page, problems };
}
const savedAfter = async (page, edit) => {
  const status = page.locator(".ed-actions .saved");
  await edit();
  await status.filter({ hasText: tx("admin.editor.saved_here") }).waitFor();
  await status.filter({ hasText: new RegExp(`^${tx("admin.editor.saved")}$`) }).waitFor({ timeout: 15_000 });
};
const pictureButton = (page) => page.getByRole("toolbar", { name: tx("admin.editor.toolbar") }).getByRole("button", { name: tx("admin.editor.tool.picture") });
const popover = (page) => page.getByRole("dialog", { name: tx("admin.editor.pic.title") });
const markdown = () => w.query("SELECT markdown FROM posts ORDER BY id DESC LIMIT 1")[0]?.markdown;

test("the popover lists a file and a video as type tiles beside pictures", async () => {
  const { context, page, problems } = await open();
  try {
    await pictureButton(page).click();
    const pop = popover(page);
    await pop.locator(".covers button").nth(2).waitFor();
    assert.equal(await pop.locator(".covers button").count(), 3);
    assert.equal(await pop.getByRole("button", { name: "Setup guide (PDF)" }).locator(".lib-file b").innerText(), "PDF");
    assert.equal(await pop.getByRole("button", { name: "How it works (MP4)" }).locator("img").count(), 0);
    assert.equal(await pop.getByRole("button", { name: "A dot" }).locator("img").count(), 1);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a file lands as a link naming its type and size, a video as image syntax", async () => {
  const { context, page, problems } = await open();
  try {
    await savedAfter(page, async () => {
      await page.locator(".cm-content").click();
      await page.keyboard.type("See:");
    });
    await pictureButton(page).click();
    await savedAfter(page, () => popover(page).getByRole("button", { name: "Setup guide (PDF)" }).click());
    await pictureButton(page).click();
    await savedAfter(page, () => popover(page).getByRole("button", { name: "How it works (MP4)" }).click());
    // Each insert lands at the cursor, which stays above it: the video, picked second, is first.
    assert.equal(markdown(), "See:\n\n![How it works](/media/2/clip.mp4)\n\n[Setup guide (PDF, 2.1\u00a0kB)](/media/1/guide.pdf)\n");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});
