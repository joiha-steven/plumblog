// "Make sizes" in the media library (real Worker, D1, R2, system Chrome): pictures stored with no
// sizes get them made in the browser, one at a time, from their stored originals; a stop, a failure
// or leaving the screen loses nothing, and a rerun does only what is left.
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
const WRITER = randomBytes(32).toString("base64url");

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

const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
    (2, 'will', 'will', 'Will', 'writer', NULL, NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
    (${sq(sha(OWNER))}, 1, ${T}, ${T + 29 * DAY}),
    (${sq(sha(WRITER))}, 2, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-media-backfill"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
const ALLOW = /encode:|admin media:|api: POST|Failed to load resource/;

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

/** The media screen signed in as `as`; `requests` lists every request's method and path as it goes out. */
async function open({ width = 1440, height = 900, setup = null, as = OWNER, ready = ".up-add" } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: as, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  const problems = [];
  const logged = [];
  const requests = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => {
    if (m.type() === "error") (ALLOW.test(m.text()) ? logged : problems).push(`console: ${m.text()}`);
    else if (m.type() === "warning") logged.push(`console: ${m.text()}`);
  });
  page.on("request", (r) => requests.push(`${r.method()} ${new URL(r.url()).pathname}`));
  await setup?.(context);
  await page.goto(at("/admin/media"));
  await page.locator(ready).waitFor();
  return { context, page, problems, logged, requests };
}

/** A photo-like JPEG made by the browser's canvas: `seed` makes pictures of the same size differ. */
async function jpeg(page, width, height, seed) {
  const b64 = await page.evaluate(
    async ([w, h, s]) => {
      const c = new OffscreenCanvas(w, h);
      const g = c.getContext("2d");
      const grad = g.createLinearGradient(0, 0, w, h);
      grad.addColorStop(0, `hsl(${(s * 53) % 360},50%,40%)`);
      grad.addColorStop(1, "#e8c77a");
      g.fillStyle = grad;
      g.fillRect(0, 0, w, h);
      for (let i = 0; i < 40; i++) {
        g.fillStyle = `hsla(${(i * 47 + s * 13) % 360},60%,50%,0.5)`;
        g.beginPath();
        g.arc(((i * 7919 + s) % w) | 0, ((i * 104729) % h) | 0, 20 + ((i * 31) % 120), 0, 7);
        g.fill();
      }
      const blob = await c.convertToBlob({ type: "image/jpeg", quality: 0.9 });
      return await new Promise((r) => {
        const f = new FileReader();
        f.onload = () => r(String(f.result).split(",")[1]);
        f.readAsDataURL(blob);
      });
    },
    [width, height, seed],
  );
  return Buffer.from(b64, "base64");
}

const media = (name) => w.query(`SELECT id, variants_json FROM media WHERE r2_key LIKE '%/${name}'`)[0];
const variantsOf = (name) => JSON.parse(media(name)?.variants_json ?? "[]");
const kinds = (list) => list.map((v) => `${v.mime.replace("image/", "")} ${v.width}`).sort();
const WANTED = ["avif 480", "avif 960", "webp 480", "webp 960"];
const pendingCount = () => w.query("SELECT COUNT(*) AS n FROM media WHERE variants_json IN ('[]', '')")[0].n;
const variantPosts = (requests) => requests.filter((r) => /^POST \/api\/v1\/media\/\d+\/variants$/.test(r)).length;
const encodeFetches = (requests) => requests.filter((r) => r.includes("/admin/encode/")).length;
const originals = (requests) => requests.filter((r) => /^GET \/api\/v1\/media\/\d+\/original$/.test(r));

/** Stores a picture as `who` through the API: no sizes, as the library held them before the encoder. */
async function seed(page, who, name, { width = 1000, height = 700, n = 1 } = {}) {
  const bytes = await jpeg(page, width, height, n);
  const q = new URLSearchParams({ name, mime: "image/jpeg", width: String(width), height: String(height) });
  const res = await fetch(`${w.url}/api/v1/media?${q}`, { method: "POST", headers: { origin: at(), cookie: `${COOKIE}=${who}`, "content-type": "image/jpeg" }, body: bytes });
  assert.equal(res.status, 201, await res.clone().text());
  return (await res.json()).id;
}

/** Holds the Nth original request until `release()`, so a test can act while a run is mid-way. */
function gateOriginal(nth) {
  let release;
  const opened = new Promise((r) => (release = r));
  let seen = 0;
  const setup = (context) =>
    context.route("**/api/v1/media/*/original", async (route) => {
      if (++seen === nth) await opened;
      await route.continue().catch(() => {});
    });
  return { setup, release: () => release() };
}

// Progress and the result of a run are rows in the upload tray; only the count notice is in .bf.
const panel = (page) => page.locator(".tray");
const count = (page, n) => page.locator(".bf .banner p", { hasText: tx("admin.media.bf_count", { n }) }).waitFor();
const running = (page, done, total) => page.locator(".tray .up-name", { hasText: `Making sizes: ${done} of ${total}` });
const click = (page, key) => page.locator(".bf .btn", { hasText: tx(key) }).click();
const finished = (page) => page.locator(".tray .bf-end").waitFor({ timeout: 120_000 });
// What the tray's message regions (outside the tray, always present) are saying now.
const spoken = (page, live) => page.locator(`.media > [aria-live=${live}] p`).allInnerTexts();

test("three pictures without sizes get them, one at a time, and the count goes to 0", async () => {
  const { context, page, problems, requests } = await open();
  try {
    for (const [i, n] of ["a-one.jpg", "a-two.jpg", "a-three.jpg"].entries()) await seed(page, OWNER, n, { n: i + 1 });
    assert.equal(pendingCount(), 3);
    await page.reload();
    await count(page, 3);
    assert.equal(encodeFetches(requests), 0, "the page load fetches no encoder file");
    // The notice is the shared banner (not a card of its own), below the grid.
    assert.equal(await page.locator(".bf > .banner.choice").count(), 1);
    assert.equal(await page.locator(".bf .btn").evaluate((b) => b.closest(".banner") !== null), true);
    assert.equal(await page.locator(".bf .banner").evaluate((e) => getComputedStyle(e).borderTopWidth), "0px", "no card border");
    assert.equal(variantPosts(requests), 0);
    await click(page, "admin.media.bf_button");
    await running(page, 1, 3).waitFor();
    assert.equal(await page.evaluate(() => document.activeElement?.getAttribute("aria-label")), tx("admin.media.bf_stop"), "Stop has focus while it runs");
    assert.equal(await page.locator(".tray [role=status], .tray [role=alert]").count(), 0, "the picture's name is not a live region");
    assert.equal(await page.locator(".tray [aria-live]").count(), 1, "only the tray's summary is live");
    assert.equal(await page.locator(".tray [role=progressbar]").count(), 1);
    assert.equal(await page.locator(".bf").isHidden(), true, "the count notice gives way to the tray");
    await finished(page);
    assert.equal(await page.evaluate(() => document.activeElement?.textContent), tx("admin.media.up_dismiss"), "Dismiss has focus at the end");
    // The row is not live; the result is said once, from the tray's polite message region (no toast too).
    assert.equal(await page.locator(".tray [role=status]").count(), 0);
    assert.deepEqual(await spoken(page, "polite"), [tx("admin.media.bf_done", { made: 3 })]);
    assert.equal(await page.locator(".toast").count(), 0, "said once, not again as a toast");
    for (const n of ["a-one.jpg", "a-two.jpg", "a-three.jpg"]) assert.deepEqual(kinds(variantsOf(n)), WANTED, n);
    assert.equal(pendingCount(), 0);
    assert.ok((await panel(page).innerText()).includes(tx("admin.media.bf_done", { made: 3 })));
    assert.equal(originals(requests).length, 3);
    // Dismiss hides the panel inside the click and puts focus on the screen's first filter.
    const hidden = await page.evaluate(() => {
      const bf = document.querySelector(".bf");
      [...document.querySelectorAll(".tray button")].find((b) => b.textContent === "Dismiss").click();
      return { hidden: bf.hidden, tray: document.querySelector(".tray").hidden, focus: document.activeElement?.closest(".filters") !== null };
    });
    assert.deepEqual(hidden, { hidden: true, tray: true, focus: true });
    // With sizes stored, the grid shows the 480 px WebP, not the original (which loaded slowly on phones).
    await page.reload();
    await page.locator(".media .tile img").first().waitFor();
    const srcs = await page.locator(".media .tile img").evaluateAll((imgs) => imgs.map((i) => i.getAttribute("src")));
    assert.equal(srcs.length, 3);
    for (const src of srcs) assert.match(src, /^\/media\/\d+\/a-[a-z]+-480-[0-9a-f]{64}\.webp$/, src);
    const shown = await page.locator(".media .tile img").first().evaluate((i) => i.decode().then(() => i.naturalWidth));
    assert.equal(shown, 480, "the size is served and decodes");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("Stop after the first picture, then run again: the rest is done and the first is not redone", async () => {
  await w.exec("DELETE FROM media");
  const gate = gateOriginal(2);
  const { context, page, problems, requests } = await open({ setup: gate.setup });
  try {
    for (const [i, n] of ["s-one.jpg", "s-two.jpg", "s-three.jpg"].entries()) await seed(page, OWNER, n, { n: i + 10 });
    await page.reload();
    await count(page, 3);
    await click(page, "admin.media.bf_button");
    await running(page, 2, 3).waitFor();
    await page.getByRole("button", { name: tx("admin.media.bf_stop") }).click();
    gate.release();
    await finished(page);
    assert.ok((await panel(page).innerText()).includes(tx("admin.media.bf_stopped", { made: 1 })));
    assert.equal(pendingCount(), 2, "one picture has its sizes");
    const firstId = originals(requests)[0].match(/media\/(\d+)\//)[1];
    assert.notEqual(w.query(`SELECT variants_json AS v FROM media WHERE id = ${firstId}`)[0].v, "[]");
    // A reload loses nothing; the library says 2 are left.
    await page.reload();
    await count(page, 2);
    const before = originals(requests).length;
    await click(page, "admin.media.bf_button");
    await finished(page);
    assert.equal(pendingCount(), 0);
    const fresh = originals(requests).slice(before);
    assert.equal(fresh.length, 2);
    assert.ok(!fresh.some((r) => r.includes(`/media/${firstId}/`)), "the first picture was not fetched again");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a picture that cannot be read is listed as failed; the others still complete", async () => {
  await w.exec("DELETE FROM media");
  const { context, page, problems, logged } = await open();
  try {
    await seed(page, OWNER, "f-good-1.jpg", { n: 20 });
    const broken = await seed(page, OWNER, "f-broken.jpg", { n: 21 });
    // The stored bytes come back as something that is not a picture: the browser cannot decode them.
    await context.route(`**/api/v1/media/${broken}/original`, (r) => r.fulfill({ status: 200, contentType: "image/jpeg", body: Buffer.alloc(4096, 7) }));
    await seed(page, OWNER, "f-good-2.jpg", { n: 22 });
    await page.reload();
    await count(page, 3);
    await click(page, "admin.media.bf_button");
    await finished(page);
    for (const n of ["f-good-1.jpg", "f-good-2.jpg"]) assert.deepEqual(kinds(variantsOf(n)), WANTED, n);
    assert.deepEqual(variantsOf("f-broken.jpg"), []);
    const text = await panel(page).innerText();
    assert.ok(text.includes(tx("admin.media.bf_done", { made: 2 })), text);
    assert.ok(text.includes(tx("admin.media.bf_failed", { n: 1 })), text);
    assert.equal(await page.locator(".bf-list li").count(), 1);
    assert.ok(text.includes(tx("admin.media.bf_why_unreadable", { name: "f-broken.jpg" })), text);
    assert.ok(logged.some((l) => /f-broken.jpg: sizes skipped: decode_failed/.test(l)), "the reason code is logged");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a writer's run skips the owner's pictures, counts them as not theirs and never asks the server for them", async () => {
  await w.exec("DELETE FROM media");
  const { context, page, problems, requests } = await open({ as: WRITER });
  const statuses = [];
  page.on("response", (r) => statuses.push(r.status()));
  try {
    const mine = await seed(page, WRITER, "w-mine.jpg", { n: 30 });
    const o1 = await seed(page, OWNER, "w-owner-1.jpg", { n: 31 });
    const o2 = await seed(page, OWNER, "w-owner-2.jpg", { n: 32 });
    await page.reload();
    const idle = page.locator(".bf .banner p");
    await idle.waitFor();
    const text = await idle.innerText();
    assert.ok(text.includes(tx("admin.media.bf_count", { n: 3 })) && text.includes(tx("admin.media.bf_others", { n: 2 })), text);
    await click(page, "admin.media.bf_button");
    await finished(page);
    assert.deepEqual(kinds(variantsOf("w-mine.jpg")), WANTED);
    assert.deepEqual([variantsOf("w-owner-1.jpg"), variantsOf("w-owner-2.jpg")], [[], []]);
    assert.ok((await panel(page).innerText()).includes(tx("admin.media.bf_not_yours", { n: 2 })));
    assert.equal(statuses.filter((s) => s === 403).length, 0, "no 403 storm");
    assert.deepEqual(originals(requests), [`GET /api/v1/media/${mine}/original`]);
    assert.ok(![o1, o2].some((id) => requests.some((r) => r.includes(`/api/v1/media/${id}/`))), "nothing was asked for the owner's pictures");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a writer with nothing of their own to do sees the count but no button; the owner then does the rest", async () => {
  await w.exec("DELETE FROM media");
  const seeder = await open();
  try {
    await seed(seeder.page, OWNER, "n-owner-1.jpg", { n: 50 });
    await seed(seeder.page, OWNER, "n-owner-2.jpg", { n: 51 });
  } finally {
    await seeder.context.close();
  }
  const { context, page, problems } = await open({ as: WRITER });
  try {
    await page.locator(".bf .banner p", { hasText: tx("admin.media.bf_others", { n: 2 }) }).waitFor();
    assert.equal(await page.locator(".bf .btn").count(), 0);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
  const o = await open();
  try {
    await count(o.page, 2);
    await click(o.page, "admin.media.bf_button");
    await finished(o.page);
    assert.equal(pendingCount(), 0);
    await o.page.locator(".tray .btn", { hasText: tx("admin.media.up_dismiss") }).click();
    await o.page.waitForFunction(() => document.querySelector(".bf")?.hidden === true);
    assert.deepEqual(o.problems, []);
  } finally {
    await o.context.close();
  }
});

test("leaving the screen mid-run stops it cleanly; coming back shows what is left", async () => {
  await w.exec("DELETE FROM media");
  const gate = gateOriginal(2);
  // A slow Posts list keeps the old screen up for REVEAL_WAIT_MS while the new page is already in the DOM.
  const slowPosts = async (context) => {
    await gate.setup(context);
    await context.route("**/api/v1/posts?*", async (route) => {
      await new Promise((r) => setTimeout(r, 3000));
      await route.continue().catch(() => {});
    });
  };
  const { context, page, problems, requests } = await open({ setup: slowPosts });
  try {
    for (const [i, n] of ["l-one.jpg", "l-two.jpg", "l-three.jpg"].entries()) await seed(page, OWNER, n, { n: i + 40 });
    await page.reload();
    await count(page, 3);
    await click(page, "admin.media.bf_button");
    await running(page, 2, 3).waitFor();
    await page.locator("nav.side a", { hasText: tx("admin.nav.posts") }).click();
    await page.locator("h1", { hasText: tx("admin.nav.posts") }).waitFor();
    // The new page's title is in the DOM while the old screen is still up (see `reveal`); the run
    // only ends once the Media screen itself is gone, so that is what to wait for.
    await page.locator(".media-layout").waitFor({ state: "detached" });
    gate.release();
    await page.waitForTimeout(1500);
    assert.equal(originals(requests).length, 2, "no third picture was started");
    assert.equal(pendingCount(), 2, "only the first picture was finished");
    assert.equal(variantPosts(requests), 4);
    await page.locator("nav.side a", { hasText: tx("admin.nav.media") }).click();
    await count(page, 2);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("without media.upload the control is not on the screen and nothing looks for pictures without sizes", async () => {
  const setup = (context) =>
    context.route("**/api/auth/me", async (route) => {
      const res = await route.fetch();
      const body = await res.json();
      body.user.role = "reader";
      await route.fulfill({ response: res, json: body });
    });
  const { context, page, problems, requests } = await open({ setup, ready: ".media .tile >> nth=0" });
  try {
    await page.waitForTimeout(500);
    assert.equal(await page.locator(".bf").count(), 0);
    assert.equal(requests.filter((r) => r === "GET /api/v1/media").length, 1, "the grid's page only");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

/** Rows straight into D1 (no R2 object): enough for the library walk, which reads rows only. */
function insertRows(n, { variants = "[]", from = 0 } = {}) {
  const rows = Array.from({ length: n }, (_, i) => `('media/bulk${from + i}/b-${from + i}.jpg', 'image/jpeg', 100, 1000, 700, '${variants}', 1, ${T + from + i})`);
  return w.exec(`INSERT INTO media (r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at) VALUES ${rows.join(",")}`);
}

test("the count walks every page of the library: 230 pictures over three requests, complete ones left out", async () => {
  await w.exec("DELETE FROM media");
  const complete = JSON.stringify(["avif", "webp"].flatMap((f) => [480, 960].map((x) => ({ key: `k${f}${x}`, width: x, height: 1, bytes: 1, mime: `image/${f}`, sha256: "0" }))));
  await insertRows(130, { from: 0 });
  await insertRows(40, { from: 130, variants: complete });
  await insertRows(60, { from: 170 });
  const { context, page, problems, requests } = await open();
  try {
    await count(page, 190);
    assert.equal(requests.filter((r) => r === "GET /api/v1/media").length, 1 + 3, "the grid's page and three pages of 100");
    assert.equal(await page.locator(".bf .btn").count(), 1);
    // A full page: the first four tiles load first, the rest only near the view.
    const load = await page.locator(".media .tile img").evaluateAll((all) => all.map((i) => `${i.loading}/${i.getAttribute("fetchpriority")}`));
    assert.deepEqual(load, [...Array(4).fill("auto/high"), ...Array(20).fill("lazy/null")]);
    // The other tiles get their source once the first ones are shown (here they cannot decode: no bytes behind these rows).
    await page.waitForFunction(() => [...document.querySelectorAll(".media .tile img")].every((i) => i.getAttribute("src") && !i.hasAttribute("data-src")));
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a failed count says so with Try again, which counts again", async () => {
  await w.exec("DELETE FROM media");
  await insertRows(2);
  let fail = true;
  const { context, page, problems, logged } = await open({
    setup: (c) => c.route("**/api/v1/media?limit=100*", (r) => (fail ? r.fulfill({ status: 500, contentType: "application/json", body: JSON.stringify({ error: "internal" }) }) : r.continue())),
  });
  try {
    await page.locator(".bf .banner p", { hasText: tx("admin.media.bf_scan_failed") }).waitFor();
    assert.equal(await page.locator(".bf .banner[role=alert]").count(), 1, "the failure is announced");
    assert.ok(logged.some((l) => /looking for pictures without sizes failed: internal/.test(l)), "logged with its code");
    fail = false;
    await click(page, "admin.state.retry");
    await count(page, 2);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a 401 mid-run stops the run, starts nothing more and shows the sign-in page", async () => {
  await w.exec("DELETE FROM media");
  let seen = 0;
  const { context, page, requests } = await open({
    setup: (c) =>
      c.route("**/api/v1/media/*/original", (r) => (++seen === 2 ? r.fulfill({ status: 401, contentType: "application/json", body: JSON.stringify({ error: "auth.unauthenticated" }) }) : r.continue())),
  });
  try {
    for (const [i, n] of ["u-one.jpg", "u-two.jpg", "u-three.jpg"].entries()) await seed(page, OWNER, n, { n: i + 60 });
    await page.reload();
    await count(page, 3);
    await click(page, "admin.media.bf_button");
    await page.waitForSelector("form #login");
    await page.waitForTimeout(1000);
    assert.equal(originals(requests).length, 2, "no third picture was asked for");
    assert.equal(pendingCount(), 2, "only the first picture was finished");
  } finally {
    await context.close();
  }
});

test("Stop between two stores leaves part of the sizes; a rerun stores only the missing ones", async () => {
  await w.exec("DELETE FROM media");
  let posts = 0;
  let release;
  const held = new Promise((r) => (release = r));
  const { context, page, problems, requests } = await open({
    setup: (c) =>
      c.route("**/api/v1/media/*/variants*", async (route) => {
        if (++posts === 2) await held;
        await route.continue().catch(() => {});
      }),
  });
  try {
    await seed(page, OWNER, "p-part.jpg", { n: 70 });
    await page.reload();
    await count(page, 1);
    await click(page, "admin.media.bf_button");
    await page.waitForFunction(() => document.querySelector(".tray .up-name"));
    // The second store is held at the browser; the first has reached the server.
    while (posts < 2) await page.waitForTimeout(100);
    await page.locator(".tray .tray-x").click();
    release();
    await finished(page);
    // The held request may still reach the server after the abort; what counts is that the set is part-way.
    const stored = () => variantsOf("p-part.jpg").length;
    assert.ok(stored() >= 1 && stored() < 4, `part of the sizes is stored (${stored()})`);
    // A reload: the picture is not complete, so it is counted again.
    await page.reload();
    await count(page, 1);
    const before = variantPosts(requests);
    const had = stored();
    await click(page, "admin.media.bf_button");
    await finished(page);
    assert.deepEqual(kinds(variantsOf("p-part.jpg")), WANTED);
    assert.equal(variantPosts(requests) - before, 4 - had, "sizes already stored are not sent again");
    assert.equal(pendingCount(), 0);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("the daily limit stops the run with its own line: when it opens again, or that uploads are off", async () => {
  for (const [limit, key] of [[2 * 2 ** 30, "admin.media.bf_halt_quota"], [0, "admin.media.bf_halt_off"]]) {
    await w.exec("DELETE FROM media");
    const { context, page, requests } = await open({
      setup: (c) =>
        c.route("**/api/v1/media/*/variants**", (r) =>
          r.fulfill({ status: 429, contentType: "application/json", body: JSON.stringify({ error: "media.daily_quota", limit_bytes: limit, left_bytes: 0, resets_at: Date.UTC(2030, 0, 2) }) }),
        ),
    });
    try {
      for (const [i, n] of ["q-one.jpg", "q-two.jpg"].entries()) await seed(page, OWNER, n, { n: i + 80 });
      await page.reload();
      await count(page, 2);
      await click(page, "admin.media.bf_button");
      await finished(page);
      // en-US in UTC: the reset reads "12:00 AM (00:00 UTC)" as one phrase; uploads off names no time at all.
      const want = tx(key, { time: "12:00\u00a0AM\u00a0(00:00\u00a0UTC)" });
      // The end of the run is the tray's last row now (it was the panel above the grid).
      assert.equal(await page.locator(".tray .bf-line", { hasText: want.slice(0, 30) }).innerText(), want);
      // Said aloud with the rest of the result, reset time included.
      const said = (await spoken(page, "polite")).join(" ");
      assert.ok(said.includes(want), `spoken: ${said}`);
      if (key === "admin.media.bf_halt_quota") assert.ok(said.includes("12:00\u00a0AM\u00a0(00:00\u00a0UTC)"), "the reset time is spoken");
      assert.equal(originals(requests).length, 1, "nothing more is fetched after the refusal");
      assert.equal(pendingCount(), 2);
    } finally {
      await context.close();
    }
  }
});
