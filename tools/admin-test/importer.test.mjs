// Settings > Import (web/admin/src/importer/): each step, each way a run stops, and what the rest of the admin sees.
import assert from "node:assert/strict";
import { test } from "node:test";
import { AHEAD, blog, post } from "./import-blog.mjs";
import { DAY, HEAD, NOW } from "./import-world.mjs";
import { fileOf } from "./import-help.mjs";
import { begun, leaves, m, nav, screen, until, win } from "./importer-help.mjs";

const EVIL = '<img src=x onerror="boom()">';
const ITEMS = [
  post(1, { title: EVIL, body: "Words" }),
  post(2, { type: "page", title: "About" }),
  post(3, { status: "draft", title: "Half" }),
  post(4, { status: "future", date: AHEAD }),
  post(5, { status: "private", title: "Diary" }),
  post(6, { type: "nav_menu_item" }),
  post(7, { type: "product", title: "Mug" }),
];
const TEXT = blog(ITEMS, { head: HEAD });
const many = (n) => blog(Array.from({ length: n }, (_, i) => post(i + 1)));
const groupsOf = () => [...document.querySelectorAll(".imp-grp")].map((d) => [d.querySelector("summary").textContent, d]);
const open = (name) => {
  const d = groupsOf().find(([text]) => text.startsWith(name))?.[1];
  assert.ok(d, `no group ${name}: ${groupsOf().map(([x]) => x)}`);
  d.open = true;
  d.dispatchEvent(new win.Event("toggle"));
  return d.textContent;
};
/** Answers once with `code`, on the n-th post sent. */
const breakAt = (w, n, error) => {
  let seen = 0;
  w.site.before = (_n, method, path) => (method === "POST" && path === "/api/v1/posts" && ++seen === n ? { ok: false, error } : undefined);
};

test("choose, look, import, read what needs a look", async (t) => {
  const w = await screen(t, { text: TEXT });
  w.site.add({ slug: "mine" });
  assert.match(w.text(), /Tools > Export/);
  assert.match(w.text(), /never uploaded/);
  void w.s.choose(w.file);
  await w.at("preview");
  assert.match(w.text(), /Nothing has been written yet. The 1 post on your blog now stays as it is/);
  assert.match(w.text(), /2 posts \u00b7 1 page \u00b7 2 drafts/);
  assert.equal(w.site.made.length, 0, "nothing is written before the button");
  assert.match(w.text(), /1 item that is not a post/);
  assert.match(open("Left out"), /Mug.*product/);
  assert.match(open("Changed to drafts"), /not public.*DiaryWas private/);
  assert.equal(document.querySelector("img"), null);
  assert.equal(leaves(), true, "nothing to lose yet");
  w.press("Import 5 posts and pages");
  await w.at("end");
  assert.match(w.text(), /5 posts and pages made \u00b7 1 left out/);
  assert.equal(w.site.posts.length, 6);
  assert.ok([...document.querySelectorAll(".btn.primary")].some((a) => a.textContent === "See your posts" && a.getAttribute("href") === "/admin/"));
  assert.match(open("Changed to drafts"), /Diary/);
  assert.equal(document.querySelector("img"), null, "a title from the file is text");
  assert.ok(w.givenBack());
  assert.equal(m.importLive(), null);
  // The list is lost with the tab until it is taken along.
  assert.equal(leaves(), false);
  w.press("Copy list");
  await until(() => nav.copied);
  assert.match(nav.copied, /^Title\tResult/);
  assert.equal(leaves(), true);
});

test("a switch leaves posts out of the count and of the blog", async (t) => {
  const w = await screen(t, { text: TEXT });
  void w.s.choose(w.file);
  await w.at("preview");
  const box = document.getElementById("imp-keep-drafts");
  box.focus();
  box.checked = false;
  box.dispatchEvent(new win.Event("change"));
  assert.ok(w.button("Import 3 posts and pages"));
  assert.equal(document.activeElement, box, "the switch keeps the keyboard");
  w.press("Import 3 posts and pages");
  await w.at("end");
  assert.deepEqual(w.site.posts.map((p) => p.status).sort(), ["published", "published", "scheduled"]);
});

test("days and webhooks are told only when they matter", async (t) => {
  const w = await screen(t, { text: many(3) });
  void w.s.choose(w.file);
  await w.at("preview");
  assert.doesNotMatch(w.text(), /free plan|webhooks/);
  const big = await screen(t, { text: many(1500) });
  big.webhooks = [{ enabled: true, events: ["post.published"] }, { enabled: false, events: ["post.published"] }];
  void big.s.choose(big.file);
  await big.at("preview");
  assert.match(big.text(), /free plan limits.*about 2 days/);
  assert.match(big.text(), /Your webhooks will get 1,500 messages/);
  const paid = await screen(t, { text: many(1500) });
  paid.settings.cloudflare_plan = "paid";
  void paid.s.choose(paid.file);
  await paid.at("preview");
  assert.doesNotMatch(paid.text(), /plan limits/);
});

test("a file in another language is said before anything is written", async (t) => {
  const text = blog(ITEMS, { head: HEAD }).replace("<channel>", "<channel><language>vi</language>");
  const w = await screen(t, { text });
  void w.s.choose(w.file);
  await w.at("preview");
  assert.match(w.text(), /old blog is in Vietnamese.*under English/);
});

for (const [name, text, says] of [
  ["not an export", "hello", /isn't a WordPress export/],
  ["an empty export", blog([]), /no posts in it/],
])
  test(`${name}: says what to do, and another file can be chosen`, async (t) => {
    const w = await screen(t);
    void w.s.choose(fileOf(text));
    await until(() => says.test(w.text()), says);
    assert.ok(w.box.querySelector("[role=alert]").textContent);
    void w.s.choose(w.file);
    await w.at("preview");
  });

test("the blog cannot be read: Try again, and nothing was planned", async (t) => {
  const w = await screen(t);
  w.refuse = { ok: false, error: { code: "network", status: 0 } };
  void w.s.choose(w.file);
  await until(() => w.button("Try again"));
  w.refuse = null;
  w.press("Try again");
  await until(() => w.button("Choose file"));
});

test("Cancel while reading goes back, and the late plan is dropped", async (t) => {
  const w = await screen(t, { text: many(300) });
  const chosen = w.s.choose(w.file);
  await w.at("reading");
  w.press("Cancel");
  await chosen;
  assert.equal(w.s.stage.at, "choose");
});

test("Stop, look elsewhere, come back, go on", async (t) => {
  const w = await screen(t, { text: many(30) });
  const list = m.settingsNav("owner", "users");
  document.body.append(list);
  const row = () => list.querySelector('[href="/admin/settings/import"]').textContent;
  assert.equal(row(), "Import");
  w.site.after = () => void (w.site.posts.length === 5 && w.s.stop());
  await begun(w);
  await w.phase("paused");
  assert.match(w.text(), /Import paused.*nothing is lost/);
  assert.equal(row(), "ImportPaused");
  assert.equal(leaves(), false);
  // Another screen, then this one again.
  w.box.replaceChildren();
  w.show();
  assert.match(w.text(), /Import paused/);
  w.site.after = () => void (w.site.posts.length === 9 && assert.match(row(), /^Import\d+ of 30$/));
  w.press("Go on");
  await w.at("end");
  assert.equal(w.site.posts.length, 30);
  assert.equal(row(), "Import");
  list.remove();
});

test("the day's limit: goes on by itself once it is over, not before", async (t) => {
  const w = await screen(t, { text: many(6) });
  breakAt(w, 3, { code: "store.daily_limit", status: 503 });
  await begun(w);
  await w.phase("paused");
  assert.match(w.text(), /That's all for today. It goes on at \d/);
  win.dispatchEvent(new win.Event("focus"));
  assert.equal(w.s.stage.now.phase, "paused", "too early");
  w.clock.at = Math.ceil((NOW + 1) / DAY) * DAY;
  win.dispatchEvent(new win.Event("focus"));
  await w.at("end");
  assert.equal(w.site.posts.length, 6);
});

test("offline: goes on with the connection; an owner's own pause does not", async (t) => {
  const w = await screen(t, { text: many(6) });
  let off = false;
  w.site.before = () => (off ? "lost" : undefined);
  w.site.after = () => void (w.site.posts.length === 2 && (off = true));
  await begun(w);
  await w.phase("paused");
  assert.match(w.text(), /You're offline/);
  w.site.after = () => void (w.site.posts.length === 4 && w.s.stop());
  off = false;
  win.dispatchEvent(new win.Event("online"));
  await until(() => w.site.posts.length === 4 && w.s.stage.now.phase === "paused");
  win.dispatchEvent(new win.Event("online"));
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(w.s.stage.now.phase, "paused");
  assert.equal(w.s.stage.now.code, "asked");
});

test("signed out while it runs: said here, the page stays, and the same person goes on", async (t) => {
  const w = await screen(t, { text: many(6) });
  breakAt(w, 3, { code: "auth.unauthenticated", status: 401 });
  await begun(w);
  await w.phase("paused");
  assert.match(w.text(), /You're signed out/);
  const link = [...document.querySelectorAll("a")].find((a) => a.textContent === "Sign in in a new tab");
  assert.equal(link.getAttribute("target"), "_blank");
  assert.equal(document.querySelector(".toast"), null, "the screen says it already");
  w.press("Go on");
  await w.at("end");
  assert.equal(w.site.posts.length, 6);
  assert.equal(w.expired, 0);
  assert.ok(w.givenBack());
});

test("someone else signs in: it stops before anything is sent", async (t) => {
  const w = await screen(t, { text: many(6) });
  breakAt(w, 3, { code: "auth.unauthenticated", status: 401 });
  await begun(w);
  await w.phase("paused");
  w.site.user = 2;
  const sent = w.site.asked.length;
  w.press("Go on");
  await w.phase("stopped");
  assert.match(w.text(), /Someone else started this import/);
  assert.deepEqual(w.site.asked.slice(sent).map(([, path]) => path), ["/api/auth/me"]);
  assert.equal(w.site.posts.length, 2);
  assert.ok(w.givenBack());
});

test("a 401 of anything else on the page while it runs is shown, and off this screen as a note", async (t) => {
  const w = await screen(t, { text: many(6) });
  w.site.after = () => void (w.site.posts.length === 2 && w.s.stop());
  await begun(w);
  await w.phase("paused");
  w.site.after = null;
  m.signIn.expired();
  assert.match(w.text(), /You're signed out/);
  assert.equal(w.expired, 0);
  w.press("Go on");
  await w.at("end");

  const v = await screen(t, { text: many(6) });
  v.site.after = () => void (v.site.posts.length === 2 && v.s.stop());
  await begun(v);
  await v.phase("paused");
  v.site.after = null;
  v.box.replaceChildren();
  m.signIn.expired();
  m.signIn.expired();
  const notes = [...document.querySelectorAll(".toast")];
  assert.equal(notes.length, 1);
  assert.equal(notes[0].querySelector("a").getAttribute("href"), "/admin/signin");
  v.show();
  assert.match(v.text(), /You're signed out/);
  v.press("Go on");
  await v.at("end");
});

test("the sign-in hook is given back after an error, a start over and an engine that throws", async (t) => {
  const w = await screen(t, { text: many(6) });
  w.idb.refuse = (_op, _key, _value, store) => (store === "items" && w.site.posts.length === 2 ? "QuotaExceededError" : undefined);
  await begun(w);
  await w.phase("stopped");
  assert.match(w.text(), /out of storage/);
  assert.ok(w.givenBack());
  w.idb.refuse = null;
  w.press("Go on");
  await w.at("end");
  assert.equal(w.site.posts.length, 6, "nothing twice");
  assert.ok(w.givenBack());

  const v = await screen(t, { text: many(3) });
  void v.s.choose(v.file);
  await v.at("preview");
  // Listeners cannot be added: what could throw between taking the hook and the run's end.
  const add = globalThis.addEventListener;
  globalThis.addEventListener = (on, f) => (on === "online" ? assert.fail("boom") : add(on, f));
  try {
    assert.throws(() => v.s.start());
  } finally {
    globalThis.addEventListener = add;
  }
  assert.ok(v.givenBack());
});

test("start over asks, forgets, and leaves the blog alone", async (t) => {
  const w = await screen(t, { text: many(6) });
  w.site.after = () => void (w.site.posts.length === 2 && w.s.stop());
  await begun(w);
  await w.phase("paused");
  w.site.after = null;
  w.press("Start over");
  assert.match(document.body.textContent, /Posts already made stay on your blog/);
  assert.equal(w.s.stage.at, "run", "not before it is confirmed");
  [...document.querySelectorAll(".confirm .btn")].at(-1).click();
  await w.at("choose");
  assert.ok(w.button("Choose file"));
  assert.equal(w.site.posts.length, 2);
  assert.ok(w.givenBack());
  assert.equal(m.importLive(), null);
  void w.s.choose(w.file);
  await w.at("preview");
  assert.ok(w.button("Import 4 posts and pages"), w.text());
});

test("the tab was closed: the same file goes on, another one is refused", async (t) => {
  const w = await screen(t, { text: many(6) });
  w.site.after = () => void (w.site.posts.length === 2 && w.s.stop());
  await begun(w);
  await w.phase("paused");
  w.site.after = null;
  w.locks.drop();
  w.s = w.session();
  w.box.replaceChildren();
  w.show();
  await w.sees("unfinished import: 2 of 6 done");
  void w.s.choose(fileOf(many(5)));
  await w.phase("stopped");
  assert.match(w.text(), /isn't the file you started with/);
  assert.ok(w.button("Start over") && w.button("Choose the same file"));
  w.s.again(w.file);
  await w.at("end");
  assert.equal(w.site.posts.length, 6);
});

test("open in another tab: says so, and offers no start over", async (t) => {
  const w = await screen(t, { text: many(3) });
  void w.locks.request("plumblog-import", {}, () => new Promise(() => undefined));
  await begun(w);
  await w.phase("stopped");
  assert.match(w.text(), /open in another tab/);
  assert.equal(w.button("Start over"), undefined);
  w.locks.drop();
  w.press("Go on");
  await w.at("end");
});

test("no storage, no secure page: told before a file is chosen or right at the start", async (t) => {
  const w = await screen(t, { text: many(3) });
  w.idb.broken = "SecurityError";
  w.s = w.session();
  w.box.replaceChildren();
  w.show();
  await w.sees("won't save anything for this site");
});

test("a run that is done has a last look: failed posts, and a list a spreadsheet can take", async (t) => {
  const text = blog([post(1, { title: "=HYPERLINK(1)" }), post(2, { title: 'Two "quoted", words' }), post(3)]);
  const w = await screen(t, { text });
  breakAt(w, 3, { code: "post.too_long", status: 400 });
  await begun(w);
  await w.at("end");
  assert.match(open("Left out"), /t3|3/);
  assert.match(w.text(), /did not take it \(post.too_long\)/);
  const csv = m.report.table(w.s.stage.end, true);
  assert.match(csv, /^\ufeff"Title","Result","To check","Address"\r\n"'=HYPERLINK\(1\)","Published"/);
  assert.match(csv, /"Two ""quoted"", words"/);
  for (const cell of ["=1", "+1", "-1", "@a", " =1"]) {
    w.s.stage.end.titles.set(0, cell);
    assert.match(m.report.table(w.s.stage.end, true), new RegExp(`\r\n"'\\${cell.trim()}"`));
  }
});

test("another file: asks while the list is not kept", async (t) => {
  const w = await screen(t, { text: TEXT });
  await begun(w);
  await w.at("end");
  w.press("Import another file");
  assert.match(document.querySelector(".confirm").textContent, /gone once you close the tab/);
  [...document.querySelectorAll(".confirm .btn")].at(-1).click();
  await w.at("choose");
});

test("signing out while it runs asks, pauses, and holds the page again when it fails", async (t) => {
  const w = await screen(t, { text: many(6) });
  w.site.after = () => void (w.site.posts.length === 2 && w.s.stop());
  await begun(w);
  await w.phase("paused");
  const anchor = document.createElement("button");
  document.body.append(anchor);
  t.after(() => anchor.remove());
  const calls = [];
  const api = { call: async (...a) => (calls.push(a), { ok: false, error: { code: "network", status: 0 } }) };
  globalThis.localStorage ??= win.localStorage;
  m.signOutFlow({ anchor, api, me: { id: 1, login: "a", role: "owner" } });
  await until(() => document.querySelector(".confirm"));
  assert.match(document.querySelector(".confirm").textContent, /An import is running/);
  assert.equal(calls.length, 0, "not before it is confirmed");
  [...document.querySelectorAll(".confirm .btn")].at(-1).click();
  await until(() => calls.length && document.querySelector(".toast"));
  await until(() => !leaves(), "the page to be held again");
});

test("a post that may be here already: a warning before, a reason after, both in the list to keep", () => {
  const note = { code: "already_unsure", what: "", count: 1 };
  const item = (index, o) => ({ index, title: `T${index}`, status: "draft", kind: "post", already: null, issues: [], redirects: [], ...o });
  const plan = m.report.planReport({ items: [item(1, { issues: [note] }), item(2, { already: 9, issues: [{ ...note, code: "already_here" }, note] })], skipped: [], issues: [], redirects: [] });
  const groups = (r) => r.sections.map((s) => [s.group, s.lines.map((l) => l.title)]);
  assert.deepEqual(groups(plan), [["double", ["T1"]], ["here", ["T2"]]]);
  const end = {
    items: [
      item(1, { outcome: { as: "created", post: 5, status: "draft", slug: "a" }, issues: [note] }),
      item(2, { outcome: { as: "skipped", code: "already_unsure" } }),
      item(3, { outcome: { as: "skipped", code: "client_id_taken" } }),
    ],
    rest: { issues: [], skipped: [] },
    titles: new Map([1, 2, 3].map((i) => [i, `T${i}`])),
  };
  const got = m.report.endReport(end);
  assert.deepEqual(groups(got), [["left", ["T2", "T3"]], ["double", ["T1"]]]);
  assert.match(got.sections[0].lines[0].why, /^Not imported: it may be the same as a post already on your blog/);
  assert.match(got.sections[0].lines[1].why, /another blog, or by this one after you changed/);
  const list = m.report.table(end, false).split("\n");
  assert.match(list[1], /T1\tDraft\tMay be here already/);
  assert.match(list[2], /T2\t.*may be the same/);
  assert.match(list[3], /T3\t.*another blog/);
});

test("facts: every page, every translation, the trash; the main language's name", async () => {
  const asked = [];
  const row = (id, lang, o = {}) => ({ id, kind: "post", slug: `p${id}`, status: "published", title: `T${id}`, published_at: 1, ...o, langs: o.langs ?? [{ id, lang }] });
  const pair = [{ id: 1, lang: "en" }, { id: 2, lang: "vi" }];
  const api = {
    call: async (_method, path) => {
      asked.push(path);
      const { pathname, searchParams: q } = new URL(path, "http://x");
      const ok = (value) => ({ ok: true, value });
      if (pathname.endsWith("settings")) return ok({ settings: { site_lang: "vi", cloudflare_plan: "paid" } });
      if (pathname.endsWith("webhooks")) return ok({ webhooks: [{ enabled: true, events: ["post.published"] }, { enabled: true, events: ["comment.created"] }] });
      if (pathname.endsWith("tags")) return ok(q.get("cursor") ? { tags: [{ id: 2, slug: "b", name: "B" }], next_cursor: null } : { tags: [{ id: 1, slug: "a", name: "A" }], next_cursor: "x" });
      if (pathname.endsWith("redirects")) return ok(q.get("cursor") ? { redirects: [{ from: "/b", to: "/2" }], next_cursor: null } : { redirects: [{ from: "/a", to: "/1" }], folders: [{ from: "/c/*", to: "/d" }], next_cursor: "x" });
      if (q.get("lang") === "vi") return ok({ posts: [row(2, "vi", { langs: pair })], next_cursor: null });
      return ok(q.get("cursor") ? { posts: [row(3, "en", { status: "trashed" })], next_cursor: null } : { posts: [row(1, "en", { langs: pair })], next_cursor: "x" });
    },
  };
  const got = await m.readFacts(api, new AbortController().signal);
  assert.ok(got.ok);
  assert.deepEqual(got.value.site.posts.map((p) => p.id).sort(), [1, 2, 3]);
  assert.equal(got.value.posts, 2, "the trash is not counted");
  assert.deepEqual([got.value.site.lang, got.value.site.plan, got.value.site.webhooks], ["vi", "paid", 1]);
  assert.equal(got.value.site.tags.length, 2);
  assert.deepEqual([got.value.site.redirects.length, got.value.site.folders.length], [2, 1]);
  assert.equal(asked.filter((p) => p.includes("lang=")).length, 1, "only the language that was missing is read again");
});

test("only an owner has the section", () => {
  for (const role of ["owner", "editor", "writer"]) assert.equal(!!m.settingsNav(role, "general").querySelector('[href="/admin/settings/import"]'), role === "owner", role);
});

test("1,000 posts with notes: drawn 50 at a time", async (t) => {
  const w = await screen(t, { text: blog(Array.from({ length: 1000 }, (_, i) => post(i + 1, { status: "private", title: `Long ${"word ".repeat(40)}${i}` }))) });
  void w.s.choose(w.file);
  await w.at("preview");
  open("Changed to drafts");
  assert.equal(document.querySelectorAll(".imp-line").length, 50);
  w.press("Load more");
  assert.equal(document.querySelectorAll(".imp-line").length, 100);
  assert.equal(document.activeElement, document.querySelectorAll(".imp-line")[50], "the keyboard goes on with the first new one");
});
