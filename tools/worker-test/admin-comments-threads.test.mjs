// The Comments screen's threads view and the owner's reply (issue #621, C4a) in the system Chrome
// against the real Worker and a real local D1: switch to Threads, see the reply nested and the hidden
// parent as a stub, answer a comment (even on a post that closed comments), see the answer under its
// thread, in the address bar's view, and on the reader page. UI text comes from locales/en.toml.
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
    ('site_id', ${sq(JSON.stringify("site-comments-1"))}, ${T}),
    ('site_comments', 'true', ${T}),
    ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T});`;

let w, browser, post;
const at = (path = "") => `${w.url.replace("127.0.0.1", "localhost")}${path}`;

before(async () => {
  w = await startWorker({ seedSql: seedFor });
  const res = await fetch(w.url + "/api/v1/posts", {
    method: "POST",
    headers: { origin: at(), cookie: `${COOKIE}=${S.owner}`, "content-type": "application/json" },
    body: JSON.stringify({ lang: "en", slug: "harbour", title: "Harbour", markdown: "A quiet harbour.\n", status: "published" }),
  });
  const made = await res.json();
  assert.equal(res.status, 201, JSON.stringify(made));
  post = made.id;
  // Comments are closed on this post: readers cannot post, the owner can still answer. Ids are fixed so the thread links are plain.
  w.exec(
    `UPDATE posts SET comments_enabled = 0 WHERE id = ${post};
     INSERT INTO comments (id, post_id, parent_id, reply_to_id, author_name, body, body_html, status, created_at) VALUES
       (11, ${post}, NULL, NULL, 'Mia', 'Lovely harbour.', '<p>Lovely harbour.</p>', 'approved', ${T - 5000}),
       (12, ${post}, 11, 11, 'Kai', 'I agree, truly.', '<p>I agree, truly.</p>', 'pending', ${T - 4000}),
       (13, ${post}, NULL, NULL, 'Bot', 'Buy cheap watches.', '<p>Buy cheap watches.</p>', 'spam', ${T - 3000}),
       (14, ${post}, 13, 13, 'Zoe', 'A reply to the junk.', '<p>A reply to the junk.</p>', 'pending', ${T - 2000});
     UPDATE site SET content_version = content_version + 1;`,
  );
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

async function open(path) {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: S.owner, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => {
    if (m.type() === "error" && !/status of 404/.test(m.text())) problems.push(`console: ${m.text()} ${m.location().url}`);
  });
  await page.goto(at(path));
  return { context, page, problems };
}

const authors = (page) => page.locator(".cmt-who").allInnerTexts();

test("Threads: the reply sits under its parent, a spam parent is a stub, the choice is in the address", async () => {
  const { context, page, problems } = await open("/admin/comments");
  try {
    await page.locator(".cmt").first().waitFor();
    assert.deepEqual(await authors(page), ["Kai", "Zoe"], "the flat view: only pending, one row each");
    await page.locator(".seg button", { hasText: new RegExp(`^${tx("admin.comments.view_threads")}$`) }).click();
    await page.waitForFunction(() => document.querySelectorAll(".cmt").length === 4);
    assert.equal(new URL(page.url()).searchParams.get("view"), "threads");
    assert.deepEqual(await authors(page), ["Mia", "Kai", tx("admin.comments.hidden_title"), "Zoe"]);
    assert.deepEqual(await page.locator(".cmt").evaluateAll((rs) => rs.map((r) => r.classList.contains("cmt-nested"))), [false, true, false, true]);
    const stub = page.locator(".cmt-stub");
    assert.equal(await stub.count(), 1);
    assert.equal(await stub.locator(".cmt-hidden").innerText(), tx("admin.comments.hidden_hint"));
    assert.ok(!(await page.locator("body").innerText()).includes("Buy cheap watches"), "the hidden text never reaches the screen");
    await page.reload();
    await page.waitForFunction(() => document.querySelectorAll(".cmt").length === 4);
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("Reply: answer a comment on a post with comments closed; it is stored, shown under its thread and on the reader page", async () => {
  const { context, page, problems } = await open("/admin/comments?view=threads");
  try {
    await page.waitForFunction(() => document.querySelectorAll(".cmt").length === 4);
    const mia = page.locator(".cmt", { hasText: "Lovely harbour." });
    await mia.locator("[data-act=reply]").click();
    await mia.locator("[data-act=reply]").click();
    assert.equal(await page.locator(".cmt-reply-box").count(), 1, "one box");
    assert.equal(await page.evaluate(() => document.activeElement?.tagName), "TEXTAREA");
    await page.keyboard.type("Thank you, **Mia**.");
    await mia.locator(".cmt-reply-box .btn.primary").click();
    await page.waitForFunction(() => document.querySelectorAll(".cmt").length === 5);
    assert.equal(await page.locator(".toast").innerText(), tx("admin.comments.reply_done"));
    assert.deepEqual(await authors(page), ["Mia", "Kai", "Olga", tx("admin.comments.hidden_title"), "Zoe"], "after the last row of its thread");
    assert.equal(await page.locator(".cmt", { hasText: "Thank you" }).locator(".st", { hasText: tx("admin.comments.author") }).count(), 1);
    const row = w.query("SELECT status, parent_id, reply_to_id, author_user_id, commenter_id FROM comments WHERE author_name = 'Olga'")[0];
    assert.deepEqual(row, { status: "approved", parent_id: 11, reply_to_id: 11, author_user_id: 1, commenter_id: null });
    const html = await (await fetch(at("/harbour"))).text();
    assert.match(html, /Thank you, <strong>Mia<\/strong>\./, "shown on the reader page though comments are closed");
    // Only an approved comment can be answered.
    const kai = page.locator(".cmt", { hasText: "I agree" });
    assert.equal(await kai.locator("[data-act=reply]").count(), 0, "a pending comment has no Reply");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});
