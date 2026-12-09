// The owner's main menu (setting `site_menu`, and the deprecated `site_menu_tags`): written through the settings API, shown by
// the reader's header menu, through the real Worker and local D1. The same reader rules run
// over the in-memory store in crates/worker/src/pages/menu_tests.rs.
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { after, before, test } from "node:test";
import { startWorker } from "./harness.mjs";

const T = Date.now();
const DAY = 86_400_000;
const sha = (s) => createHash("sha256").update(s).digest("hex");
const TOKEN = `plb_${randomBytes(32).toString("base64url")}`;
const WRITER = randomBytes(32).toString("base64url");

let worker;
before(async () => {
  worker = await startWorker({
    seedSql: `INSERT INTO users (id, login, slug, display_name, role, password_hash, disabled_at, created_at, updated_at) VALUES
        (1, 'olga', 'olga', 'Olga', 'owner', NULL, NULL, ${T}, ${T}),
        (2, 'wren', 'wren', 'Wren', 'writer', NULL, NULL, ${T}, ${T});
      INSERT INTO api_tokens (id, user_id, name, token_hash, scope, created_at, expires_at, revoked_at) VALUES (1, 1, 'boss', '${sha(TOKEN)}', 'owner', ${T}, NULL, NULL);
      INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ('${sha(WRITER)}', 2, ${T}, ${T + DAY});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('origin', '"https://blog.test"', ${T}), ('site_languages', '["en","vi"]', ${T});
      INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '"by_lang"', ${T}) ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;`,
  });
});
after(async () => {
  await worker?.stop();
});

const page = async (path) => {
  const res = await fetch(`${worker.url}${path}`, { redirect: "manual" });
  return { status: res.status, body: await res.text() };
};
async function api(method, path, body, headers) {
  const res = await fetch(`${worker.url}/api/v1${path}`, {
    method,
    headers: { origin: worker.url, "content-type": "application/json", ...(headers ?? { authorization: `Bearer ${TOKEN}` }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await res.text();
  return { status: res.status, raw, json: raw ? JSON.parse(raw) : null };
}
const setMenu = (ids) => api("PUT", "/settings/site_menu_tags", { value: ids });
/** `[href, label, current]` of each link in the header menu's site nav; `[]` without one. */
const menu = (html) => {
  const nav = html.split('<nav class="site-nav"')[1]?.split("</nav>")[0] ?? "";
  return [...nav.matchAll(/<a href="([^"]+)"( aria-current="page")?>([^<]*)<\/a>/g)].map((m) => [m[1], m[3], Boolean(m[2])]);
};
const create = async (post) => {
  const r = await api("POST", "/posts", { markdown: "Some words here.", status: "published", published_at: T - DAY, ...post });
  assert.equal(r.status, 201, r.raw);
  return r.json;
};

let ids;
test("seed: tags with posts in en, only in vi, none, and one that will be deleted", async () => {
  const tag = async (slug, name) => (await api("POST", "/tags", { slug, name })).json.id;
  ids = {
    a: await tag("alpha", "Alpha"),
    b: await tag("beta", "Beta"),
    vi: await tag("chi-vi", "Only in Vietnamese"),
    empty: await tag("empty", "Empty"),
    gone: await tag("gone", "Gone"),
    long: await tag("long", "A tag name so long that it has to wrap inside the menu panel and never push it wider"),
  };
  await create({ lang: "en", slug: "e1", title: "E1", tags: [ids.a, ids.b, ids.gone, ids.long] });
  await create({ lang: "en", slug: "e2", title: "E2", tags: [ids.b] });
  await create({ lang: "vi", slug: "v1", title: "V1", tags: [ids.vi, ids.a] });
  await create({ lang: "en", slug: "e-draft", title: "Draft", tags: [ids.empty], status: "draft", published_at: null });
});

test("no menu until the owner sets one", async () => {
  assert.deepEqual(menu((await page("/")).body), []);
  const got = await api("GET", "/settings");
  assert.equal(got.json.settings.site_menu_tags, undefined);
});

test("the menu shows the tags in the owner's order and a change shows at once", async () => {
  assert.deepEqual(menu((await page("/")).body), []);
  assert.equal((await setMenu([ids.b, ids.a])).status, 204);
  const home = await page("/");
  assert.deepEqual(menu(home.body), [
    ["/tag/beta", "Beta", false],
    ["/tag/alpha", "Alpha", false],
  ]);
  assert.equal((await setMenu([ids.a, ids.b])).status, 204);
  assert.deepEqual(
    menu((await page("/")).body).map((m) => m[1]),
    ["Alpha", "Beta"],
    "a new order shows without waiting for the cache",
  );
  const read = await api("GET", "/settings");
  assert.deepEqual(read.json.settings.site_menu_tags, [ids.a, ids.b]);
});

test("the current tag is marked on its page", async () => {
  const tagPage = await page("/tag/beta");
  assert.equal(tagPage.status, 200);
  assert.deepEqual(menu(tagPage.body), [
    ["/tag/alpha", "Alpha", false],
    ["/tag/beta", "Beta", true],
  ]);
  assert.deepEqual(menu((await page("/e1")).body).map((m) => m[2]), [false, false], "a post page marks none");
});

test("a tag with no published post in the page's language, and a deleted tag, are left out", async () => {
  assert.equal((await setMenu([ids.empty, ids.vi, ids.gone, ids.a, 99999])).status, 204);
  assert.deepEqual(menu((await page("/")).body), [["/tag/gone", "Gone", false], ["/tag/alpha", "Alpha", false]]);
  assert.equal((await api("DELETE", `/tags/${ids.gone}`)).status, 204);
  assert.deepEqual(menu((await page("/")).body), [["/tag/alpha", "Alpha", false]]);
  assert.equal((await page("/tag/empty")).status, 404, "the skipped empty tag has no page: the menu never links a 404");
});

test("/en and /vi show their own language's tags", async () => {
  assert.equal((await setMenu([ids.vi, ids.a, ids.b])).status, 204);
  assert.deepEqual(menu((await page("/")).body), [
    ["/tag/alpha", "Alpha", false],
    ["/tag/beta", "Beta", false],
  ]);
  const vi = await page("/vi/");
  assert.equal(vi.status, 200);
  assert.deepEqual(menu(vi.body), [
    ["/vi/tag/chi-vi", "Only in Vietnamese", false],
    ["/vi/tag/alpha", "Alpha", false],
  ]);
  const viTag = await page("/vi/tag/alpha");
  assert.deepEqual(menu(viTag.body).map((m) => m[2]), [false, true]);
});

test("a long tag name is in the menu whole (the theme wraps it)", async () => {
  assert.equal((await setMenu([ids.long])).status, 204);
  const [[href, label]] = menu((await page("/")).body);
  assert.equal(href, "/tag/long");
  assert.ok(label.length > 80, label);
});

test("with multilang off every address is unprefixed and a tag used only by another language's post counts", async () => {
  assert.equal((await api("PUT", "/settings/multilang", { value: "off" })).status, 204);
  assert.equal((await setMenu([ids.vi, ids.empty, ids.a])).status, 204);
  assert.deepEqual(menu((await page("/")).body), [
    ["/tag/chi-vi", "Only in Vietnamese", false],
    ["/tag/alpha", "Alpha", false],
  ]);
  assert.equal((await page("/tag/chi-vi")).status, 200, "the menu never links a 404");
  assert.equal((await api("PUT", "/settings/multilang", { value: "by_lang" })).status, 204);
});

test("a tag name with markup is escaped in the menu, never raw", async () => {
  const name = "<img src=x onerror=alert(1)>";
  const made = await api("POST", "/tags", { slug: "xss", name });
  assert.equal(made.status, 201, "a tag name may hold any text: escaping is the reader's job");
  {
    await create({ lang: "en", slug: "xss-post", title: "XSS post", tags: [made.json.id] });
    assert.equal((await setMenu([made.json.id])).status, 204);
    const home = (await page("/")).body;
    assert.ok(home.includes("&lt;img"), "the name is shown escaped");
    assert.ok(!home.includes("<img src=x"), "no raw markup from the name");
    assert.ok(!home.includes("onerror=alert(1)>"), "no live attribute");
    assert.deepEqual(menu(home).map((m) => m[1]), ["&lt;img src=x onerror=alert(1)&gt;"]);
  }
});

test("an empty array clears the menu", async () => {
  assert.equal((await setMenu([ids.a])).status, 204);
  assert.equal(menu((await page("/")).body).length, 1);
  assert.equal((await setMenu([])).status, 204);
  assert.deepEqual(menu((await page("/")).body), []);
  assert.deepEqual((await api("GET", "/settings")).json.settings.site_menu_tags, []);
});

test("invalid values are refused with 400 and change nothing", async () => {
  assert.equal((await setMenu([ids.a])).status, 204);
  const bad = [
    [1, 2, 3, 4, 5, 6, 7],
    [ids.a, ids.a],
    ["alpha"],
    [String(ids.a)],
    [0],
    [-1],
    [1.5],
    [null],
    [true],
    [[1]],
    {},
    "alpha",
    7,
    null,
    true,
  ];
  for (const value of bad) {
    const r = await setMenu(value);
    assert.equal(r.status, 400, JSON.stringify(value) + r.raw);
    assert.equal(r.json.error, "input.invalid");
    assert.equal(r.json.field, "value");
  }
  assert.deepEqual((await api("GET", "/settings")).json.settings.site_menu_tags, [ids.a], "the old menu stands");
  assert.equal((await setMenu([1, 2, 3, 4, 5, 6])).status, 204, "six is allowed");
});

test("only the owner can set it", async () => {
  const anon = await api("PUT", "/settings/site_menu_tags", { value: [] }, {});
  assert.equal(anon.status, 403, anon.raw);
  const writer = await api("PUT", "/settings/site_menu_tags", { value: [] }, { cookie: `__Host-plumblog_session=${WRITER}` });
  assert.equal(writer.status, 403, writer.raw);
  assert.deepEqual((await api("GET", "/settings")).json.settings.site_menu_tags, [1, 2, 3, 4, 5, 6], "unchanged");
});

// `site_menu` (tags, pages and links in one ordered list) wins over `site_menu_tags` once set.
const setItems = (value) => api("PUT", "/settings/site_menu", { value });
/** Each link of the header menu's site nav, as written from `href` to its label. */
const anchors = (html) => {
  const nav = html.split('<nav class="site-nav"')[1]?.split("</nav>")[0] ?? "";
  return [...nav.matchAll(/<a (href="[^"]*"[^>]*)>([^<]*)<\/a>/g)].map((m) => `${m[1]}>${m[2]}`);
};

test("site_menu: pages, tags and links in the owner's order, in place of site_menu_tags", async () => {
  const about = await create({ lang: "en", slug: "about", title: "About me", kind: "page" });
  const r = await setItems([{ page: about.id }, { tag: ids.a }, { label: "GitHub", url: "https://github.com/x" }, { label: "Old", url: "/2019/old" }]);
  assert.equal(r.status, 204, r.raw);
  assert.deepEqual(anchors((await page("/")).body), ['href="/about">About me', 'href="/tag/alpha">Alpha', 'href="https://github.com/x" rel="noopener">GitHub', 'href="/2019/old">Old']);
  // A language without its own version of the page links the site language's.
  assert.deepEqual(anchors((await page("/vi/")).body).slice(0, 2), ['href="/about">About me', 'href="/vi/tag/alpha">Alpha']);
  assert.deepEqual(anchors((await page("/about")).body)[0], 'href="/about" aria-current="page">About me');
  // A page taken off the site drops out; the page still renders.
  assert.equal((await api("POST", `/posts/${about.id}/trash`)).status, 200);
  const home = await page("/");
  assert.equal(home.status, 200);
  assert.deepEqual(anchors(home.body), ['href="/tag/alpha">Alpha', 'href="https://github.com/x" rel="noopener">GitHub', 'href="/2019/old">Old']);
});

test("site_menu: script, data and other bad values are refused with 400 and change nothing", async () => {
  const good = [{ tag: ids.a }];
  assert.equal((await setItems(good)).status, 204);
  const nine = Array.from({ length: 9 }, (_, i) => ({ label: `L${i}`, url: `/l${i}` }));
  for (const value of [
    [{ label: "x", url: "javascript:alert(1)" }],
    [{ label: "x", url: "data:text/html,<b>x</b>" }],
    [{ label: "x", url: "//evil.test/" }],
    [{ label: "", url: "/a" }],
    [{ tag: ids.a }, { tag: ids.a }],
    [{ post: 1 }],
    nine,
    [ids.a],
    {},
  ]) {
    const r = await setItems(value);
    assert.equal(r.status, 400, JSON.stringify(value) + r.raw);
    assert.deepEqual([r.json.error, r.json.field], ["input.invalid", "value"]);
  }
  assert.deepEqual((await api("GET", "/settings")).json.settings.site_menu, good, "the old menu stands");
  const writer = await api("PUT", "/settings/site_menu", { value: [] }, { cookie: `__Host-plumblog_session=${WRITER}` });
  assert.equal(writer.status, 403, writer.raw);
});

// `site_footer_menu`: the same items plus the index pages; a write shows on the next read (the settings triggers bump the page cache).
const footer = (html) => {
  const nav = html.split('<nav class="foot-links"')[1]?.split("</nav>")[0];
  return nav === undefined ? null : [...nav.matchAll(/<a (href="[^"]*"[^>]*)>([^<]*)<\/a>/g)].map((m) => `${m[1]}>${m[2]}`);
};

test("site_footer_menu: the default, an owner's list and an empty one, each shown at once", async () => {
  const before = footer((await page("/")).body);
  assert.ok(before?.includes('href="/archive">Archive') && before.includes('href="/feed.xml">RSS'), String(before));
  const put = (value) => api("PUT", "/settings/site_footer_menu", { value });
  assert.equal((await put([{ label: "Contact", url: "/contact" }, { index: "archive" }, { tag: ids.b }])).status, 204);
  assert.deepEqual(footer((await page("/")).body), ['href="/contact">Contact', 'href="/archive">Archive', 'href="/tag/beta">Beta']);
  assert.deepEqual(footer((await page("/vi/")).body)?.slice(1), ['href="/vi/archive">L\u01b0u tr\u1eef'], "vi labels, vi lists; no vi post in beta");
  assert.equal((await put([])).status, 204);
  const home = (await page("/")).body;
  assert.equal(footer(home), null, "no empty nav");
  assert.match(home, /class="foot-credit"/, "the credit stays");
  const bad = await put([{ index: "authors" }]);
  assert.equal(bad.status, 400, bad.raw);
  assert.deepEqual((await api("GET", "/settings")).json.settings.site_footer_menu, [], "the old menu stands");
});
