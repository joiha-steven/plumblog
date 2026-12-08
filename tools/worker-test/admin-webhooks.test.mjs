// Settings > Webhooks in the system Chrome against the real Worker (issue #180): the owner creates
// one, sees the signing secret once, reloads (secret gone, row listed), then deletes it; a writer sees the lock and
// the webhooks API is never called.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { chromium } from "playwright-core";
import { startWorkers } from "./harness.mjs";

const sq = (v) => `'${String(v).replaceAll("'", "''")}'`;
const sha256hex = (b) => createHash("sha256").update(b).digest("hex");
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

/** A page that records page errors, CSP violations and console errors other than refused calls. */
async function watchedPage(browser) {
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
  await context.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (e) => console.error(`CSPVIOLATION ${e.violatedDirective} ${e.blockedURI}`));
  });
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e}`));
  page.on("console", (m) => {
    if (m.type() === "error" && !/^Failed to load resource: the server responded with a status of 40[134]/.test(m.text())) problems.push(`console: ${m.text()}`);
  });
  return { page, problems };
}

test("the owner creates a webhook, sees its secret once, and deletes it; a writer sees the lock and never calls the API", async () => {
  const T = Date.now();
  const SETUP_CODE = "setup-code-webhooks-0123456789";
  const INVITE = "invite-writer-webhooks-code";
  const at = (w, path) => `${w.url.replace("127.0.0.1", "localhost")}${path}`;
  // One at a time (harness.mjs startWorkers): concurrent cold starts on CI miss the ready window, as limit-key.test.mjs found.
  const [owner, invited] = await startWorkers([
    {
      seedSql: (url) => `INSERT INTO settings (key, value_json, updated_at) VALUES
        ('site_id', ${sq(JSON.stringify("site-webhooks-1"))}, ${T}),
        ('origin', ${sq(JSON.stringify(url.replace("127.0.0.1", "localhost")))}, ${T}),
        ('setup_code_hash', ${sq(JSON.stringify(sha256hex(SETUP_CODE)))}, ${T}),
        ('setup_code_expires_at', '${T + 86_400_000}', ${T});`,
    },
    {
      seedSql: `INSERT INTO settings (key, value_json, updated_at) VALUES ('site_id', ${sq(JSON.stringify("site-webhooks-2"))}, ${T});
        INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at)
          VALUES (1, 'boss', 'boss', 'Boss', 'owner', 'p1$1000$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA', NULL, ${T}, ${T});
        INSERT INTO invites (code_hash, role, created_by, created_at, expires_at)
          VALUES (${sq(sha256hex(INVITE))}, 'writer', 1, ${T}, ${T + 86_400_000});`,
    },
  ]);
  const browser = await chromium.launch({ channel: "chrome", headless: true });
  try {
    const o = await watchedPage(browser);
    await o.page.goto(at(owner, `/admin/setup?code=${SETUP_CODE}`));
    await o.page.getByLabel(tx("admin.auth.login")).fill("Hana");
    await o.page.getByLabel(tx("admin.auth.slug")).fill("hana");
    await o.page.getByLabel(tx("admin.auth.display_name")).fill("Hana Owner");
    await o.page.getByLabel(tx("admin.auth.password"), { exact: true }).fill("correct horse battery");
    await o.page.getByLabel(tx("admin.auth.password_repeat")).fill("correct horse battery");
    await o.page.getByRole("button", { name: tx("admin.auth.create") }).click();
    await o.page.waitForURL(/\/admin\/$/);

    await o.page.goto(at(owner, "/admin/settings/webhooks"), { waitUntil: "networkidle" });
    await o.page.getByText(tx("admin.webhooks.empty"), { exact: true }).waitFor();
    const subnav = o.page.locator("nav.subnav");
    assert.equal(await subnav.locator('a[aria-current="page"]').innerText(), tx("admin.webhooks.title"));

    // Create: an address the send policy allows, one event.
    await o.page.getByRole("button", { name: tx("admin.webhooks.add") }).click();
    await o.page.getByLabel(tx("admin.webhooks.url"), { exact: true }).fill("https://hooks.example.com/blog");
    await o.page.getByLabel(tx("admin.webhooks.event_published")).check();
    await o.page.getByRole("button", { name: tx("admin.webhooks.add_submit") }).click();
    const secret = o.page.locator("input[readonly]");
    await secret.waitFor();
    assert.match(await secret.inputValue(), /^whsec_/);
    await o.page.getByText(tx("admin.webhooks.secret_once")).waitFor();
    assert.equal(await o.page.locator(".item").count(), 1);

    // Reload: the secret is gone, the row is listed.
    await o.page.reload({ waitUntil: "networkidle" });
    await o.page.locator(".item").waitFor();
    assert.equal(await o.page.locator("input[readonly]").count(), 0);
    assert.ok(!(await o.page.content()).includes("whsec_"));
    assert.equal(await o.page.locator(".item .wh-url").innerText(), "https://hooks.example.com/blog");

    // Switch off and on again, then delete behind the confirm.
    const sw = o.page.locator(".item .sw");
    await sw.uncheck();
    await o.page.locator(".item .pk-meta", { hasText: tx("admin.webhooks.state_off") }).waitFor();
    await o.page.locator(".item .sw").check();
    await o.page.locator(".item .pk-meta", { hasText: tx("admin.webhooks.state_on") }).waitFor();
    await o.page.getByRole("button", { name: tx("admin.webhooks.delete") }).click();
    await o.page.getByRole("button", { name: tx("admin.webhooks.delete_submit") }).click();
    await o.page.getByText(tx("admin.webhooks.empty"), { exact: true }).waitFor();
    await o.page.reload({ waitUntil: "networkidle" });
    await o.page.getByText(tx("admin.webhooks.empty"), { exact: true }).waitFor();
    assert.deepEqual(o.problems, []);

    // Writer: the lock, and no request to the webhooks API.
    const w = await watchedPage(browser);
    const asked = [];
    w.page.on("request", (r) => /\/api\/v1\/webhooks/.test(r.url()) && asked.push(r.url()));
    await w.page.goto(at(invited, `/admin/invite?code=${INVITE}`));
    await w.page.getByLabel(tx("admin.auth.login")).fill("wren");
    await w.page.getByLabel(tx("admin.auth.slug")).fill("wren");
    await w.page.getByLabel(tx("admin.auth.display_name")).fill("Wren Writer");
    await w.page.getByLabel(tx("admin.auth.password"), { exact: true }).fill("writer pass phrase 1");
    await w.page.getByLabel(tx("admin.auth.password_repeat")).fill("writer pass phrase 1");
    await w.page.getByRole("button", { name: tx("admin.auth.create") }).click();
    await w.page.waitForURL(/\/admin\/$/);
    await w.page.goto(at(invited, "/admin/settings/webhooks"), { waitUntil: "networkidle" });
    await w.page.getByText(tx("admin.state.no_permission_title")).waitFor();
    assert.equal(await w.page.locator(".item").count(), 0);
    assert.deepEqual(asked, [], "a writer never calls the webhooks API");
    assert.deepEqual(w.problems, []);
  } finally {
    await browser.close();
    await Promise.all([owner.stop(), invited.stop()]);
  }
});
