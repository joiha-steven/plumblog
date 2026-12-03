// The Stats screen (web/admin/src/stats/): the range in the URL, the changes it shows, every state
// (off, not connected, empty, loading, error, offline, writer), the per-post page and the text
// fallbacks of its bars, driven through the real screen with the mock and with a fake Api in a stand-in DOM.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";
import * as gen from "../../web/admin/src/api/model.gen.ts";
import { checkShape } from "../shape-check.mjs";

const win = new Window({ url: "http://localhost/admin/stats" });
for (const k of ["document", "location", "history", "Node", "HTMLElement", "requestAnimationFrame", "navigator"]) {
  Object.defineProperty(globalThis, k, { value: win[k], configurable: true, writable: true });
}

const root = new URL("../../", import.meta.url);
const { SHAPES, ...rest } = gen;
const lists = Object.fromEntries(Object.entries(rest).filter(([, v]) => Array.isArray(v)));
const check = (name, value) => checkShape(SHAPES, lists, name, value);

async function bundle(contents) {
  const out = await build({
    stdin: { contents, resolveDir: new URL("web/admin/src/", root).pathname, loader: "ts" },
    bundle: true, write: false, format: "esm", logLevel: "silent", loader: { ".txt": "text" }, define: { MOCK: "true" },
  });
  return import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);
}
// One bundle holds the screen, the mock and the text lookup, so they share one i18n state.
const m = await bundle(`
  export * as screen from "./stats/screen";
  export * as query from "./stats/query";
  export * as mock from "./api/mock";
  export { initI18n } from "./i18n";
`);

/** The English text of the admin keys: flat `key = "text"` lines and plural tables `key = { one = "..", other = ".." }`. */
function locale(lang) {
  const out = {};
  let section = "";
  for (const line of readFileSync(new URL(`locales/${lang}.toml`, root), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) out[`${section}.${kv[1]}`] = kv[2];
    const pl = /^(\w+) = \{ (.+) \}$/.exec(line);
    if (pl) for (const f of pl[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) out[`${section}.${pl[1]}.${f[1]}`] = f[2];
  }
  return out;
}
const en = locale("en");
m.initI18n({ lang: "en", langs: ["en"], site: "", nonce: "" }, { messages: en, fallback: {} });

const wait = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 20));
};
/** The words of an element, with a space between neighbouring elements as a screen reader would pause. */
const words = (n) => (n.nodeType === 3 ? n.textContent : [...n.childNodes].map(words).join(n.children.length ? " " : ""));
const text = (el) => words(el).replace(/\s+/g, " ").trim();

const DAY = 86_400_000;
const ymd = (ms) => new Date(ms).toISOString().slice(0, 10);
const totals = (o = {}) => ({ visitors: 120, views: 200, depth_views: 150, reached_25: 120, reached_50: 90, reached_75: 60, reached_100: 45, engaged_ms_median: 125_000, ...o });
const bucket = (key, views) => ({ key, views, visitors: views - 1 });
const breakdowns = () => ({
  channel: [bucket("search", 80), bucket("direct", 40)], ref: [bucket("www.google.com", 50), bucket("(other)", 5)], utm_source: [], utm_medium: [], utm_campaign: [bucket("launch", 9)],
  country: [bucket("VN", 70)], device: [bucket("phone", 60)], os: [], browser: [], lang: [], search: [bucket("rss", 3)], search_zero: [], feed: [{ key: "Feedly", fetches: 12, subscribers: 30 }],
});
const days = () => [{ day: ymd(Date.now() - DAY), visitors: 50, views: 80, final: true }, { day: ymd(Date.now()), visitors: 30, views: 40, final: false }];
const report = (o = {}) => ({
  plugin_on: true, connected: true, from: ymd(Date.now() - 6 * DAY), to: ymd(Date.now()), prev_from: ymd(Date.now() - 13 * DAY), prev_to: ymd(Date.now() - 7 * DAY),
  totals: totals(), prev_totals: totals({ visitors: 100, views: 250, reached_100: 30, engaged_ms_median: 100_000 }), days: days(),
  posts: [{ id: 7, title: "Seven", views: 90, visitors: 60, depth_views: 80, reached_100: 40 }, { id: 8, title: null, views: 20, visitors: 15, depth_views: 0, reached_100: 0 }],
  breakdowns: breakdowns(), live: { visitors_5m: 3 }, approximate: false, estimate: true, pending_days: [], unrecorded_days: [], error: null, ...o,
});
const postReport = (o = {}) => ({
  plugin_on: true, connected: true, from: ymd(Date.now() - 6 * DAY), to: ymd(Date.now()), prev_from: ymd(Date.now() - 13 * DAY), prev_to: ymd(Date.now() - 7 * DAY),
  post: { id: 7, title: "Seven" }, totals: totals(), prev_totals: totals(), days: days(), breakdowns: { channel: [bucket("search", 80)], ref: [], country: [], device: [] },
  detail_since: ymd(Date.now() - 30 * DAY), approximate: false, estimate: true, pending_days: [], unrecorded_days: [], error: null, ...o,
});

const fakeApi = (answer) => {
  const paths = [];
  return { paths, call: async (method, path) => (paths.push(path), typeof answer === "function" ? answer(path) : answer) };
};
const ok = (value) => ({ ok: true, value });

function mount(api, { url = "/admin/stats", owner = true, post } = {}) {
  history.replaceState(null, "", url);
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  m.screen.mountStats(box, api, { owner, post });
  return box;
}
const mockApi = (qs = "") => m.mock.mockApi(new URLSearchParams(qs));

// --- text and the URL ---

test("every key the screen uses is in both languages, and the nav entry too", () => {
  const vi = locale("vi");
  const keys = Object.keys(en).filter((k) => k.startsWith("admin.stats."));
  assert.ok(keys.length > 60);
  for (const k of [...keys, "admin.nav.stats"]) assert.ok(k in vi || k.replace(/\.(one|other)$/, ".other") in vi, `vi: ${k}`);
  for (const k of ["admin.stats.live", "admin.stats.note_pending", "admin.stats.note_unrecorded"]) assert.ok(`${k}.other` in vi, `vi plural ${k}`);
});

test("the range lives in the URL and asks for whole UTC days ending today", () => {
  assert.equal(m.query.rangeOf(""), "7d");
  assert.equal(m.query.rangeOf("?range=30d"), "30d");
  assert.equal(m.query.rangeOf("?range=1y"), "7d");
  const now = Date.UTC(2026, 11, 3, 23, 30);
  assert.equal(m.query.statsPath("7d", now), "/api/v1/stats?from=2026-11-27&to=2026-12-03");
  assert.equal(m.query.statsPath("90d", now, 5), "/api/v1/stats/posts/5?from=2026-09-05&to=2026-12-03");
});

test("changes against the days before: percent, same, and nothing to compare", () => {
  assert.deepEqual(m.query.change(120, 100), { kind: "pct", n: 20 });
  assert.deepEqual(m.query.change(80, 100), { kind: "pct", n: -20 });
  assert.deepEqual(m.query.change(100, 100), { kind: "same" });
  assert.deepEqual(m.query.change(0, 0), { kind: "same" });
  assert.deepEqual(m.query.change(5, 0), { kind: "none" });
  assert.deepEqual(m.query.change(null, 5), { kind: "none" });
});

// --- the mock answers in the real shape ---

test("mock: a site report and a post report match the API shapes", async () => {
  const a = mockApi();
  const site = ok_(await a.call("GET", m.query.statsPath("30d", Date.now())));
  assert.deepEqual(check("stats_report", site), []);
  assert.equal(site.days.length, 30);
  const post = ok_(await a.call("GET", m.query.statsPath("7d", Date.now(), 1)));
  assert.deepEqual(check("stats_post_report", post), []);
  const gone = await a.call("GET", m.query.statsPath("7d", Date.now(), 99));
  assert.ok(!gone.ok && gone.error.code === "post.not_found");
});
function ok_(r) {
  assert.ok(r.ok, JSON.stringify(r));
  return r.value;
}

// --- the screen ---

test("totals and the change against the days before render; the range is asked as UTC days", async () => {
  const api = fakeApi(ok(report()));
  const box = mount(api);
  await wait();
  assert.equal(api.paths.length, 1);
  assert.match(api.paths[0], /^\/api\/v1\/stats\?from=\d{4}-\d\d-\d\d&to=\d{4}-\d\d-\d\d$/);
  const cards = [...box.querySelectorAll(".st-card")].map(text);
  assert.equal(cards.length, 4);
  assert.match(cards[0], /Visitors 120 .*\+20% vs the days before/);
  assert.match(cards[1], /Views 200 .*\u221220% vs the days before/);
  assert.match(cards[2], /Read to the end 30% .*\+10 pts vs the days before/, "45 of 150 now, 30 of 150 before");
  assert.match(cards[3], /Reading time 2 min 5 s .*\+25% vs the days before/);
  assert.ok(text(box).includes("Changes compare with the 7 days before"));
  assert.ok(text(box).includes("3 readers in the last 5 minutes"), "the live count");
});

test("range keys: the chosen one is pressed and picking one moves the URL", async () => {
  const box = mount(fakeApi(ok(report())), { url: "/admin/stats?range=30d" });
  await wait();
  const keys = [...box.querySelectorAll(".seg button")];
  assert.deepEqual(keys.map(text), ["7 days", "30 days", "90 days"]);
  assert.deepEqual(keys.map((b) => b.getAttribute("aria-pressed")), ["false", "true", "false"]);
  keys[2].click();
  assert.equal(location.pathname + location.search, "/admin/stats?range=90d");
  keys[0].click();
  assert.equal(location.pathname + location.search, "/admin/stats", "7 days is the default: no query");
});

test("honest labels: estimate, approximate, depth measured, pending and unrecorded days, a failed live read", async () => {
  const day = ymd(Date.now() - 2 * DAY);
  const box = mount(fakeApi(ok(report({ approximate: true, pending_days: [day, ymd(Date.now() - DAY)], unrecorded_days: [day], error: "stats.sql_failed" }))));
  await wait();
  const t = text(box);
  assert.ok(t.includes("Today's figures are an estimate"));
  assert.ok(t.includes("approximate"));
  assert.ok(t.includes("measured for 75% of views"), "150 of 200");
  assert.ok(t.includes("2 days are not summarised yet"));
  assert.ok(t.includes("1 day has no record"));
  assert.ok(t.includes("stats.sql_failed"));
  const quiet = mount(fakeApi(ok(report({ estimate: false }))));
  await wait();
  assert.ok(!text(quiet).includes("Today's figures"), "no estimate note for a range of finished days");
});

test("top posts open the post's page; a deleted post is named and has no link", async () => {
  const box = mount(fakeApi(ok(report())), { url: "/admin/stats?range=30d" });
  await wait();
  const links = [...box.querySelectorAll(".st-link")];
  assert.equal(links.length, 1);
  assert.equal(links[0].getAttribute("href"), "/admin/stats/posts/7?range=30d");
  assert.ok(text(box.querySelector(".st-gone")).includes("Deleted post"));
  const rows = [...box.querySelectorAll("#st-posts ~ table tbody tr")].map(text);
  assert.ok(rows[0].includes("Seven") && rows[0].includes("90") && rows[0].includes("50%"), rows[0]);
  assert.ok(rows[1].endsWith("\u2013"), "no depth measured shows a dash, not 0%");
});

test("a post's page shows read-through at 25, 50, 75 and 100 percent with its numbers in words", async () => {
  const api = fakeApi(ok(postReport()));
  const box = mount(api, { url: "/admin/stats/posts/7", post: 7 });
  await wait();
  assert.match(api.paths[0], /^\/api\/v1\/stats\/posts\/7\?from=/);
  const steps = [...box.querySelectorAll(".st-step")].map(text);
  assert.deepEqual(steps, ["Reached 25% 80% (120 of 150)", "Reached 50% 60% (90 of 150)", "Reached 75% 40% (60 of 150)", "Reached 100% 30% (45 of 150)"]);
  assert.ok(box.querySelector(".st-track").getAttribute("aria-hidden") === "true", "the bars are for the eye; the words carry the numbers");
  assert.ok(text(box.querySelector(".st-title")) === "Seven");
  assert.equal(box.querySelector(".st-post a").getAttribute("href"), "/admin/stats");
  assert.ok(text(box).includes("kept from"), "how far back the sources go");
  assert.ok(box.querySelector("#st-b-channel"), "the post's breakdowns");
  assert.ok(!box.querySelector("#st-b-search"), "only channels, referrers, countries, devices");
});

test("a post with no depth measured says so instead of showing empty bars; a deleted post is not found", async () => {
  const box = mount(fakeApi(ok(postReport({ totals: totals({ depth_views: 0, reached_25: 0, reached_50: 0, reached_75: 0, reached_100: 0 }) }))), { post: 7 });
  await wait();
  assert.ok(text(box).includes("was not measured in this range"));
  assert.equal(box.querySelectorAll(".st-step").length, 0);
  const gone = mount(fakeApi({ ok: false, error: { code: "post.not_found", status: 404 } }), { post: 99 });
  await wait();
  assert.ok(text(gone).includes("That post was not found"));
  assert.equal(gone.querySelector("[role=alert]"), null, "not the generic failure");
});

test("charts have text beside them: a table of days for screen readers, tables for every list", async () => {
  const box = mount(fakeApi(ok(report())));
  await wait();
  const bars = box.querySelector(".st-days");
  assert.equal(bars.getAttribute("aria-hidden"), "true");
  assert.equal(bars.children.length, 2);
  const table = box.querySelector("#st-days").parentElement.querySelector(".sr table");
  assert.ok(table.querySelector("caption"), "a caption");
  const rows = [...table.querySelectorAll("tbody tr")].map(text);
  assert.equal(rows.length, 2);
  assert.ok(rows[0].includes("80") && rows[0].includes("50"));
  assert.ok(rows[1].includes("estimate, final tomorrow"), "today is marked in the text too");
  assert.ok(bars.children[1].classList.contains("open") && !bars.children[0].classList.contains("open"));
  for (const id of ["channel", "ref", "utm_campaign", "country", "device", "search", "feed"]) {
    const sec = box.querySelector(`#st-b-${id}`).parentElement;
    assert.ok(sec.querySelector("table th[scope=col]"), `${id} has column headers`);
  }
  assert.ok(text(box.querySelector("#st-b-search_zero").parentElement).includes("Nothing in this range"));
});

test("a bucket's key is said in words: channel, country, the rest row", async () => {
  const box = mount(fakeApi(ok(report())));
  await wait();
  const t = (id) => text(box.querySelector(`#st-b-${id}`).parentElement);
  assert.ok(t("channel").includes("Search engines") && t("channel").includes("Direct"));
  assert.ok(t("country").includes("Vietnam"));
  assert.ok(t("device").includes("Phone"));
  assert.ok(t("ref").includes("Everything else"));
  assert.ok(t("feed").includes("Feedly") && t("feed").includes("Subscribers"));
});

// --- states ---

test("plugin off: one plain line and a link to Plugins for the owner; a writer gets no link", async () => {
  const off = report({ plugin_on: false, connected: false });
  const owner = mount(fakeApi(ok(off)));
  await wait();
  assert.ok(text(owner).includes("Stats is switched off"));
  assert.equal(owner.querySelector("a.btn").getAttribute("href"), "/admin/settings/plugins");
  assert.equal(owner.querySelector(".st-card"), null);
  const writer = mount(fakeApi(ok(off)), { owner: false });
  await wait();
  assert.ok(text(writer).includes("The site owner can turn it on"));
  assert.equal(writer.querySelector("a"), null, "nothing the writer cannot open");
});

test("token missing: the one step left is the command; a writer is told to ask the owner", async () => {
  const miss = report({ connected: false });
  const owner = mount(fakeApi(ok(miss)));
  await wait();
  assert.ok(text(owner).includes("One step left"));
  assert.equal(text(owner.querySelector("code")), "blog stats connect");
  const writer = mount(fakeApi(ok(miss)), { owner: false });
  await wait();
  assert.ok(text(writer).includes("The site owner has one step left"));
  assert.equal(writer.querySelector("code"), null);
});

test("nothing counted yet: a plain empty state, no zero cards", async () => {
  const none = report({ totals: totals({ visitors: 0, views: 0, depth_views: 0, reached_25: 0, reached_50: 0, reached_75: 0, reached_100: 0, engaged_ms_median: null }), days: days().map((d) => ({ ...d, views: 0, visitors: 0 })), posts: [], live: null });
  const box = mount(fakeApi(ok(none)));
  await wait();
  assert.ok(text(box).includes("No visits counted yet"));
  assert.equal(box.querySelector(".st-card"), null);
});

test("loading, then an error with Try again, then offline", async () => {
  const a = fakeApi(ok(report()));
  let release;
  a.call = (method, path) => new Promise((r) => (release = () => r(ok(report()))));
  const box = mount(a);
  assert.ok(box.querySelector('[aria-busy="true"]'), "loading rows while the answer is on its way");
  release();
  await wait();
  assert.equal(box.querySelector('[aria-busy="true"]'), null);

  let n = 0;
  const bad = fakeApi(() => (n++ === 0 ? { ok: false, error: { code: "internal", status: 500 } } : ok(report())));
  const failed = mount(bad);
  await wait();
  assert.ok(failed.querySelector("[role=alert]") && text(failed).includes("internal"), "the code is in the plain message");
  [...failed.querySelectorAll("button")].find((b) => text(b) === "Try again").click();
  await wait();
  assert.ok(failed.querySelector(".st-card"), "after Try again the numbers show");

  const offline = mount(fakeApi({ ok: false, error: { code: "network", status: 0 } }));
  await wait();
  assert.ok(text(offline).includes("Can't reach the blog"));
});

test("every state is reachable in the mock, for an owner and a writer", async () => {
  const states = {
    "": (b) => b.querySelector(".st-card"),
    "stats=off": (b) => text(b).includes("Stats is switched off"),
    "stats=unconnected": (b) => text(b).includes("One step left"),
    "stats=empty": (b) => text(b).includes("No visits counted yet"),
    "mock=empty": (b) => text(b).includes("No visits counted yet"),
    "stats=error": (b) => b.querySelector("[role=alert]"),
    "mock=error": (b) => b.querySelector("[role=alert]"),
    "stats=offline": (b) => text(b).includes("Can't reach the blog"),
    "mock=offline": (b) => text(b).includes("Can't reach the blog"),
    "stats=approx": (b) => text(b).includes("approximate"),
    "stats=gaps": (b) => text(b).includes("not summarised yet") && text(b).includes("no record"),
    "role=writer": (b) => b.querySelector(".st-card"),
  };
  for (const [qs, shown] of Object.entries(states)) {
    const box = mount(mockApi(qs), { owner: !qs.includes("writer") });
    await wait();
    assert.ok(shown(box), `state ${qs || "default"}`);
  }
  const loading = mount(mockApi("stats=loading"));
  await wait();
  assert.ok(loading.querySelector('[aria-busy="true"]'), "stats=loading never answers");
});

test("the mock's default screen: a long title is cut by the table, the shape has every list", async () => {
  const box = mount(mockApi("range=7d"));
  await wait();
  const names = [...box.querySelectorAll("#st-posts ~ table .st-link")].map((a) => a.getAttribute("title"));
  assert.ok(names.some((n) => n.length > 100), "a very long title");
  assert.ok(names.some((n) => /[\u00C0-\u1EF9]/.test(n)), "Vietnamese text");
  assert.ok(text(box).includes("estimate"), "today is in the range");
});
