// Settings > General's "Daily upload limit" in the system Chrome against the real Worker: the usage
// line keeps its room while it loads, so Save never moves when it arrives (any answer, either
// language, phone to desktop); and text a number field cannot read ("1e") is refused, never saved
// as an empty field (which would delete the key and bring the 2 GB default back).
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, startWorker } from "./harness.mjs";

const COOKIE = "__Host-plumblog_session";
const DAY = 86_400_000;
const T = Date.now();
const GIB = 2 ** 30;
const sq = (s) => `'${String(s).replaceAll("'", "''")}'`;
const OWNER = randomBytes(32).toString("base64url");

const text = (lang) => {
  const out = {};
  let section = "";
  for (const line of readFileSync(new URL(`../../locales/${lang}.toml`, import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) out[`${section}.${kv[1]}`] = kv[2].replaceAll('\\"', '"');
  }
  return out;
};
const LOCALES = { en: text("en"), vi: text("vi") };
const tx = (lang, key) => {
  assert.ok(LOCALES[lang][key], `locale key ${key}`);
  return LOCALES[lang][key];
};

let w, browser;
const at = (path) => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

before(async () => {
  w = await startWorker({
    // The cap is stored as 0 (uploads off): the case a lost "1e" would silently undo.
    seedSql: (url) => `
      INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T});
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES
        (${sq(createHash("sha256").update(OWNER).digest("hex"))}, 1, ${T}, ${T + 29 * DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES
        ('site_id', ${sq(JSON.stringify("site-settings-upload"))}, ${T}),
        ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T}),
        ('upload_daily_bytes', '0', ${T});`,
  });
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

/** Settings > General signed in as the owner, in `lang`, at `width`; `setup` can route requests first. */
async function open({ width = 1440, lang = "en", setup = null } = {}) {
  const context = await browser.newContext({ viewport: { width, height: 900 }, locale: "en-US", timezoneId: "UTC", isMobile: width < 768, hasTouch: width < 768 });
  await context.addCookies([
    { name: COOKIE, value: OWNER, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" },
    { name: "pb_lang", value: lang, domain: "localhost", path: "/" },
  ]);
  const page = await context.newPage();
  const problems = [];
  const writes = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => m.type() === "error" && !/status of 500|upload usage unavailable/.test(m.text()) && problems.push(`console: ${m.text()}`));
  page.on("request", (r) => r.method() !== "GET" && r.url().includes("/api/v1/settings") && writes.push(`${r.method()} ${new URL(r.url()).pathname}`));
  await setup?.(page);
  await page.goto(at("/admin/settings"));
  await page.locator("#set-upload_daily_bytes").waitFor();
  return { context, page, problems, writes };
}

const ANSWERS = {
  usage: { status: 200, body: { used_bytes: Math.round(0.4 * GIB), limit_bytes: 2 * GIB, left_bytes: Math.round(1.6 * GIB), resets_at: Date.UTC(2030, 0, 2) } },
  unavailable: { status: 500, body: { error: "internal" } },
  off: { status: 200, body: { used_bytes: 0, limit_bytes: 0, left_bytes: 0, resets_at: Date.UTC(2030, 0, 2) } },
};

test("Save does not move when today's use arrives: any answer, English and Vietnamese, 375 to 1440 px", async () => {
  for (const width of [375, 768, 1440]) {
    for (const lang of ["en", "vi"]) {
      for (const [kind, answer] of Object.entries(ANSWERS)) {
        let release;
        const held = new Promise((r) => (release = r));
        const { context, page, problems } = await open({
          width,
          lang,
          setup: (p) =>
            p.route("**/api/v1/media/usage", async (r) => {
              await held;
              await r.fulfill({ status: answer.status, contentType: "application/json", body: JSON.stringify(answer.body) });
            }),
        });
        try {
          const line = page.locator("#set-upload-usage");
          // Save sits in a bar shown only with an edit (round 2); the last field stands for everything below the line.
          const below = page.locator("form .field").last();
          assert.equal(await line.innerText(), tx(lang, "admin.settings.upload_usage_loading"), "says it is loading, in its room");
          const before = (await below.boundingBox()).y;
          release();
          await page.waitForFunction((t) => document.querySelector("#set-upload-usage").textContent !== t, tx(lang, "admin.settings.upload_usage_loading"));
          const after = (await below.boundingBox()).y;
          assert.equal(after, before, `${width} px, ${lang}, ${kind}: the form below moved by ${after - before} px ("${await line.innerText()}")`);
          assert.deepEqual(problems, []);
        } finally {
          await context.close();
        }
      }
    }
  }
});

test("typing 1e (a number field cannot read it) is refused in plain words; nothing is saved and the stored 0 stays", async () => {
  const { context, page, problems, writes } = await open();
  try {
    const cap = page.locator("#set-upload_daily_bytes");
    assert.equal(await cap.inputValue(), "0");
    await cap.click();
    await cap.press("ControlOrMeta+a");
    await cap.press("Backspace");
    await cap.pressSequentially("1e");
    assert.equal(await cap.evaluate((el) => el.validity.badInput), true, "the browser holds text it cannot read");
    await page.locator("form button[type=submit]").click();
    const err = page.locator("#set-upload_daily_bytes-err");
    await err.waitFor();
    assert.equal(await err.innerText(), tx("en", "admin.settings.err_upload_limit"));
    assert.equal(await cap.getAttribute("aria-invalid"), "true");
    await page.waitForTimeout(300);
    assert.deepEqual(writes, [], "no PUT and no DELETE");
    assert.equal(w.query("SELECT value_json FROM settings WHERE key = 'upload_daily_bytes'")[0].value_json, "0");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});
