// The Comments screen (web/admin/src/comments/) in the system Chrome against the real Worker and a
// real local D1: sign in, open the screen, approve a pending comment, see it leave Pending and show on
// the post page, then the other actions, the empty state and a deleted-elsewhere row. UI text comes
// from locales/en.toml, never hard-coded here.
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

let w, browser;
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
  const post = made.id;
  // Oldest first: Mia, Noor, then a comment already approved, one spam. Raw SQL skips the store, so the content version is bumped by hand.
  w.exec(
    `UPDATE posts SET comments_enabled = 1 WHERE id = ${post};
     INSERT INTO comments (post_id, author_name, body, status, created_at) VALUES
       (${post}, 'Mia', 'Lovely harbour, thank you.', 'pending', ${T - 3000}),
       (${post}, 'Noor', 'Second pending comment.', 'pending', ${T - 2000}),
       (${post}, 'Ilse', 'Already approved words.', 'approved', ${T - 1000}),
       (${post}, 'Bot', 'Buy cheap watches.', 'spam', ${T});
     UPDATE site SET content_version = content_version + 1;`,
  );
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
});
after(async () => {
  await browser?.close();
  await w?.stop();
});

/** A page signed in as the owner; `problems` collects page errors and CSP violations. */
async function open(path = "/admin/comments") {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US", timezoneId: "UTC" });
  await context.addCookies([{ name: COOKIE, value: S.owner, domain: "localhost", path: "/", secure: true, httpOnly: true, sameSite: "Lax" }]);
  await context.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (e) => console.error(`CSPVIOLATION ${e.violatedDirective} ${e.blockedURI}`));
  });
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => {
    if (m.type() === "error" && !/status of 404/.test(m.text())) problems.push(`console: ${m.text()} ${m.location().url}`);
  });
  await page.goto(at(path));
  return { context, page, problems };
}

const tab = (page, name) => page.locator(".seg button", { hasText: new RegExp(`^${name}`) });
const authors = (page) => page.locator(".cmt-who").allInnerTexts();
const status = (name) => w.query(`SELECT status FROM comments WHERE author_name = ${sq(name)}`)[0]?.status;

test("approve a pending comment: it leaves Pending, counts and the nav badge follow, the post page shows it", async () => {
  const { context, page, problems } = await open();
  try {
    await page.locator(".cmt").first().waitFor();
    assert.deepEqual(await authors(page), ["Mia", "Noor"], "oldest first");
    assert.equal(await tab(page, tx("admin.comments.tab.pending")).locator(".n").innerText(), "2");
    assert.equal(await page.locator(".nav .count[data-pending]").innerText(), "2");
    // Content first, then the site's own screens, Stats above Settings (the phone bar shows five
    // of these, the rest under More: 2026-12-03-admin-stats-screen-and-five-key-bar). Posts'
    // status sub-items are not screens; Tags and Series sit after Pages; View blog at the foot leaves the admin.
    assert.deepEqual(
      await page.locator(".nav:not(.foot) > li > a").evaluateAll((as) => as.map((a) => a.getAttribute("href"))),
      ["/admin/", "/admin/pages", "/admin/tags", "/admin/series", "/admin/comments", "/admin/media", "/admin/stats", "/admin/settings"],
    );
    // A pending comment is not on the post page yet.
    const before = await (await fetch(at("/harbour"))).text();
    assert.ok(!before.includes("Lovely harbour"), "pending is hidden");

    await page.locator(".cmt", { hasText: "Mia" }).locator("[data-act=approved]").click();
    await page.waitForFunction(() => document.querySelectorAll(".cmt").length === 1);
    assert.deepEqual(await authors(page), ["Noor"]);
    assert.equal(await page.locator(".toast").innerText(), tx("admin.comments.done.approved"));
    assert.equal(status("Mia"), "approved");
    await page.waitForFunction(() => document.querySelector(".nav .count[data-pending]")?.textContent === "1");
    assert.equal(await tab(page, tx("admin.comments.tab.approved")).locator(".n").innerText(), "2");

    await tab(page, tx("admin.comments.tab.approved")).click();
    await page.waitForFunction(() => document.querySelectorAll(".cmt").length === 2);
    assert.equal(new URL(page.url()).searchParams.get("status"), "approved");
    assert.deepEqual((await authors(page)).sort(), ["Ilse", "Mia"]);

    const after = await (await fetch(at("/harbour"))).text();
    assert.ok(after.includes("Lovely harbour, thank you."), "the approved comment shows on the post page");
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("spam, trash and delete: each does what it says, Delete asks first, and the row leaves", async () => {
  const { context, page, problems } = await open("/admin/comments?status=spam");
  try {
    await page.locator(".cmt").first().waitFor();
    assert.deepEqual(await authors(page), ["Bot"]);
    // Spam offers Approve, Trash and Delete; Delete is behind a confirm and Cancel leaves it alone.
    const row = page.locator(".cmt", { hasText: "Bot" });
    assert.deepEqual(await row.locator(".cmt-act button").evaluateAll((b) => b.map((x) => x.dataset.act)), ["approved", "trashed", "delete"]);
    await row.locator("[data-act=delete]").click();
    await page.locator(".confirm").getByRole("button", { name: tx("admin.common.cancel") }).click();
    assert.equal(status("Bot"), "spam");
    await row.locator("[data-act=delete]").click();
    await page.locator(".confirm").getByRole("button", { name: tx("admin.comments.delete_yes") }).click();
    await page.waitForSelector(".cmt-box .empty");
    assert.equal(await page.locator(".cmt-box .empty strong").innerText(), tx("admin.comments.empty.spam"));
    assert.equal(status("Bot"), undefined, "gone for good");

    await tab(page, tx("admin.comments.tab.pending")).click();
    await page.locator(".cmt").first().waitFor();
    await page.locator(".cmt", { hasText: "Noor" }).locator("[data-act=spam]").click();
    await page.waitForSelector(".cmt-box .empty");
    assert.equal(status("Noor"), "spam");
    assert.equal(await page.locator(".toast").innerText(), tx("admin.comments.done.spam"));
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});

test("a comment removed elsewhere: the row goes and the toast says it was already gone", async () => {
  const { context, page, problems } = await open("/admin/comments?status=approved");
  try {
    await page.locator(".cmt").first().waitFor();
    w.exec("DELETE FROM comments WHERE author_name = 'Ilse'");
    await page.locator(".cmt", { hasText: "Ilse" }).locator("[data-act=trashed]").click();
    await page.waitForFunction((n) => document.querySelectorAll(".cmt").length === n, 1);
    assert.equal(await page.locator(".toast").innerText(), tx("admin.comments.already_gone"));
    assert.deepEqual(problems, []);
  } finally {
    await context.close();
  }
});
