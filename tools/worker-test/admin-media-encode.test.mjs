// The media library after an upload (real Worker, D1, R2, system Chrome): a new picture gets its
// AVIF and WebP sizes made in the browser and stored through POST /api/v1/media/{id}/variants,
// and every way that can go wrong ends as one plain message with the original kept.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { crc32 } from "node:zlib";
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

const seedFor = (url) => `
  INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
    (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
  INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (${sq(sha(OWNER))}, 1, ${T}, ${T + 29 * DAY});
  INSERT INTO settings (key, value_json, updated_at) VALUES
    ('site_id', ${sq(JSON.stringify("site-media-encode"))}, ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
const ALLOW = /encode:|scrub:|admin media:|api: POST|status of (400|404|500)|Failed to load resource/;

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

/** The media screen signed in; `requests` lists every request's method and path as it goes out. */
async function open({ width = 1440, height = 900, setup = null } = {}) {
  const context = await browser.newContext({ viewport: { width, height }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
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
  await page.locator(".up-add").waitFor();
  return { context, page, problems, logged, requests };
}

/** A photo-like JPEG made by the browser's canvas: `seed` makes pictures of the same size differ. */
async function jpeg(page, width, height, seed, type = "image/jpeg") {
  const b64 = await page.evaluate(
    async ([w, h, s, type]) => {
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
      const blob = await c.convertToBlob({ type, quality: 0.9 });
      return await new Promise((r) => {
        const f = new FileReader();
        f.onload = () => r(String(f.result).split(",")[1]);
        f.readAsDataURL(blob);
      });
    },
    [width, height, seed, type],
  );
  return Buffer.from(b64, "base64");
}
const file = (name, buffer) => ({ name, mimeType: "image/jpeg", buffer });

const itemNamed = (name) => w.query(`SELECT id, variants_json FROM media WHERE r2_key LIKE '%/${name}'`)[0];
const variantsOf = (name) => JSON.parse(itemNamed(name)?.variants_json ?? "[]");
const kinds = (list) => list.map((v) => `${v.mime.replace("image/", "")} ${v.width}`).sort();
const wanted = (widths, formats = ["avif", "webp"]) => formats.flatMap((f) => widths.map((x) => `${f} ${x}`)).sort();
const rowsGone = (page) => page.waitForFunction(() => !document.querySelector(".up-row"), null, { timeout: 90_000 });
const rowText = (page) => page.locator(".up-row").first().innerText();
const get = (path) => fetch(w.url + path, { headers: { cookie: `${COOKIE}=${OWNER}` } });
const variantPosts = (requests) => requests.filter((r) => /^POST \/api\/v1\/media\/\d+\/variants$/.test(r)).length;
const encodeFetches = (requests) => requests.filter((r) => r.includes("/admin/encode/")).length;

test("a new picture gets its sizes: the tile shows first, the row says so, and every size is served", async () => {
  const { context, page, problems, requests } = await open();
  try {
    assert.equal(encodeFetches(requests), 0, "the page load fetches no encoder file");
    const pic = await jpeg(page, 1700, 1100, 1);
    await page.locator(".up-add input[type=file]").setInputFiles(file("wide.jpg", pic));
    await page.locator(".media .tile", { hasText: "wide.jpg" }).waitFor();
    await page.locator(".up-row .up-state", { hasText: /Making sizes|Saving sizes/ }).waitFor();
    assert.equal(variantsOf("wide.jpg").length, 0, "the tile came before the sizes");
    await rowsGone(page);
    const list = variantsOf("wide.jpg");
    assert.deepEqual(kinds(list), wanted([480, 960, 1600]));
    assert.equal(variantPosts(requests), 6);
    // A published post uses it, so the public URLs answer; the owner's session reads any item the same way.
    const { id } = itemNamed("wide.jpg");
    for (const v of list) {
      const res = await get(`/media/${id}/${v.key.split("/").pop()}`);
      assert.equal(res.status, 200, v.key);
      assert.equal(res.headers.get("content-type"), v.mime);
      assert.equal((await res.arrayBuffer()).byteLength, v.bytes);
    }
    assert.equal(await page.locator(".media .tile").count(), 1);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("the same picture again is 'already in your library': no encoding, no size requests", async () => {
  const { context, page, problems, requests } = await open();
  try {
    const pic = await jpeg(page, 1700, 1100, 1);
    await page.locator(".up-add input[type=file]").setInputFiles(file("wide-again.jpg", pic));
    await page.locator(".up-row.is-dup").waitFor();
    assert.equal(await rowText(page).then((s) => s.includes(tx("admin.media.up_exists", { name: "wide-again.jpg" }))), true);
    await page.waitForTimeout(500);
    assert.equal(variantPosts(requests), 0);
    assert.equal(encodeFetches(requests), 0, "the encoder was never fetched");
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media")[0].n, 1);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("without the AVIF wasm the WebP sizes are stored and the row says what is missing; without the worker, the original only", async () => {
  const noWasm = await open({ setup: (c) => c.route("**/admin/encode/*.wasm", (r) => r.fulfill({ status: 404, body: "" })) });
  try {
    const pic = await jpeg(noWasm.page, 1200, 800, 2);
    await noWasm.page.locator(".up-add input[type=file]").setInputFiles(file("no-wasm.jpg", pic));
    await noWasm.page.locator(".up-row.is-note").waitFor({ timeout: 90_000 });
    assert.ok((await rowText(noWasm.page)).includes(tx("admin.media.up_sizes_no_avif", { name: "no-wasm.jpg" })));
    assert.deepEqual(kinds(variantsOf("no-wasm.jpg")), wanted([480, 960, 1200], ["webp"]));
    assert.ok(noWasm.logged.some((l) => /sizes skipped: .*encoder_unavailable/.test(l)), "the reason code is logged");
    assert.deepEqual(noWasm.logged.filter((l) => /scrub:/.test(l)), [], "the scrub's own wasm is another file and still loads");
    assert.deepEqual(noWasm.problems, []);
  } finally {
    await noWasm.context.close();
  }
  const noWorker = await open({ setup: (c) => c.route("**/admin/encode/worker-*.js", (r) => r.fulfill({ status: 404, body: "" })) });
  try {
    const pic = await jpeg(noWorker.page, 1200, 800, 3);
    await noWorker.page.locator(".up-add input[type=file]").setInputFiles(file("no-worker.jpg", pic));
    await noWorker.page.locator(".up-row.is-note").waitFor({ timeout: 90_000 });
    assert.ok((await rowText(noWorker.page)).includes(tx("admin.media.up_sizes_none", { name: "no-worker.jpg" })));
    assert.deepEqual(variantsOf("no-worker.jpg"), []);
    assert.equal(variantPosts(noWorker.requests), 0);
    const { id } = itemNamed("no-worker.jpg");
    assert.equal((await get(`/api/v1/media/${id}/original`)).status, 200, "the original is kept");
    assert.ok(noWorker.logged.length > 0, "the failure is logged");
    // The message can be dismissed.
    await noWorker.page.locator(".up-row .btn", { hasText: tx("admin.media.up_dismiss") }).click();
    assert.equal(await noWorker.page.locator(".up-row").count(), 0);
    assert.deepEqual(noWorker.problems, []);
  } finally {
    await noWorker.context.close();
  }
});

test("without the scrub's wasm the picture still uploads, the old way (no scrubbed flag, so the server scrubs), and the failure is logged", async () => {
  const noScrub = await open({ setup: (c) => c.route("**/admin/scrub/*.wasm", (r) => r.fulfill({ status: 404, body: "" })) });
  try {
    const pic = await jpeg(noScrub.page, 1100, 700, 21);
    await noScrub.page.locator(".up-add input[type=file]").setInputFiles(file("no-scrub.jpg", pic));
    await noScrub.page.locator(".media .tile", { hasText: "no-scrub.jpg" }).waitFor({ timeout: 90_000 });
    await rowsGone(noScrub.page);
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media WHERE r2_key LIKE '%/no-scrub.jpg'")[0].n, 1, "stored");
    assert.ok(noScrub.logged.some((l) => /scrub: no-scrub.jpg: .*WebAssembly/.test(l)), "logged for the next person");
    assert.deepEqual(noScrub.problems, []);
  } finally {
    await noScrub.context.close();
  }
});

test("Cancel while the sizes are made: the original stays, no size is sent, and the row says so", async () => {
  const { context, page, problems, requests } = await open();
  try {
    const pic = await jpeg(page, 3000, 2000, 4);
    await page.locator(".up-add input[type=file]").setInputFiles(file("cancel.jpg", pic));
    await page.locator(".media .tile", { hasText: "cancel.jpg" }).waitFor();
    await page.locator(".up-row .up-state", { hasText: /Making sizes/ }).waitFor();
    await page.locator(".up-row").getByRole("button", { name: tx("admin.media.up_cancel") }).click();
    await page.locator(".up-row.is-note").waitFor();
    assert.ok((await rowText(page)).includes(tx("admin.media.up_sizes_cancelled", { name: "cancel.jpg" })));
    await page.waitForTimeout(1500);
    assert.equal(variantPosts(requests), 0, "no size was sent");
    assert.deepEqual(variantsOf("cancel.jpg"), []);
    assert.equal(await page.locator(".media .tile", { hasText: "cancel.jpg" }).count(), 1, "the tile stays");
    const { id } = itemNamed("cancel.jpg");
    assert.equal((await get(`/api/v1/media/${id}/original`)).status, 200);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a size the server refuses (500) stops the rest, shows one message and keeps the original", async () => {
  const { context, page, problems, logged, requests } = await open({
    setup: (c) => c.route("**/api/v1/media/*/variants*", (r) => r.fulfill({ status: 500, contentType: "application/json", body: JSON.stringify({ error: "internal" }) })),
  });
  try {
    const pic = await jpeg(page, 1200, 800, 5);
    await page.locator(".up-add input[type=file]").setInputFiles(file("refused.jpg", pic));
    await page.locator(".up-row.is-note").waitFor({ timeout: 90_000 });
    assert.ok((await rowText(page)).includes(tx("admin.media.up_sizes_store", { name: "refused.jpg" })));
    assert.equal(await page.locator(".up-row").count(), 1, "one message per file");
    assert.equal(variantPosts(requests), 1, "the first failure stops the rest");
    assert.deepEqual(variantsOf("refused.jpg"), []);
    assert.equal(await page.locator(".media .tile", { hasText: "refused.jpg" }).count(), 1);
    assert.ok(logged.some((l) => /storing the .* size of refused.jpg failed: internal \(500\)/.test(l)));
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("two files at once: both originals are stored while the first encodes, and both get their sizes", async () => {
  const { context, page, problems } = await open();
  try {
    const a = await jpeg(page, 1000, 700, 6);
    const b = await jpeg(page, 1000, 700, 7);
    await page.locator(".up-add input[type=file]").setInputFiles([file("two-a.jpg", a), file("two-b.jpg", b)]);
    await page.locator(".media .tile", { hasText: "two-a.jpg" }).waitFor();
    await page.locator(".media .tile", { hasText: "two-b.jpg" }).waitFor();
    assert.ok((await page.locator(".up-row").count()) >= 1, "sizes are still being made when both tiles are there");
    await rowsGone(page);
    for (const name of ["two-a.jpg", "two-b.jpg"]) assert.deepEqual(kinds(variantsOf(name)), wanted([480, 960]), name);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("encoding is outside the upload pool: with three files the third original is stored while the first still makes its sizes", async () => {
  // Storing sizes is held until all three originals are in, so neither of the first two can leave its sizes step by itself (#221: timing made this flaky).
  let release;
  const gate = new Promise((r) => (release = r));
  const { context, page, problems } = await open({
    setup: (c) =>
      c.route("**/api/v1/media/*/variants*", async (route) => {
        await gate;
        await route.continue().catch(() => {});
      }),
  });
  try {
    const a = await jpeg(page, 3000, 2000, 8);
    const b = await jpeg(page, 600, 400, 9);
    const c = await jpeg(page, 600, 400, 10);
    await page.locator(".up-add input[type=file]").setInputFiles([file("three-a.jpg", a), file("three-b.jpg", b), file("three-c.jpg", c)]);
    for (const name of ["three-a.jpg", "three-b.jpg", "three-c.jpg"]) await page.locator(".media .tile", { hasText: name }).waitFor();
    // Both held files sit in their sizes step: had encoding kept their two pool slots, the third could never have started.
    for (const name of ["three-a.jpg", "three-b.jpg"]) await page.locator(".up-row", { hasText: name }).locator(".up-state", { hasText: /Making sizes|Saving sizes/ }).waitFor();
    release();
    await rowsGone(page);
    for (const name of ["three-a.jpg", "three-b.jpg", "three-c.jpg"]) assert.ok(variantsOf(name).length > 0, name);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a 409 on the width (the slot is taken) counts as stored: no message", async () => {
  const { context, page, problems, requests } = await open({
    setup: (c) => c.route("**/api/v1/media/*/variants*", (r) => r.fulfill({ status: 409, contentType: "application/json", body: JSON.stringify({ error: "store.conflict", field: "width" }) })),
  });
  try {
    const pic = await jpeg(page, 1200, 800, 11);
    await page.locator(".up-add input[type=file]").setInputFiles(file("taken.jpg", pic));
    await rowsGone(page);
    // 1200 wide: 480, 960 and its own width (#159), in two formats.
    assert.equal(variantPosts(requests), 6, "every size was tried");
    assert.equal(await page.locator(".up-row").count(), 0, "no message");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("leaving the screen while the sizes are made: the message comes as a toast", async () => {
  const { context, page, problems } = await open({
    setup: (c) => c.route("**/api/v1/media/*/variants*", (r) => r.fulfill({ status: 500, contentType: "application/json", body: JSON.stringify({ error: "internal" }) })),
  });
  try {
    const pic = await jpeg(page, 3000, 2000, 12);
    await page.locator(".up-add input[type=file]").setInputFiles(file("leaving.jpg", pic));
    await page.locator(".up-row .up-state", { hasText: /Making sizes/ }).waitFor();
    await page.locator('a[href="/admin/"]').first().click();
    await page.locator(".media").waitFor({ state: "detached" });
    await page.locator(".toast", { hasText: tx("admin.media.up_sizes_store", { name: "leaving.jpg" }) }).waitFor({ timeout: 90_000 });
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("Cancel after some sizes are stored does not say there are none", async () => {
  let held;
  const { context, page, problems, requests } = await open({
    setup: (c) => {
      let n = 0;
      return c.route("**/api/v1/media/*/variants*", (r) => (++n === 1 ? r.continue() : (held = r)));
    },
  });
  try {
    const pic = await jpeg(page, 1200, 800, 13);
    await page.locator(".up-add input[type=file]").setInputFiles(file("half.jpg", pic));
    await page.waitForFunction(() => /Saving sizes 1 of/.test(document.querySelector(".up-state")?.textContent ?? ""), null, { timeout: 90_000 });
    await page.locator(".up-row").getByRole("button", { name: tx("admin.media.up_cancel") }).click();
    await page.locator(".up-row.is-note").waitFor();
    const text = await rowText(page);
    assert.ok(text.includes(tx("admin.media.up_sizes_some", { name: "half.jpg" })), text);
    assert.ok(!text.includes("without smaller sizes"));
    assert.equal(variantsOf("half.jpg").length, 1, "the stored size stays");
    assert.equal(variantPosts(requests), 2, "nothing after the cancel");
    await held?.abort();
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a PNG with an EXIF turn: Chrome turns it in every mode, so the library refuses it before any size is made", async () => {
  const { context, page, problems, logged, requests } = await open();
  try {
    const b64 = await page.evaluate(async () => {
      const c = new OffscreenCanvas(1200, 800);
      c.getContext("2d").fillRect(0, 0, 600, 400);
      const bytes = new Uint8Array(await (await c.convertToBlob({ type: "image/png" })).arrayBuffer());
      return btoa(String.fromCharCode(...bytes));
    });
    const plain = Buffer.from(b64, "base64");
    // An eXIf chunk (orientation 6, a quarter turn) right after IHDR.
    const tiff = Buffer.from("4d4d002a00000008000101120003000000010006000000000000", "hex");
    const head = Buffer.alloc(8);
    head.writeUInt32BE(tiff.length);
    head.write("eXIf", 4, "latin1");
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(Buffer.concat([head.subarray(4), tiff])));
    const at = 8 + 8 + 13 + 4; // signature, then the IHDR chunk
    const turned = Buffer.concat([plain.subarray(0, at), head, tiff, crc, plain.subarray(at)]);
    // Evidence: Chrome turns this PNG with "from-image" and also with "none", so the encoder cannot
    // get the header's order back, and the upload's own size check (browser size vs IHDR) refuses it.
    const sizes = await page.evaluate(async (bytes) => {
      const blob = new Blob([new Uint8Array(bytes)], { type: "image/png" });
      const out = {};
      for (const mode of ["from-image", "none"]) {
        const b = await createImageBitmap(blob, { imageOrientation: mode });
        out[mode] = [b.width, b.height];
      }
      return out;
    }, [...turned]);
    assert.deepEqual(sizes, { "from-image": [800, 1200], none: [800, 1200] });
    await page.locator(".up-add input[type=file]").setInputFiles({ name: "turned.png", mimeType: "image/png", buffer: turned });
    await page.locator(".up-row.is-err").waitFor();
    assert.ok((await rowText(page)).includes(tx("admin.media.up_bad_size", { name: "turned.png" })));
    assert.equal(w.query("SELECT COUNT(*) AS n FROM media WHERE r2_key LIKE '%/turned.png'")[0].n, 0, "nothing stored");
    assert.equal(encodeFetches(requests), 0);
    assert.ok(logged.length > 0, "the refusal is logged");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});
