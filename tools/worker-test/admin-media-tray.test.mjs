// The upload tray on the media screen (real Worker, D1, R2, system Chrome): one fixed box holds the
// rows of files going up, so the grid never moves, the Upload button and the details stay reachable,
// and only the "n of m" summary is announced.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { deflateSync, crc32 } from "node:zlib";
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
const tx = (key, vars = {}) => {
  assert.ok(en[key], `locale key ${key}`);
  return en[key].replace(/\{(\w+)\}/g, (_, k) => vars[k]);
};

/** A plain-colour PNG the browser can decode. */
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
    ('site_id', ${sq(JSON.stringify("site-media-tray"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
const ALLOW = /admin media:|api: POST|Failed to load resource/;

const pngFile = (name, width, height, rgb) => ({ name, mimeType: "image/png", buffer: png(width, height, rgb) });
const files = (n, from = 0) => Array.from({ length: n }, (_, i) => pngFile(`tray-${from + i}.png`, 9 + from + i, 8, [(from + i) * 30, 90, 160]));

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  // A library with tiles, so "the grid does not move" has a grid to watch.
  for (let i = 0; i < 6; i++) {
    const q = new URLSearchParams({ name: `base-${i}.png`, mime: "image/png", width: "20", height: "20" });
    const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: { origin: at(), cookie: `${COOKIE}=${OWNER}`, "content-type": "image/png" }, body: png(20, 20, [i * 40, 60, 120]) });
    assert.equal(res.status, 201, await res.clone().text());
  }
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

async function open({ width = 1440, height = 900 } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => m.type() === "error" && !ALLOW.test(m.text()) && problems.push(`console: ${m.text()}`));
  // Uploads wait here until `release()`, as slow ones would.
  let release;
  const gate = new Promise((r) => (release = r));
  await page.route("**/api/v1/media?**", async (route) => {
    if (route.request().method() === "POST") await gate;
    await route.continue().catch(() => {});
  });
  await page.goto(at("/admin/media"));
  await page.locator(".media .tile").first().waitFor();
  return { context, page, problems, release };
}

const box = (page, sel) => page.locator(sel).first().evaluate((e) => {
  const r = e.getBoundingClientRect();
  return { top: r.top, left: r.left, right: r.right, bottom: r.bottom };
});
const apart = (a, b) => a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top;
const send = (page, list) => page.locator(".up-add input[type=file]").setInputFiles(list);
const summary = (page) => page.locator(".tray .tray-sum");

test("three files going up: a fixed tray with a live summary, the grid stays put, the Upload button is clear", async () => {
  const { context, page, problems, release } = await open();
  try {
    assert.equal(await page.locator(".tray").isHidden(), true, "no rows, no tray");
    const before = await box(page, ".media .tile");
    await send(page, files(3));
    await summary(page).filter({ hasText: tx("admin.media.tray_sum", { done: 0, total: 3 }) }).waitFor();
    assert.equal(await page.locator(".tray .up-row").count(), 3);
    assert.equal(await page.locator(".tray").evaluate((e) => getComputedStyle(e).position), "fixed");
    assert.deepEqual(await box(page, ".media .tile"), before, "the first tile has not moved");
    assert.ok(apart(await box(page, ".tray"), await box(page, ".up-add .btn")), "the tray does not cover the Upload button");
    // Inside the tray only the summary is live; progress is never spoken (the message regions stay empty).
    assert.equal(await page.locator(".tray [aria-live]").count(), 1);
    assert.equal(await page.locator(".media [aria-live=assertive] p, .media [aria-live=polite]:not(.tray-sum) p").count(), 0);
    assert.equal(await page.locator(".tray [aria-live]").getAttribute("class"), "tray-sum");
    assert.equal(await page.locator(".tray [role=status], .tray [role=alert]").count(), 0);
    // Names stay on one line.
    assert.equal(await page.locator(".tray .tray-name").first().evaluate((e) => getComputedStyle(e).whiteSpace), "nowrap");
    // Collapse leaves the header.
    const toggle = page.locator(".tray .tray-toggle");
    assert.equal(await toggle.getAttribute("aria-expanded"), "true");
    assert.equal(await toggle.getAttribute("aria-controls"), await page.locator(".tray .tray-list").getAttribute("id"));
    await toggle.click();
    assert.equal(await toggle.getAttribute("aria-expanded"), "false");
    assert.equal(await page.locator(".tray .tray-list").isHidden(), true);
    assert.equal(await toggle.getAttribute("aria-label"), tx("admin.media.tray_expand"));
    await toggle.click();
    assert.equal(await page.locator(".tray .tray-list").isVisible(), true);
    // Cancel takes one row out and the count with it.
    await page.getByRole("button", { name: tx("admin.media.tray_cancel", { name: "tray-1.png" }) }).click();
    assert.equal(await page.locator(".tray .up-row").count(), 2);
    await summary(page).filter({ hasText: tx("admin.media.tray_sum", { done: 0, total: 2 }) }).waitFor();
    assert.deepEqual(await box(page, ".media .tile"), before, "still not moved while the rest go up");
    release();
    // Finished rows clear by themselves, and the tray with them.
    await page.locator(".tray .up-row.is-done").first().waitFor({ timeout: 90_000 });
    await page.locator(".tray").waitFor({ state: "hidden", timeout: 90_000 });
    // Empty again: the count starts over.
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("the count starts over once the tray has emptied", async () => {
  const { context, page, problems, release } = await open();
  try {
    release();
    await send(page, files(1, 20));
    await page.locator(".tray").waitFor({ state: "hidden", timeout: 90_000 });
    await send(page, [pngFile("again.png", 11, 11, [5, 5, 5])]);
    await summary(page).filter({ hasText: /^.* of 1 done$/ }).waitFor();
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("an error row stays until it is dismissed, and the summary counts it", async () => {
  const { context, page, problems } = await open();
  try {
    await send(page, [{ name: "setup.exe", mimeType: "application/x-msdownload", buffer: Buffer.from("hello") }]);
    const row = page.locator(".tray .up-row.is-err");
    await row.waitFor();
    assert.equal(await row.locator(".up-msg").innerText(), tx("admin.media.up_type", { name: "setup.exe" }));
    await summary(page).filter({ hasText: tx("admin.media.tray_sum_failed", { done: 0, total: 1, failed: 1 }) }).waitFor();
    // Longer than a finished row lasts.
    await page.waitForTimeout(3500);
    assert.equal(await row.count(), 1, "still there");
    await row.getByRole("button", { name: tx("admin.media.up_dismiss") }).click();
    await page.locator(".tray").waitFor({ state: "hidden" });
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("finished rows stay (same height) while a message is unread, and leave together with its Dismiss", async () => {
  const { context, page, problems, release } = await open();
  try {
    release();
    await send(page, [...files(2, 60), { name: "setup.exe", mimeType: "application/x-msdownload", buffer: Buffer.from("hello") }]);
    await page.locator(".tray .up-row.is-done").nth(1).waitFor({ timeout: 90_000 });
    const before = await box(page, ".tray .up-row.is-done");
    await page.waitForTimeout(3500);
    assert.equal(await page.locator(".tray .up-row.is-done").count(), 2, "done rows do not leave on their own");
    assert.deepEqual(await box(page, ".tray .up-row.is-done"), before, "nothing moved");
    await page.locator(".tray .up-row.is-err").getByRole("button", { name: tx("admin.media.up_dismiss") }).click();
    await page.locator(".tray").waitFor({ state: "hidden" });
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("keyboard focus follows a row to its next step, and lands on Upload when the tray goes", async () => {
  const { context, page, problems, release } = await open();
  try {
    await send(page, files(1, 80));
    const cancel = page.locator(".tray .up-row .tray-x");
    await cancel.focus();
    release();
    // Sending ends and the sizes step makes a new Cancel button; focus must not fall to the page.
    const inTray = () => page.evaluate(() => document.activeElement?.closest(".tray") !== null);
    await page.waitForFunction(() => document.querySelector(".tray .up-row.is-done") || document.querySelector(".tray .up-row .tray-x") !== document.activeElement);
    assert.equal(await inTray(), true, "focus stays in the tray while the row moves on");
    await page.locator(".tray .up-row.is-done").waitFor({ timeout: 90_000 });
    assert.equal(await inTray(), true, "and when the row is done");
    await send(page, [{ name: "setup.exe", mimeType: "application/x-msdownload", buffer: Buffer.from("hello") }]);
    const dismiss = page.locator(".tray .up-row.is-err button");
    await dismiss.focus();
    await dismiss.click();
    await page.locator(".tray").waitFor({ state: "hidden", timeout: 30_000 });
    assert.equal(await page.evaluate(() => document.activeElement?.closest(".up-add") !== null), true, "focus is on Upload");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("on a phone the tray sits above the bar, clear of the Upload button, and the details can be scrolled clear of it", async () => {
  const { context, page, problems, release } = await open({ width: 375, height: 667 });
  try {
    const before = await box(page, ".media .tile");
    await send(page, files(6, 40));
    await summary(page).filter({ hasText: tx("admin.media.tray_sum", { done: 0, total: 6 }) }).waitFor();
    const tray = await box(page, ".tray");
    assert.equal(await page.locator(".tray").evaluate((e) => getComputedStyle(e).position), "fixed");
    assert.ok(apart(tray, await box(page, ".up-add .btn")), "clear of the Upload button");
    assert.ok(tray.bottom <= (await box(page, ".side")).top, "above the bottom bar");
    assert.deepEqual(await box(page, ".media .tile"), before, "the grid has not moved");
    // The list scrolls inside the tray rather than growing past the screen.
    assert.ok(tray.bottom - tray.top < 667 / 2, `tray height ${tray.bottom - tray.top}`);
    // The details replace the grid on a phone; their last control scrolls out from under the tray.
    await page.locator(".media .tile").first().click();
    await page.locator(".insp-card").waitFor();
    const end = await page.evaluate(() => {
      const main = document.querySelector(".main");
      main.scrollTop = main.scrollHeight;
      const last = [...document.querySelectorAll(".insp-card button")].at(-1);
      return { bottom: last.getBoundingClientRect().bottom, tray: document.querySelector(".tray").getBoundingClientRect().top };
    });
    assert.ok(end.bottom <= end.tray, `the last control (${end.bottom}) is above the tray (${end.tray})`);
    release();
    await page.locator(".tray").waitFor({ state: "hidden", timeout: 90_000 });
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("the details pane is plain layout: no card border, background, radius or padding; a rule separates it from the grid", async () => {
  const { context, page, problems } = await open({ width: 1440 });
  try {
    await page.locator(".media .tile").first().click();
    await page.locator(".insp-card").waitFor();
    const card = await page.locator(".insp-card").evaluate((e) => {
      const c = getComputedStyle(e);
      return { border: c.borderTopWidth + c.borderLeftWidth, bg: c.backgroundColor, radius: c.borderTopLeftRadius, pad: c.paddingTop + c.paddingLeft };
    });
    assert.deepEqual(card, { border: "0px0px", bg: "rgba(0, 0, 0, 0)", radius: "0px", pad: "0px0px" });
    assert.equal(await page.locator(".inspector").evaluate((e) => getComputedStyle(e).borderInlineStartWidth), "1px", "a hairline beside the grid");
    // One left edge: the title, the picture and the first button start where the pane's content starts.
    const lefts = await page.evaluate(() => {
      const left = (s) => Math.round(document.querySelector(s).getBoundingClientRect().left);
      return [left(".insp-card .insp-title"), left(".insp-card .stage"), left(".insp-card .btn")];
    });
    assert.equal(new Set(lefts).size, 1, `left edges ${lefts}`);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

// The live regions that speak messages: outside the tray, so a just-unhidden tray cannot swallow them.
const spoken = (page, live) => page.locator(`.media > [aria-live=${live}] p`).allInnerTexts();

test("each new message is announced once: an error assertively, a duplicate politely; dismissing takes it back", async () => {
  const { context, page, problems, release } = await open();
  try {
    release();
    const twin = pngFile("twin.png", 13, 9, [7, 3, 1]);
    await send(page, [twin]);
    await page.locator(".tray").waitFor({ state: "hidden", timeout: 90_000 });
    await send(page, [{ ...twin, name: "twin-again.png" }]);
    const dup = page.locator(".tray .up-row.is-dup");
    await dup.waitFor({ timeout: 90_000 });
    assert.deepEqual(await spoken(page, "polite"), [await dup.locator(".up-msg").innerText()]);
    await send(page, [{ name: "setup.exe", mimeType: "application/x-msdownload", buffer: Buffer.from("hello") }]);
    await page.locator(".tray .up-row.is-err").waitFor();
    assert.deepEqual(await spoken(page, "assertive"), [tx("admin.media.up_type", { name: "setup.exe" })]);
    await page.locator(".tray .up-row.is-err").getByRole("button", { name: tx("admin.media.up_dismiss") }).click();
    assert.deepEqual(await spoken(page, "assertive"), [], "a dismissed message is gone from the region too");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("online, a picture chunk a deploy renamed: the row says the admin was updated, announced once, and Retry reloads the page", async () => {
  const { context, page, problems, release } = await open();
  try {
    release();
    // What a deploy leaves behind: the old chunk name answers 404.
    await page.route("**/media-client-*.js", (route) => route.fulfill({ status: 404, body: "" }));
    await send(page, [pngFile("late.png", 11, 7, [9, 9, 9])]);
    const row = page.locator(".tray .up-row.is-err");
    await row.waitFor({ timeout: 90_000 });
    const text = tx("admin.media.up_outdated", { name: "late.png" });
    assert.equal(await row.locator(".up-msg").innerText(), text);
    assert.deepEqual(await spoken(page, "assertive"), [text], "spoken once");
    const reloaded = page.waitForEvent("load");
    await row.getByRole("button", { name: tx("admin.state.retry") }).click();
    await reloaded;
    assert.ok(problems.length > 0 && problems.every((x) => /loading the media client failed/.test(x)), problems.join("\n"));
  } finally {
    await context.close();
  }
});

for (const width of [375, 1440]) {
  test(`at ${width}px Cancel is centred on its file name's line, and with six files the list ends on a whole row`, async () => {
    const { context, page, problems } = await open({ width, height: width < 600 ? 812 : 900 });
    try {
      await send(page, files(6, 40));
      await page.waitForFunction(() => document.querySelectorAll(".tray .up-row .tray-x").length === 6);
      const m = await page.evaluate(async () => {
        // The tray fits the list to whole rows in a ResizeObserver, which runs after layout and
        // before paint. The check above can pass before any frame is drawn (it often does on a busy
        // machine, #268), so measure what is painted: one frame later, after its observers ran.
        await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
        const r = (e) => e.getBoundingClientRect();
        const mid = (e) => r(e).top + r(e).height / 2;
        const list = r(document.querySelector(".tray-list"));
        const rows = [...document.querySelectorAll(".tray .up-row")];
        return {
          off: rows.map((x) => Math.abs(mid(x.querySelector(".tray-name")) - mid(x.querySelector(".tray-x")))),
          // Each row is wholly inside the list's box or wholly below it: none is cut through.
          cut: rows.map((x) => r(x)).filter((b) => b.top < list.bottom - 0.5 && b.bottom > list.bottom + 0.5).length,
          shown: rows.filter((x) => r(x).bottom <= list.bottom + 0.5).length,
        };
      });
      assert.ok(Math.max(...m.off) <= 0.5, `name line vs Cancel centre ${m.off}`);
      assert.equal(m.cut, 0, "no row is cut by the list's edge");
      assert.ok(m.shown >= 2 && m.shown < 6, `whole rows shown ${m.shown}, the rest scroll`);
      assert.deepEqual(problems, []);
    } finally {
      await context.close();
    }
  });
}
