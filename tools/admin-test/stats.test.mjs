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

// The screen's minute timer must not keep this process alive.
const setIntervalReal = globalThis.setInterval;
globalThis.setInterval = (f, ms) => {
  const timer = setIntervalReal(f, ms);
  timer.unref?.();
  return timer;
};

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
    if (kv) out[`${section}.${kv[1]}`] = JSON.parse(`"${kv[2]}"`);
    const pl = /^(\w+) = \{ (.+) \}$/.exec(line);
    if (pl) for (const f of pl[2].matchAll(/(\w+) = "((?:[^"\\]|\\.)*)"/g)) out[`${section}.${pl[1]}.${f[1]}`] = JSON.parse(`"${f[2]}"`);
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
  channel: [bucket("search", 80), bucket("direct", 40)], ref: [bucket("www.google.com", 50), { key: "(other)", views: 5, visitors: null }], utm_source: [], utm_medium: [], utm_campaign: [bucket("launch", 9)],
  country: [bucket("VN", 70)], device: [bucket("phone", 60)], os: [], browser: [], lang: [], search: [bucket("rss", 3)], search_zero: [], feed: [{ key: "Feedly", fetches: 12, subscribers: 30 }],
});
const days = () => [6, 5, 4, 3, 2, 1].map((n) => ({ day: ymd(Date.now() - n * DAY), visitors: 50, views: 80, final: true }));
const todayRow = () => ({ day: ymd(Date.now()), visitors: 30, views: 40, final: false });
/** What the today-only read answers: one open day and the readers of the last 5 minutes. */
const todayReport = (o = {}) => report({ days: [todayRow()], totals: totals({ visitors: 30, views: 40 }), posts: [], live: { visitors_5m: 3 }, estimate: true, ...o });
const report = (o = {}) => ({
  plugin_on: true, connected: true, from: ymd(Date.now() - 6 * DAY), to: ymd(Date.now() - DAY), prev_from: ymd(Date.now() - 12 * DAY), prev_to: ymd(Date.now() - 7 * DAY),
  totals: totals(), prev_totals: totals({ visitors: 100, views: 250, reached_100: 30, engaged_ms_median: 100_000 }), days: days(),
  posts: [{ id: 7, title: "Seven", views: 90, visitors: 60, depth_views: 80, reached_100: 40 }, { id: 8, title: null, views: 20, visitors: 15, depth_views: 0, reached_100: 0 }],
  breakdowns: breakdowns(), live: null, approximate: false, estimate: false, pending_days: [], unrecorded_days: [], prev_pending_days: [], prev_unrecorded_days: [], error: null, ...o,
});
const postReport = (o = {}) => ({
  plugin_on: true, connected: true, from: ymd(Date.now() - 6 * DAY), to: ymd(Date.now() - DAY), prev_from: ymd(Date.now() - 12 * DAY), prev_to: ymd(Date.now() - 7 * DAY),
  post: { id: 7, title: "Seven" }, totals: totals(), prev_totals: totals(), days: days(), breakdowns: { channel: [bucket("search", 80)], ref: [], country: [], device: [] },
  detail_since: ymd(Date.now() - 30 * DAY), approximate: false, estimate: false, pending_days: [], unrecorded_days: [], prev_pending_days: [], prev_unrecorded_days: [], error: null, ...o,
});

/** Answers the range read with `answer` and the today-only read (from = to) with `today`; a function answers by path. */
const fakeApi = (answer, today = ok(todayReport())) => {
  const paths = [];
  const call = async (method, path) => {
    paths.push(path);
    const q = new URLSearchParams(path.split("?")[1]);
    if (q.get("from") === q.get("to")) return typeof today === "function" ? today(path) : today;
    return typeof answer === "function" ? answer(path) : answer;
  };
  return { paths, call };
};
const ok = (value) => ({ ok: true, value });

function mount(api, { url = "/admin/stats", owner = true, post, every } = {}) {
  history.replaceState(null, "", url);
  document.body.replaceChildren();
  const box = document.createElement("div");
  document.body.append(box);
  m.screen.mountStats(box, api, { owner, post, every });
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
  assert.equal(m.query.statsPath("7d", now), "/api/v1/stats?from=2026-11-27&to=2026-12-02");
  assert.equal(m.query.statsPath("90d", now, 5), "/api/v1/stats/posts/5?from=2026-09-05&to=2026-12-02");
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
  assert.equal(site.days.length, 29, "30 days ending today: 29 finished days, today is read apart");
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

test("totals and the change against the days before render; the range ends yesterday and today is a separate read", async () => {
  const api = fakeApi(ok(report()));
  const box = mount(api);
  await wait();
  assert.equal(api.paths.length, 2, "the complete days, and today");
  const [main, today] = api.paths;
  assert.equal(main, m.query.statsPath("7d", Date.now()));
  assert.equal(today, m.query.todayPath(Date.now()));
  assert.ok(main.endsWith(`to=${ymd(Date.now() - DAY)}`), "no incomplete day in the totals");
  const figs = [...box.querySelectorAll(".st-fig")].map(text);
  assert.equal(figs.length, 4);
  assert.match(figs[0], /Visitors 120 .*\+20% vs the days before/);
  assert.match(figs[1], /Views 200 .*\u221220% vs the days before/);
  assert.match(figs[2], /Read to the end 30% .*\+10 pts vs the days before/, "45 of 150 now, 30 of 150 before");
  assert.match(figs[3], /Reading time 2 min 5 s .*\+25% vs the days before/);
  assert.equal(box.querySelector(".st-fig").closest("[class*=card]"), null, "plain figures, not boxes");
  assert.equal(text(box.querySelector(".stats-page > p")), `${m.query.spanLabel(ymd(Date.now() - 6 * DAY), ymd(Date.now()), "en")} \u00B7 vs ${m.query.spanLabel(ymd(Date.now() - 12 * DAY), ymd(Date.now() - 7 * DAY), "en")}`.replace(/\s+/g, " "));
  assert.ok(text(box.querySelector(".st-notes")).includes("Totals and changes count complete days only."));
  assert.ok(text(box).includes("3 readers in the last 5 minutes"), "the live count");
  assert.ok(/Days run on UTC; today began at \S+/.test(text(box)), "UTC said once, with the local time");
  assert.ok(text(box).includes("Today so far: 40 views, 30 readers"));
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

test("honest labels: today, approximate, depth measured, pending and unrecorded days, a failed live read", async () => {
  const day = ymd(Date.now() - 2 * DAY);
  const box = mount(fakeApi(ok(report({ approximate: true, pending_days: [day], unrecorded_days: [day], error: "stats.sql_failed" }))));
  await wait();
  const t = text(box);
  assert.ok(t.includes("Today so far") && t.includes("not in the totals"));
  assert.ok(t.includes("approximate"));
  assert.ok(t.includes("measured for 75% of views"), "150 of 200");
  assert.ok(t.includes("1 day is not counted yet and left out"));
  assert.ok(t.includes("1 day has no record"));
  assert.ok(t.includes("stats.sql_failed"));
  const noToday = mount(fakeApi(ok(report()), { ok: false, error: { code: "internal", status: 500 } }));
  await wait();
  assert.ok(!text(noToday).includes("Today so far"), "no today line when today could not be read");
  assert.ok(text(noToday).includes("internal"), "and it says so");
  assert.equal(noToday.querySelector(".st-live").hidden, true);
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
  assert.equal(bars.children.length, 7, "six complete days and today: exactly the 7-day window");
  assert.equal(bars.getAttribute("tabindex"), "0", "the chart is one focus stop");
  const table = box.querySelector("#st-days").parentElement.querySelector(".sr table");
  assert.ok(table.querySelector("caption"), "a caption");
  const rows = [...table.querySelectorAll("tbody tr")].map(text);
  assert.equal(rows.length, 7);
  assert.ok(rows[0].includes("80") && rows[0].includes("50"));
  assert.ok(rows[6].includes("estimate, final tomorrow") && rows[6].includes("40"), "today is marked in the text too");
  assert.ok(bars.children[6].classList.contains("open") && !bars.children[0].classList.contains("open"));
  assert.ok(text(box).includes("Dashed bar: today (estimate)"), "a legend line, so today is not told by colour alone");
  for (const id of ["channel", "ref", "utm_campaign", "country", "device", "search", "feed"]) {
    const sec = box.querySelector(`#st-b-${id}`).parentElement;
    assert.ok(sec.querySelector("table th[scope=col]"), `${id} has column headers`);
  }
  assert.ok(text(box.querySelector("#st-b-search_zero").parentElement).includes("Nothing in this range"));
});

test("the chart is read with the keyboard: arrows walk the days and the readout says each in words", async () => {
  const box = mount(fakeApi(ok(report())));
  await wait();
  const chart = box.querySelector(".st-days");
  const readout = box.querySelector(".st-readout");
  assert.equal(readout.getAttribute("aria-live"), "polite");
  const press = (key) => chart.dispatchEvent(new win.KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  press("ArrowLeft");
  assert.ok(text(readout).includes("40 views, 30 readers") && text(readout).includes("estimate"), "the last day is today");
  press("ArrowLeft");
  assert.ok(text(readout).includes("80 views, 50 readers") && !text(readout).includes("estimate"));
  press("Home");
  assert.ok(chart.children[0].classList.contains("read"));
  press("End");
  assert.ok(chart.children[6].classList.contains("read") && !chart.children[0].classList.contains("read"));
  chart.children[2].dispatchEvent(new win.Event("pointerenter"));
  assert.ok(chart.children[2].classList.contains("read"), "hovering a bar reads it too");
  assert.ok(text(readout).includes("80 views"));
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
  assert.equal(owner.querySelector(".st-fig"), null);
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

test("nothing in either period: the controls stay; the empty state only at the widest range", async () => {
  const zero = totals({ visitors: 0, views: 0, depth_views: 0, reached_25: 0, reached_50: 0, reached_75: 0, reached_100: 0, engaged_ms_median: null });
  const none = report({ totals: zero, prev_totals: zero, days: days().map((d) => ({ ...d, views: 0, visitors: 0 })), posts: [] });
  const quiet = fakeApi(ok(none), ok(todayReport({ days: [{ ...todayRow(), views: 0, visitors: 0 }], live: null })));
  const week = mount(quiet);
  await wait();
  assert.ok(week.querySelector(".seg") && text(week).includes("Nothing in this range"), "a picker and one line");
  assert.equal(week.querySelector(".st-fig"), null, "no zero figures");
  assert.equal(text(week).includes("No visits counted yet"), false, "a longer range may have views");
  const wide = mount(fakeApi(ok(none), ok(todayReport({ days: [{ ...todayRow(), views: 0, visitors: 0 }], live: null }))), { url: "/admin/stats?range=90d" });
  await wait();
  assert.ok(text(wide).includes("No visits counted yet") && wide.querySelector(".seg"), "nothing in 90 days: the empty state, picker still there");
});

test("a quiet week after a busy one is not the empty state: the figures show their drop", async () => {
  const zero = totals({ visitors: 0, views: 0, depth_views: 0, reached_25: 0, reached_50: 0, reached_75: 0, reached_100: 0, engaged_ms_median: null });
  const box = mount(fakeApi(ok(report({ totals: zero, prev_totals: totals(), days: days().map((d) => ({ ...d, views: 0, visitors: 0 })) }))), { url: "/admin/stats?range=30d" });
  await wait();
  assert.equal(text(box).includes("No visits counted yet"), false);
  assert.match(text(box.querySelector(".st-fig")), /Visitors 0 .*\u2212100% vs the days before/);
  assert.ok(box.querySelector(".seg"));
});

test("like with like: at 00:30 UTC with flat traffic the figures say no change", async () => {
  const realNow = Date.now;
  const at = Date.UTC(2026, 11, 4, 0, 30);
  Date.now = () => at;
  try {
    const day = (n) => ymd(at - n * DAY);
    // Yesterday is not summarised yet (the nightly run is at 00:20 to 01:29): the API leaves it out of the totals.
    const answer = (path) => {
      const q = new URLSearchParams(path.split("?")[1]);
      const from = Date.parse(q.get("from"));
      const to = Date.parse(q.get("to"));
      const n = (to - from) / DAY + 1;
      const rows = Array.from({ length: n }, (_, i) => ({ day: ymd(from + i * DAY), visitors: 70, views: 100, final: true }));
      const pending = q.get("to") === day(1) ? [day(1)] : [];
      const counted = rows.filter((r) => !pending.includes(r.day)).length;
      const sum = (k) => totals({ views: 100 * k, visitors: 70 * k });
      return ok(report({ from: q.get("from"), to: q.get("to"), days: rows, totals: sum(counted), prev_totals: sum(n), pending_days: pending, estimate: false }));
    };
    const api = fakeApi(answer);
    const box = mount(api);
    await wait();
    assert.equal(api.paths.filter((p) => !(new URLSearchParams(p.split("?")[1]).get("from") === new URLSearchParams(p.split("?")[1]).get("to"))).length, 2, "asked again, ending before the day still pending");
    const figs = [...box.querySelectorAll(".st-fig")].map(text);
    assert.match(figs[1], /Views 500 .*No change vs the days before/, figs[1]);
    assert.match(figs[0], /Visitors 350 .*No change/);
    assert.ok(text(box.querySelector(".stats-page > p")).startsWith(m.query.spanLabel(day(6), day(0), "en").replace(/\s+/g, " ")), text(box.querySelector(".stats-page > p")));
    assert.ok(text(box.querySelector(".st-notes")).includes("1 day is not counted yet and left out"), "and says what was left out");
  } finally {
    Date.now = realNow;
  }
});

test("the back link keeps the range", async () => {
  const box = mount(fakeApi(ok(postReport())), { url: "/admin/stats/posts/7?range=30d", post: 7 });
  await wait();
  assert.equal(box.querySelector(".st-post a").getAttribute("href"), "/admin/stats?range=30d");
  const gone = mount(fakeApi({ ok: false, error: { code: "post.not_found", status: 404 } }), { url: "/admin/stats/posts/99?range=90d", post: 99 });
  await wait();
  assert.equal(gone.querySelector("a.btn").getAttribute("href"), "/admin/stats?range=90d");
});

test("the live count asks again every minute, announces only a change, and stops when the screen has left", async () => {
  let readers = 3;
  const api = fakeApi(ok(report()), () => ok(todayReport({ live: { visitors_5m: readers } })));
  const box = mount(api, { every: 25 });
  await wait();
  const live = box.querySelector(".st-live");
  assert.equal(live.getAttribute("aria-live"), "polite");
  assert.ok(text(live).includes("3 readers"));
  const text0 = live.lastChild;
  const before = api.paths.length;
  await new Promise((r) => setTimeout(r, 120));
  assert.ok(api.paths.length > before, "asked again");
  assert.equal(live.lastChild, text0, "the same number writes nothing, so nothing is announced");
  readers = 5;
  await new Promise((r) => setTimeout(r, 120));
  assert.ok(text(live).includes("5 readers"), "a new number shows");
  document.body.replaceChildren();
  await new Promise((r) => setTimeout(r, 80));
  const after = api.paths.length;
  await new Promise((r) => setTimeout(r, 150));
  assert.equal(api.paths.length, after, "no timer left behind once the screen is gone");
});

test("the live count does not ask while the tab is hidden or the browser is offline", async () => {
  const api = fakeApi(ok(report()));
  const box = mount(api, { every: 25 });
  await wait();
  const n = api.paths.length;
  Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
  await new Promise((r) => setTimeout(r, 120));
  assert.equal(api.paths.length, n, "hidden: no request");
  Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
  Object.defineProperty(navigator, "onLine", { value: false, configurable: true });
  await new Promise((r) => setTimeout(r, 120));
  assert.equal(api.paths.length, n, "offline: no request");
  Object.defineProperty(navigator, "onLine", { value: true, configurable: true });
  document.body.replaceChildren();
  await new Promise((r) => setTimeout(r, 80));
  assert.ok(box);
});

test("a row whose readers are not counted separately says so in words, with a note", async () => {
  const box = mount(fakeApi(ok(report())));
  await wait();
  const row = [...box.querySelectorAll("#st-b-ref ~ div tbody tr, #st-b-ref + .st-list tbody tr")].map(text).find((r) => r.includes("Everything else"));
  assert.ok(row.includes("not counted separately"), row);
  assert.ok(text(box.querySelector("#st-b-ref").parentElement).includes("means readers are not counted separately"));
  assert.ok(!text(box.querySelector("#st-b-channel").parentElement).includes("not counted separately"), "no note where every row has readers");
});

test("every live post row is the same kind of link; only a deleted post is plain text", async () => {
  const box = mount(fakeApi(ok(report({ posts: [{ id: 1, title: "Short", views: 5, visitors: 4, depth_views: 4, reached_100: 1 }, { id: 2, title: "A very long post title ".repeat(8), views: 4, visitors: 3, depth_views: 3, reached_100: 1 }, { id: 3, title: null, views: 1, visitors: 1, depth_views: 0, reached_100: 0 }] }))));
  await wait();
  const links = [...box.querySelectorAll("#st-posts ~ table tbody a")];
  assert.equal(links.length, 2);
  for (const a of links) assert.ok(a.classList.contains("st-link") && a.firstChild.tagName === "SPAN", "the text node the underline is drawn on is the span");
  assert.equal(box.querySelectorAll("#st-posts ~ table tbody .st-gone").length, 1);
});

test("loading, then an error with Try again, then offline", async () => {
  const a = fakeApi(ok(report()));
  const waiting = [];
  a.call = (method, path) => new Promise((r) => waiting.push(() => r(ok(path.includes("posts") ? postReport() : new URLSearchParams(path.split("?")[1]).get("from") === new URLSearchParams(path.split("?")[1]).get("to") ? ok(todayReport()).value : report()))));
  const box = mount(a);
  assert.ok(box.querySelector('[aria-busy="true"]'), "loading rows while the answer is on its way");
  waiting.forEach((f) => f());
  await wait();
  assert.equal(box.querySelector('[aria-busy="true"]'), null);

  let n = 0;
  const bad = fakeApi(() => (n++ === 0 ? { ok: false, error: { code: "internal", status: 500 } } : ok(report())));
  const failed = mount(bad);
  await wait();
  assert.ok(failed.querySelector("[role=alert]") && !text(failed).includes("internal"), "plain words only: the code is in the console log, not the message");
  [...failed.querySelectorAll("button")].find((b) => text(b) === "Try again").click();
  await wait();
  assert.ok(failed.querySelector(".st-fig"), "after Try again the numbers show");

  const offline = mount(fakeApi({ ok: false, error: { code: "network", status: 0 } }));
  await wait();
  assert.ok(text(offline).includes("Can't reach the blog"));
});

test("every state is reachable in the mock, for an owner and a writer", async () => {
  const states = {
    "": (b) => b.querySelector(".st-fig"),
    "stats=off": (b) => text(b).includes("Stats is switched off"),
    "stats=unconnected": (b) => text(b).includes("One step left"),
    "stats=empty": (b) => text(b).includes("Nothing in this range") && b.querySelector(".seg"),
    "stats=empty&range=90d": (b) => text(b).includes("No visits counted yet") && b.querySelector(".seg"),
    "mock=empty": (b) => text(b).includes("Nothing in this range"),
    "stats=quiet": (b) => text(b).includes("Nothing in this range"),
    "stats=quiet&range=90d": (b) => b.querySelector(".st-fig"),
    "stats=error": (b) => b.querySelector("[role=alert]"),
    "mock=error": (b) => b.querySelector("[role=alert]"),
    "stats=offline": (b) => text(b).includes("Can't reach the blog"),
    "mock=offline": (b) => text(b).includes("Can't reach the blog"),
    "stats=approx": (b) => text(b).includes("approximate"),
    "stats=gaps": (b) => text(b).includes("not counted yet and left out") && text(b).includes("no record"),
    "role=writer": (b) => b.querySelector(".st-fig"),
  };
  for (const [qs, shown] of Object.entries(states)) {
    const box = mount(mockApi(qs), { owner: !qs.includes("writer"), url: qs.includes("range=90d") ? "/admin/stats?range=90d" : "/admin/stats" });
    await wait();
    // The mock answers after 250 ms, and "gaps" asks twice in a row.
    await new Promise((r) => setTimeout(r, 400));
    assert.ok(shown(box), `state ${qs || "default"}: ${text(box).slice(0, 600)}`);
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

test("the head is numbers first: only the span line sits above the figures; every note is one line at the foot", async () => {
  const day = ymd(Date.now() - 2 * DAY);
  const box = mount(fakeApi(ok(report({ approximate: true, pending_days: [day], unrecorded_days: [day], error: "stats.sql_failed" }))));
  await wait();
  const page = box.querySelector(".stats-page");
  const kids = [...page.children].map((c) => c.className || c.tagName);
  const figs = kids.findIndex((c) => c === "SECTION");
  assert.deepEqual(kids.slice(0, figs), ["st-bar", "hint"], "range keys and one span line, then the figures");
  assert.equal(text(page.children[1]), `${m.query.spanLabel(ymd(Date.now() - 6 * DAY), ymd(Date.now()), "en")} \u00B7 vs ${m.query.spanLabel(ymd(Date.now() - 12 * DAY), ymd(Date.now() - 7 * DAY), "en")}`.replace(/\s+/g, " "));
  const notes = page.lastElementChild;
  assert.ok(notes.classList.contains("st-notes"), "the notes are the last block");
  assert.ok(notes.children.length >= 6 && [...notes.children].every((p) => p.tagName === "P"));
  assert.ok(!text(page.children[1]).includes("UTC") && !text(page.children[1]).includes("estimate"));
});

test("pending days from both answers are reported and left out of the like-with-like figures, not counted as 0", async () => {
  const realNow = Date.now;
  const at = Date.UTC(2026, 11, 4, 12, 0);
  Date.now = () => at;
  try {
    const d = (n) => ymd(at - n * DAY);
    // d-1 is pending in the first read; the second read (d-6 .. d-2) finds d-6 pending too.
    const waiting = new Set([d(1), d(6)]);
    const answer = (path) => {
      const q = new URLSearchParams(path.split("?")[1]);
      const from = Date.parse(q.get("from"));
      const n = (Date.parse(q.get("to")) - from) / DAY + 1;
      const rows = Array.from({ length: n }, (_, i) => ({ day: ymd(from + i * DAY), visitors: 70, views: 100, final: true }));
      const pending = rows.map((r) => r.day).filter((x) => waiting.has(x));
      const counted = n - pending.length;
      return ok(report({ from: q.get("from"), to: q.get("to"), days: rows, totals: totals({ views: 100 * counted, visitors: 70 * counted }), prev_totals: totals({ views: 700, visitors: 490 }), pending_days: pending }));
    };
    const api = fakeApi(answer);
    const box = mount(api);
    await wait();
    const notes = text(box.querySelector(".st-notes"));
    assert.ok(notes.includes("2 days are not counted yet and left out"), notes);
    assert.ok(notes.includes(m.query.dayLabel(d(6), "en")) && notes.includes(m.query.dayLabel(d(1), "en")), "both days are named");
    assert.ok(notes.includes("changes are not shown"), "and the changes say they are not like with like");
    assert.match(text(box.querySelector(".st-fig")), /Visitors 280 .*Not compared/, "the 4 counted days, no change claimed");
    const slots = [...box.querySelector(".st-days").children].map((c) => c.className);
    assert.equal(slots.length, 7, "exactly the window: d-6 .. d-1 and today");
    assert.deepEqual([slots[0], slots[5], slots[6]], ["st-day gap", "st-day gap", "st-day open"], "d-6 and d-1 are empty hatched slots, today is open");
    const rows = [...box.querySelector("#st-days").parentElement.querySelectorAll(".sr tbody tr")].map(text);
    assert.ok(rows[0].includes("no numbers") && rows[5].includes("no numbers") && !rows[1].includes("no numbers"));
    assert.ok(text(box).includes("Hatched: no numbers for the day"), "a legend line, so the gap is not told by colour alone");
    box.querySelector(".st-days").dispatchEvent(new win.KeyboardEvent("keydown", { key: "Home", bubbles: true }));
    assert.ok(text(box.querySelector(".st-readout")).includes("no numbers"));
  } finally {
    Date.now = realNow;
  }
});

test("a tail pending day with nothing else missing keeps the change, and the dropped day is a gap slot", async () => {
  const realNow = Date.now;
  const at = Date.UTC(2026, 11, 4, 0, 30);
  Date.now = () => at;
  try {
    const answer = (path) => {
      const q = new URLSearchParams(path.split("?")[1]);
      const from = Date.parse(q.get("from"));
      const n = (Date.parse(q.get("to")) - from) / DAY + 1;
      const rows = Array.from({ length: n }, (_, i) => ({ day: ymd(from + i * DAY), visitors: 70, views: 100, final: true }));
      const pending = q.get("to") === ymd(at - DAY) ? [ymd(at - DAY)] : [];
      return ok(report({ from: q.get("from"), to: q.get("to"), days: rows, totals: totals({ views: 100 * (n - pending.length), visitors: 70 * (n - pending.length) }), prev_totals: totals({ views: 100 * (n - pending.length), visitors: 70 * (n - pending.length) }), pending_days: pending }));
    };
    const box = mount(fakeApi(answer));
    await wait();
    assert.match(text(box.querySelector(".st-fig")), /No change/);
    assert.ok(!text(box.querySelector(".st-notes")).includes("changes are not shown"));
    assert.equal(box.querySelector(".st-days .gap")?.className, "st-day gap", "yesterday is drawn as a gap, not skipped");
  } finally {
    Date.now = realNow;
  }
});

test("the percent, the signs and the note on an open day come from the locale, so vi can word them", async () => {
  const keys = ["admin.stats.pct", "admin.stats.sign_plus", "admin.stats.sign_minus", "admin.stats.with_note"];
  const vi = locale("vi");
  for (const k of keys) assert.ok(k in en && k in vi, k);
  assert.equal(en["admin.stats.sign_minus"], "\u2212{n}");
});

test("a day with no record inside the range, or missing days before it, say the change is not like with like", async () => {
  const unrecorded = ymd(Date.now() - 3 * DAY);
  const a = mount(fakeApi(ok(report({ unrecorded_days: [unrecorded] }))));
  await wait();
  assert.match(text(a.querySelector(".st-fig")), /Not compared/);
  assert.ok(text(a.querySelector(".st-notes")).includes("changes are not shown"));
  const slots = [...a.querySelector(".st-days").children].map((c) => c.className);
  assert.equal(slots[3], "st-day gap", "an unrecorded day is an empty slot, not a bar of 0");
  const prev = ymd(Date.now() - 9 * DAY);
  const b = mount(fakeApi(ok(report({ prev_unrecorded_days: [prev] }))));
  await wait();
  assert.match(text(b.querySelector(".st-fig")), /Not compared/, "a previous period with a lost day is not compared as if it were whole");
  const notes = text(b.querySelector(".st-notes"));
  assert.ok(notes.includes("1 day before the range has no numbers") && notes.includes(m.query.dayLabel(prev, "en")), notes);
  const none = mount(fakeApi(ok(report({ prev_unrecorded_days: [prev], prev_totals: totals({ visitors: 0, views: 0, depth_views: 0, reached_100: 0, engaged_ms_median: null }) }))));
  await wait();
  assert.match(text(none.querySelector(".st-fig")), /Nothing from before to compare/, "with nothing before at all, that is what it says");
});

test("the window is the selected days ending today: the chart and the header agree, vi writes day/month", async () => {
  const box = mount(fakeApi(ok(report())));
  await wait();
  const now = Date.now();
  assert.equal(box.querySelector(".st-days").children.length, 7);
  assert.ok(text(box.querySelector(".stats-page > p")).startsWith(m.query.spanLabel(ymd(now - 6 * DAY), ymd(now), "en").replace(/\s+/g, " ")));
  assert.match(m.query.dayLabel("2026-11-28", "vi"), /^28\/11$/);
  assert.match(m.query.spanLabel("2026-11-28", "2026-12-04", "vi"), /^28\/11\s.\s4\/12$/);
});

test("a failed refresh hides the live count instead of leaving an old one", async () => {
  let fail = false;
  const today = (path) => (fail ? { ok: false, error: { code: "network", status: 0 } } : ok(todayReport()));
  const box = mount(fakeApi(ok(report()), today), { every: 30 });
  await wait();
  assert.equal(box.querySelector(".st-live").hidden, false);
  fail = true;
  await wait();
  assert.equal(box.querySelector(".st-live").hidden, true, "no stale number");
  fail = false;
  await wait();
  assert.equal(box.querySelector(".st-live").hidden, false, "and it comes back with the next good answer");
});

test("a throw while drawing shows the error state with Try again, not the skeleton for ever", async () => {
  const realError = console.error;
  console.error = () => undefined;
  try {
    const bad = report();
    bad.days = undefined;
    const box = mount(fakeApi(ok(bad)));
    await wait();
    assert.ok(box.querySelector("[role=alert] button"), text(box));
    assert.ok(!box.querySelector(".skeleton, [class*=skel]"), "the loading rows are gone");
  } finally {
    console.error = realError;
  }
});

test("a browser without Intl formatRange still gets the span", () => {
  const real = Intl.DateTimeFormat.prototype.formatRange;
  try {
    Intl.DateTimeFormat.prototype.formatRange = undefined;
    assert.equal(m.query.spanLabel("2026-11-28", "2026-12-04", "en"), "Nov 28 - Dec 4");
  } finally {
    Intl.DateTimeFormat.prototype.formatRange = real;
  }
});

test("the tables come from their own chunk into a slot below the chart: totals and chart first, then top posts and the lists", async () => {
  const box = mount(fakeApi(ok(report())));
  await wait();
  const page = box.querySelector(".stats-page");
  const kids = [...page.children].map((c) => c.className || c.tagName);
  assert.deepEqual(kids.slice(-4), ["SECTION", "st-sec", "st-detail", "st-notes"], "totals, chart, the tables' slot, the notes");
  const slot = box.querySelector(".st-detail");
  assert.ok(slot.querySelector("#st-posts") && slot.querySelector("#st-b-channel"), "top posts and the lists are in the slot");
  const post = mount(fakeApi(ok(postReport())), { url: "/admin/stats/posts/7", post: 7 });
  await wait();
  assert.ok(post.querySelector(".st-detail #st-depth") && post.querySelector(".st-detail #st-b-ref"), "a post's read-through and lists load the same way");
});
