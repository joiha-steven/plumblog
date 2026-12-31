// Settings > Import (web/admin/src/importer/): what the screen says is so, and what it does while nobody presses anything.
import assert from "node:assert/strict";
import { test } from "node:test";
import { OLD, blog, category, post, tag } from "./import-blog.mjs";
import { DAY, HEAD, NOW } from "./import-world.mjs";
import { begun, flip, leaves, m, screen, timers, until, win } from "./importer-help.mjs";

const many = (n) => blog(Array.from({ length: n }, (_, i) => post(i + 1)));
const MIXED = blog([post(1), post(2, { status: "draft", title: "Half" }), post(3, { status: "private", title: "Diary" })]);
const focused = () => document.activeElement?.textContent;
const status = (w) => w.box.querySelector(".imp > [role=status]").textContent;
const leave = (w) => w.box.replaceChildren();
const toasts = () => [...document.querySelectorAll(".toast")].map((x) => x.textContent);
/** Stops the run by the owner once `n` posts are there. */
const stopAt = async (w, n) => {
  w.site.after = () => void (w.site.posts.length === n && w.s.stop());
  await begun(w);
  await w.phase("paused");
  w.site.after = null;
};
/** Every request fails once `n` posts are there, until `back()`. */
const offlineAt = (w, n) => {
  let off = false;
  w.site.before = () => (off ? "lost" : undefined);
  w.site.after = () => void (w.site.posts.length === n && (off = true));
  return () => ((off = false), (w.site.after = null));
};

// --- before the run ---

test("a switch turned off is still off after a look at another page", async (t) => {
  const w = await screen(t, { text: MIXED });
  void w.s.choose(w.file);
  await w.at("preview");
  flip("drafts", false);
  leave(w);
  w.show();
  assert.equal(document.getElementById("imp-keep-drafts").checked, false);
  assert.ok(w.button("Import 1 post or page"));
});

for (const [where, cut] of [
  ["in the header", (s) => s.slice(0, s.indexOf("<item>") - 40)],
  ["right after the header", (s) => s.slice(0, s.indexOf("<item>"))],
  ["in the first post", (s) => s.slice(0, s.indexOf("<item>") + 200)],
])
  test(`half a download, cut ${where}: says to export it again`, async (t) => {
    const w = await screen(t, { text: cut(many(3)) });
    void w.s.choose(w.file);
    await until(() => w.box.querySelector("[role=alert]")?.textContent, "a word on it");
    assert.match(w.box.querySelector("[role=alert]").textContent, /not complete.*Export your blog again/);
    assert.doesNotMatch(w.text(), /progress/);
  });

test("everything new is switched off: says so, not that the file has nothing new", async (t) => {
  const w = await screen(t, { text: blog([post(1, { status: "draft" }), post(2, { status: "private" })]) });
  void w.s.choose(w.file);
  await w.at("preview");
  flip("drafts", false);
  assert.match(w.text(), /switched off: 2 drafts/);
  assert.doesNotMatch(w.text(), /nothing new/);
  flip("drafts", true);
  assert.ok(w.button("Import 2 posts and pages"));
});

test("another tab began meanwhile: its import is shown, nothing is started", async (t) => {
  const w = await screen(t, { text: MIXED });
  void w.s.choose(w.file);
  await w.at("preview");
  flip("drafts", false);
  const b = w.session();
  w.site.after = () => void (w.site.posts.length === 1 && b.stop());
  await b.choose(w.file);
  void b.start();
  await until(() => b.stage.at === "run" && b.stage.now.phase === "paused", "the other tab");
  w.site.after = null;
  w.locks.drop();
  w.press("Import 1 post or page");
  await w.at("choose");
  await w.sees("started in another tab");
  await w.sees("unfinished import: 1 of 3 done");
  assert.equal(w.site.posts.length, 1, "nothing was sent");
});

test("the choices come before the button", async (t) => {
  const w = await screen(t, { text: MIXED });
  void w.s.choose(w.file);
  await w.at("preview");
  const go = w.button("Import 3 posts and pages");
  const box = document.getElementById("imp-keep-drafts");
  assert.ok(box.compareDocumentPosition(go) & 4);
});

test("a file dropped on the screen is read; the page listens once, and not after it is left", async (t) => {
  const ours = new Set();
  const add = document.addEventListener.bind(document);
  const remove = document.removeEventListener.bind(document);
  t.after(() => ((document.addEventListener = add), (document.removeEventListener = remove)));
  document.addEventListener = (what, f) => (what === "drop" && ours.add(f), add(what, f));
  document.removeEventListener = (what, f) => (what === "drop" && ours.delete(f), remove(what, f));
  const w = await screen(t, { text: MIXED });
  const drop = (types, files) => {
    const e = new win.Event("drop", { bubbles: true, cancelable: true });
    Object.defineProperty(e, "dataTransfer", { value: { types, files } });
    w.box.dispatchEvent(e);
    return e.defaultPrevented;
  };
  assert.equal(ours.size, 1);
  assert.equal(drop(["text/plain"], []), false);
  assert.equal(drop(["Files"], [w.file]), true, "the browser must not open the file");
  await w.at("preview");
  assert.equal(ours.size, 0);
  for (let i = 0; i < 3; i++) {
    w.press("Choose another file");
    await w.at("choose");
    assert.equal(ours.size, 1);
    void w.s.choose(w.file);
    await w.at("preview");
  }
  assert.equal(ours.size, 0);
});

// --- focus and what is read out ---

test("each step takes the focus to its heading, and tells how it stands", async (t) => {
  const w = await screen(t, { text: many(30) });
  assert.ok(!w.box.contains(document.activeElement), "arriving takes no focus");
  w.button("Choose file").focus();
  const steps = [];
  w.s.onChange(() => steps.at(-1)?.[0] !== w.s.stage.at && steps.push([w.s.stage.at, focused()]));
  void w.s.choose(w.file);
  await w.at("preview");
  assert.deepEqual(steps.map(([at]) => at), ["reading", "preview"]);
  assert.match(steps[0][1], /Looking at your blog|Reading the file/);
  assert.equal(focused(), "Before you start");
  const said = [];
  w.s.onChange(() => said.at(-1) !== status(w) && said.push(status(w)));
  w.site.after = () => void (w.site.posts.length === 10 && w.s.stop());
  w.button("Import 30 posts and pages").focus();
  w.press("Import 30 posts and pages");
  await until(() => w.button("Stop"));
  assert.equal(focused(), "Importing");
  w.button("Stop").focus();
  await w.phase("paused");
  assert.equal(focused(), "Resume", "the button in the place of the one pressed");
  assert.match(status(w), /^Import paused. Stopped. Press Resume.*9 of 30|10 of 30/);
  w.site.after = null;
  w.press("Resume");
  await w.at("end");
  assert.equal(focused(), "Import finished");
  const tenths = [...new Set(said.filter((x) => /^[\d,]+ of 30$/.test(x)))];
  assert.ok(tenths.length >= 5 && tenths.length <= 10, `each tenth, not each post: ${said.join(" | ")}`);
});

test("start over from the first step: the focus stays there, and it is said", async (t) => {
  const w = await screen(t, { text: many(4) });
  await stopAt(w, 2);
  w.locks.drop();
  w.s = w.session();
  leave(w);
  w.show();
  await w.sees("unfinished import: 2 of 4 done");
  w.button("Start over").focus();
  w.press("Start over");
  [...document.querySelectorAll(".confirm .btn")].at(-1).click();
  await until(() => w.button("Choose file"));
  assert.equal(document.activeElement.tagName, "H3");
  assert.match(status(w), /unfinished import is forgotten/);
});

// --- going on by itself ---

test("the day's limit ends by a timer; one that comes early is set again", async (t) => {
  const held = timers(t);
  const w = await screen(t, { text: many(4) });
  let n = 0;
  w.site.before = (_n, method, path) => (method === "POST" && path === "/api/v1/posts" && ++n === 3 ? { ok: false, error: { code: "store.daily_limit", status: 503 } } : undefined);
  await begun(w);
  await w.phase("paused");
  const end = Math.ceil((NOW + 1) / DAY) * DAY;
  // The clock was put back a little while it slept.
  w.clock.at = end - 5000;
  held.pop().fire();
  assert.equal(w.s.stage.now.phase, "paused");
  assert.equal(held.length, 1, "set again");
  assert.equal(held[0].ms, 5000);
  w.clock.at = end;
  held.pop().fire();
  await w.at("end");
  assert.equal(w.site.posts.length, 4);
});

test("offline while the browser thinks it is online: tries again, less and less often, and says it once", async (t) => {
  const held = timers(t);
  const w = await screen(t, { text: many(6) });
  const back = offlineAt(w, 2);
  await begun(w);
  await w.at("run");
  leave(w);
  await w.phase("paused");
  const told = await until(() => document.querySelector(".toast"));
  const gaps = [];
  const seen = new Set();
  w.s.onChange(() => seen.add(w.s.stage.now?.phase));
  for (let i = 0; i < 7; i++) {
    await until(() => held.length === 1, "the next try");
    const before = w.site.asked.length;
    gaps.push(held[0].ms);
    held.pop().fire();
    await until(() => w.site.asked.length > before && w.s.run.progress().phase === "paused", "a try");
  }
  assert.deepEqual([...seen], ["paused"], "a try that fails changes nothing on the screen");
  assert.equal(document.querySelector(".toast"), told, "said once");
  assert.ok(gaps.every((ms, i) => i === 0 || ms >= gaps[i - 1]), gaps.join());
  assert.ok(gaps[0] <= 60_000 && gaps[1] > gaps[0] && gaps.at(-1) <= 10 * 60_000 && gaps.at(-1) === gaps.at(-2), gaps.join());
  back();
  held.pop().fire();
  await w.at("end");
  assert.equal(w.site.posts.length, 6);
});

// --- elsewhere in the admin ---

test("finished or stopped while the owner is elsewhere: one note, and none for their own pause", async (t) => {
  const w = await screen(t, { text: many(6) });
  await stopAt(w, 2);
  leave(w);
  assert.deepEqual(toasts(), []);
  let n = 0;
  w.site.before = (_n, method, path) => (method === "POST" && path === "/api/v1/posts" && ++n === 2 ? { ok: false, error: { code: "auth.forbidden", status: 403 } } : undefined);
  w.s.goOn();
  await w.phase("paused");
  await until(() => toasts().length);
  assert.equal(toasts().length, 1);
  assert.match(toasts()[0], /Import paused/);
  assert.equal(document.querySelector(".toast a").getAttribute("href"), "/admin/settings/import");
  document.querySelector(".toast").remove();
  w.s.goOn();
  await w.at("end");
  await until(() => toasts().length);
  assert.match(toasts().join(), /^Import finished/);
});

// --- signing out ---

/** The sign-out of the account menu; `answer`: what the blog says to it. */
async function signOut(t, answer) {
  const anchor = document.createElement("button");
  document.body.append(anchor);
  t.after(() => anchor.remove());
  const calls = [];
  globalThis.localStorage ??= win.localStorage;
  const gone = [];
  Object.defineProperty(globalThis, "location", { value: { assign: (to) => gone.push(to), origin: "http://localhost" }, configurable: true, writable: true });
  t.after(() => Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true }));
  m.signOutFlow({ anchor, api: { call: async (...a) => (calls.push(a), answer()) }, me: { id: 1, login: "a", role: "owner" } });
  await until(() => document.querySelector(".confirm"));
  return { calls, gone, asks: document.querySelector(".confirm").textContent, yes: () => [...document.querySelectorAll(".confirm .btn")].at(-1).click() };
}
const refused = () => ({ ok: false, error: { code: "network", status: 0 } });

test("signing out while it runs asks, pauses, lets the page go; when it fails the run goes on", async (t) => {
  const w = await screen(t, { text: many(400) });
  await begun(w);
  await until(() => w.site.posts.length > 5);
  let answer;
  const out = await signOut(t, () => new Promise((r) => (answer = r)));
  assert.match(out.asks, /An import is running/);
  assert.equal(out.calls.length, 0, "not before it is confirmed");
  assert.equal(leaves(), false);
  out.yes();
  await until(() => answer);
  assert.equal(leaves(), true, "asked once, here");
  await w.phase("paused");
  const n = w.site.posts.length;
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(w.site.posts.length, n, "nothing more is sent");
  answer(refused());
  await until(() => w.site.posts.length > n, "the run to go on");
  assert.equal(leaves(), false);
  await w.at("end");
});

test("signing out does not start a run its owner had paused", async (t) => {
  const w = await screen(t, { text: many(6) });
  await stopAt(w, 2);
  const out = await signOut(t, async () => refused());
  out.yes();
  await until(() => document.querySelector(".toast"));
  await until(() => !leaves(), "the page to be held again");
  await new Promise((r) => setTimeout(r, 20));
  assert.equal(w.site.posts.length, 2);
  assert.equal(w.s.stage.now.code, "asked");
});

test("signing out with the list not kept: asks first, and no title stays on the page", async (t) => {
  const w = await screen(t, { text: MIXED });
  await begun(w);
  await w.at("end");
  document.querySelector(".imp-grp").open = true;
  document.querySelector(".imp-grp").dispatchEvent(new win.Event("toggle"));
  assert.match(w.text(), /Diary/);
  const out = await signOut(t, async () => ({ ok: true, value: undefined }));
  assert.match(out.asks, /not saved yet/);
  assert.equal(out.calls.length, 0);
  out.yes();
  await until(() => out.gone.length);
  assert.deepEqual(out.gone, ["/admin/signin"]);
  assert.doesNotMatch(document.body.textContent, /Diary|Half/);
  assert.equal(leaves(), true);
});

// --- the end ---

const NOTED = blog(
  [post(1, { link: `${OLD}/2020/01/s1/`, terms: [["category", "fold"], ["post_tag", "fold"]] }), post(2)],
  { head: category(3, "fold", "Folds") + tag(4, "fold", "Paper folds") },
);

test("notes of the whole blog are at the end and in the list, also after the tab was closed", async (t) => {
  for (const reopened of [false, true]) {
    const w = await screen(t, { text: NOTED });
    const wide = [];
    if (reopened) {
      await stopAt(w, 1);
      w.locks.drop();
      w.s = w.session();
      leave(w);
      w.show();
      await w.sees("unfinished import");
      void w.s.choose(w.file);
    } else await begun(w);
    await w.at("end");
    assert.doesNotMatch(w.text(), /Everything/);
    assert.match(w.text(), /Extras left behind/);
    for (const s of w.s.stage.report.sections) wide.push(...s.lines.map((l) => l.title));
    assert.ok(wide.includes("Paper folds"), wide.join());
    assert.match(m.report.table(w.s.stage.end, true), /"Paper folds","","[^"]*became one tag/);
  }
});

test("the end knows of comments and of a file that was cut", () => {
  const item = { index: 1, issues: [], outcome: { as: "created", code: "", post: 5, status: "published", slug: "a" } };
  const end = (issues, own = []) => ({ items: [{ ...item, issues: own }], rest: { issues, skipped: [] }, titles: new Map([[1, "A"]]), cleared: true });
  const c = (count) => ({ code: "comments", what: "", count });
  assert.equal(m.report.endReport(end([c(3)], [c(2)])).comments, 5);
  assert.match(m.report.table(end([c(3)], [c(2)]), true), /5 comments stay on the old site/);
  const cut = end([{ code: "truncated", what: "", count: 1 }]);
  assert.equal(m.report.endReport(cut).cut, true);
  assert.deepEqual(m.report.endReport(cut).sections, []);
  assert.match(m.report.table(cut, false), /stops before its end/);
});

test("'Everything came over' only when it did", async (t) => {
  for (const [text, says] of [
    [many(2), /Everything you chose came over/],
    [many(2).replace("</item>", "<wp:comment><wp:comment_id>1</wp:comment_id><wp:comment_approved>1</wp:comment_approved><wp:comment_type>comment</wp:comment_type></wp:comment></item>"), /1 comment stays on the old site/],
    [many(3).slice(0, many(3).lastIndexOf("<item>") + 60), /stops before its end/],
  ]) {
    const w = await screen(t, { text });
    await begun(w);
    await w.at("end");
    assert.match(w.text(), says);
    if (!/chose/.test(says.source)) assert.doesNotMatch(w.text(), /Everything/);
  }
});

test("the file and the run are let go of at the end", async (t) => {
  const w = await screen(t, { text: many(2) });
  await begun(w);
  await w.at("end");
  const held = Object.values(w.s).filter((v) => v === w.file || (v && typeof v === "object" && Object.values(v).includes(w.file)));
  assert.deepEqual(held, []);
  assert.equal(w.s.run, null);
});
