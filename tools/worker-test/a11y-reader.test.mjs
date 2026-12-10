// Accessibility gate, reader side (issue #654): axe on the public pages of every offered Spring
// style, light and dark, at a phone and a desktop width, on the real Worker with the sample site, the
// specimen post (images, code, a table, quotes) with comments, a series and an archive year.
// Zero serious or critical violations; tools/a11y-allow.json holds exceptions (a11y-lib.mjs).
// Styles come from themes/spring/theme.toml: Book and Magazine join the run the day their `draft`
// flag goes, with no edit here.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { quietRoutes, seedSample, startWorker } from "./harness.mjs";
import { assertGate, gate, scan, smallTargets, targetGate } from "./a11y-lib.mjs";

const WIDTHS = [375, 1440];
const SCHEMES = ["light", "dark"];
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const T = Date.now();

/** The offered (not draft) choices of the theme's `style` option, in file order. */
function offeredStyles(toml) {
  const block = toml.split("[options.style]")[1]?.split(/\n\[/)[0] ?? "";
  return [...block.matchAll(/\{\s*value = "([^"]+)"[^}]*\}/g)].filter((m) => !/draft\s*=\s*true/.test(m[0])).map((m) => m[1]);
}
const STYLES = offeredStyles(readFileSync(new URL("../../themes/spring/theme.toml", import.meta.url), "utf8"));
// A parse that finds no style would scan nothing and pass.
assert.ok(STYLES.includes("writer"), `styles read from theme.toml: ${STYLES}`);

let worker, browser, pages, g;
const api = async (method, path, body) => {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { authorization: `Bearer ${TOKEN}`, origin: worker.url, "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  const json = await res.json();
  assert.ok(res.status < 300, `${path}: ${res.status} ${JSON.stringify(json)}`);
  return json;
};

before(async () => {
  worker = await startWorker();
  await seedSample(worker, { specimen: true });
  const hash = createHash("sha256").update(TOKEN).digest("hex");
  const [owner] = worker.query("SELECT id FROM users WHERE role = 'owner' LIMIT 1");
  worker.exec(`INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, ${owner.id}, 'a11y', '${hash}', 'owner', ${T}, NULL, NULL)`);
  const series = await api("POST", "/series", { slug: "orchard", title: "The Orchard", description: "Growing plums." });
  await api("POST", "/posts", { lang: "en", slug: "orchard-one", title: "Orchard one", markdown: "First.\n", status: "published", series_id: series.id, series_position: 1 });
  const [spec] = worker.query("SELECT id FROM posts WHERE slug = 'specimen'");
  const [tag] = worker.query("SELECT slug FROM tags ORDER BY slug LIMIT 1");
  const [year] = worker.query("SELECT strftime('%Y', published_at / 1000, 'unixepoch') y FROM posts WHERE status = 'published' AND published_at IS NOT NULL ORDER BY published_at DESC LIMIT 1");
  // Raw SQL skips the store, so the content version is bumped by hand. Comments: a thread with a reply.
  worker.exec(
    `INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('site_comments', 'true', 0), ('turnstile_site_key', '"1x00000000000000000000AA"', 0);
     UPDATE posts SET comments_enabled = 1 WHERE id = ${spec.id};
     INSERT INTO comments (id, post_id, author_name, body, body_html, status, created_at) VALUES (9001, ${spec.id}, 'Mia', 'Lovely.', '<p>Lovely.</p>', 'approved', ${T - 3000});
     INSERT INTO comments (post_id, parent_id, reply_to_id, author_name, body, body_html, status, created_at) VALUES (${spec.id}, 9001, 9001, 'Noor', 'Agreed.', '<p>Agreed.</p>', 'approved', ${T - 2000});
     UPDATE site SET content_version = content_version + 1;`,
  );
  pages = [
    ["home", "/", 200],
    ["post", "/specimen", 200],
    ["tag", `/tag/${tag.slug}`, 200],
    ["series", "/series/orchard", 200],
    ["search", "/search?q=plum", 200],
    ["404", "/no-such-page", 404],
    ["archive-year", `/archive/${year.y}`, 200],
  ];
  browser = quietRoutes(await chromium.launch({ channel: "chrome", headless: true }));
  g = gate("reader");
});
after(async () => {
  await browser?.close();
  await worker?.stop();
});

async function setStyle(style) {
  const res = await fetch(`${worker.url}/__option?owner=theme&id=spring&key=style`, { method: "POST", body: JSON.stringify(style) });
  assert.equal(res.status, 200, await res.text());
}

for (const style of STYLES) {
  test(`style ${style}`, async () => {
    await setStyle(style);
    for (const scheme of SCHEMES) {
      const context = await browser.newContext({ colorScheme: scheme, viewport: { width: 1440, height: 900 }, locale: "en-US", bypassCSP: true });
      // Nothing outside the local Worker: the comment form's Turnstile script has no place in a scan.
      await context.route((u) => !["127.0.0.1", "localhost"].includes(u.hostname), (r) => r.abort());
      const page = await context.newPage();
      try {
        for (const width of WIDTHS) {
          await page.setViewportSize({ width, height: 900 });
          for (const [name, path, status] of pages) {
            // Loaded again at each width: markup a script picks at render time is the one scanned.
            const res = await page.goto(`${worker.url}${path}`, { waitUntil: "load" });
            assert.equal(res.status(), status, `${path} answered ${res.status()}: a broken page is not a clean one`);
            g.add(await scan(page, name, `${style} | ${scheme} | ${width}`));
          }
        }
      } finally {
        await context.close();
      }
    }
  });
}

// The reader script policy (decision 2026-12-10-reader-script-policy): the same pages of every
// style, with the page's own CSP enforced (no bypass), raise no violation, and the post page,
// whose comment form uses Turnstile, allows its script.
test("script policy: no CSP violation on any page of any style, Turnstile allowed on the post", async () => {
  const seen = [];
  for (const style of STYLES) {
    await setStyle(style);
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: "en-US" });
    await context.route((u) => !["127.0.0.1", "localhost"].includes(u.hostname), (r) => r.abort());
    await context.addInitScript(() => {
      window.__csp = [];
      document.addEventListener("securitypolicyviolation", (e) => window.__csp.push(`${e.violatedDirective} ${e.blockedURI}`));
    });
    const page = await context.newPage();
    try {
      for (const [name, path, status] of pages) {
        const res = await page.goto(`${worker.url}${path}`, { waitUntil: "load" });
        assert.equal(res.status(), status, path);
        const csp = res.headers()["content-security-policy"] ?? "";
        assert.match(csp, /script-src 'self'/, `${style} ${name}: ${csp}`);
        assert.doesNotMatch(csp, /unsafe/, `${style} ${name}`);
        if (name === "post") assert.match(csp, /https:\/\/challenges\.cloudflare\.com/, `${style}: the comment form's Turnstile script is allowed`);
        // The form loads Turnstile when focused. The request is aborted above (no network in the
        // test); a CSP block would fire before that, so wait for the script element to settle.
        if (name === "post") {
          await page.locator("#c_body").focus();
          const el = await page.waitForSelector('script[src*="challenges.cloudflare.com"]', { state: "attached" });
          await el.evaluate((s) => new Promise((done) => { s.addEventListener("error", done); s.addEventListener("load", done); setTimeout(done, 5000); }));
        }
        for (const v of await page.evaluate(() => window.__csp)) seen.push(`${style} ${name}: ${v}`);
      }
    } finally {
      await context.close();
    }
  }
  assert.deepEqual(seen, [], "CSP violations");
});

// Touch targets (issue #654 follow-up): a finger needs 44 x 44 CSS px. A touch context makes the pages
// answer `(pointer: coarse)`; every visible link, button and field of every page of every style is
// probed (a11y-lib.mjs smallTargets). Widths: the narrowest phone, a usual one, a tablet.
const TOUCH_WIDTHS = [320, 375, 768];
test("touch targets: every reader control is at least 44px", async () => {
  const t = targetGate();
  for (const style of STYLES) {
    await setStyle(style);
    const context = await browser.newContext({ viewport: { width: 375, height: 800 }, hasTouch: true, isMobile: true, locale: "en-US", bypassCSP: true });
    await context.route((u) => !["127.0.0.1", "localhost"].includes(u.hostname), (r) => r.abort());
    const page = await context.newPage();
    try {
      for (const width of TOUCH_WIDTHS) {
        await page.setViewportSize({ width, height: 800 });
        for (const [name, path, status] of pages) {
          const res = await page.goto(`${worker.url}${path}`, { waitUntil: "load" });
          assert.equal(res.status(), status, `${path} answered ${res.status()}`);
          await t.add(page, name, `${style} | ${width}`);
        }
      }
    } finally {
      await context.close();
    }
  }
  assert.equal(t.pages(), STYLES.length * TOUCH_WIDTHS.length * pages.length, "every planned page was measured");
  assert.deepEqual(t.failures(), [], "touch targets under 44px");
});

test("canary: the touch-target check fails on a 43px button, on a hit area a neighbour covers, and passes on a 24px button with a 44px overlay", async () => {
  const page = await browser.newPage();
  const doc = (body) => `<!doctype html><html lang="en"><title>t</title><style>body{margin:40px} button{display:block;margin:0 0 60px;padding:0;border:0;position:relative} #small{width:43px;height:43px}
    #ok{width:24px;height:24px} #ok::after{content:"";position:absolute;inset:-10px}
    #cov{width:24px;height:24px} #cov::after{content:"";position:absolute;inset:-10px} #cover{position:absolute;left:0;top:0;width:100%;height:200px;pointer-events:auto;background:none} .row{position:relative;height:60px}</style><main>${body}</main>`;
    try {
    await page.setContent(doc('<button id="small">small43</button>'));
    assert.deepEqual((await smallTargets(page)).map((t) => t.text), ["small43"], "43x43 fails");
    await page.setContent(doc('<button id="ok">ok24</button>'));
    assert.deepEqual(await smallTargets(page), [], "24px with a 44px ::after passes");
    // The same button, only its overhang covered (below it, 66-76px) by a positioned neighbour: a code block over a key.
    await page.setContent(doc('<button id="cov">cov24</button><div id="cover" style="top:66px;height:10px;z-index:5"></div>'));
    assert.deepEqual((await smallTargets(page)).map((t) => t.text), ["cov24"], "a covered hit area fails");
  } finally {
    await page.close();
  }
});

test("canary: axe is live, also inside a sandboxed frame, and the gate fails on what it finds", async () => {
  const page = await browser.newPage();
  const img = '<img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=">';
  try {
    await page.setContent(`<!doctype html><html lang="en"><title>t</title><main>${img}</main>`);
    assert.ok((await scan(page, "canary", "x")).rows.some((v) => v.rule === "image-alt" && v.impact === "critical"));
    // The editor preview's shape: a sandboxed frame (opaque origin) the parent's axe cannot look into.
    const doc = (inner) => `<!doctype html><html lang="en"><title>t</title><main>${inner}</main>`;
    await page.route("http://canary.test/**", (r) => r.fulfill({ contentType: "text/html", body: r.request().url().endsWith("/inner") ? doc(img) : doc('<iframe title="p" sandbox="allow-scripts" src="/inner"></iframe>') }));
    await page.goto("http://canary.test/");
    await page.frameLocator("iframe").locator("img").waitFor({ state: "attached" });
    const found = await scan(page, "canary-frame", "x");
    assert.equal(found.frames, 1);
    assert.ok(found.rows.some((v) => v.rule === "image-alt" && v.where.includes("frame")), "the violation inside the frame is found");
    const canary = gate("reader", []);
    canary.add(found);
    assert.equal(canary.judge().ok, false, "the gate fails on it");
    // The specimen post really carries what the scan is meant to cover.
    await page.goto(`${worker.url}/specimen`);
    for (const sel of ["pre, .code", "table", "blockquote", "img", ".comments li, #comments"]) assert.ok((await page.locator(sel).count()) > 0, sel);
  } finally {
    await page.close();
  }
});

test("the gate: no serious or critical violation outside the allow file", () => {
  assertGate(g, assert, STYLES.length * SCHEMES.length * WIDTHS.length * pages.length);
});
