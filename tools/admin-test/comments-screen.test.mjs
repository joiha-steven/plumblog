// The Comments screen (web/admin/src/comments/screen.ts) in happy-dom against a fake Api: links in the
// text, what each failure says, offline, one request per row, and counts after a tab switch mid-request.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { build } from "esbuild";
import { Window } from "happy-dom";

const win = new Window({ url: "http://localhost/admin/comments" });
for (const k of ["document", "Node", "HTMLElement", "addEventListener", "removeEventListener", "history"]) {
  const v = typeof win[k] === "function" && !/^[A-Z]/.test(k) ? win[k].bind(win) : win[k];
  Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
}
Object.defineProperty(globalThis, "window", { value: win, configurable: true, writable: true });
Object.defineProperty(globalThis, "location", { value: win.location, configurable: true, writable: true });
Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true, writable: true });
// Layout is not computed here: the clamp toggle is measured in the browser tests.
Object.defineProperty(globalThis, "ResizeObserver", { value: class { observe() {} disconnect() {} unobserve() {} }, configurable: true, writable: true });
document.documentElement.lang = "en";
console.error = () => undefined; // failures are logged on purpose; the tests check what the person sees

const en = {};
{
  let section = "";
  for (const line of readFileSync(new URL("../../locales/en.toml", import.meta.url), "utf8").split("\n")) {
    const s = /^\[(.+)\]$/.exec(line);
    if (s) section = s[1];
    const kv = /^(\w+) = "((?:[^"\\]|\\.)*)"$/.exec(line);
    if (kv) en[`${section}.${kv[1]}`] = kv[2].replace(/\\"/g, '"');
  }
}

const root = new URL("../../", import.meta.url);
const src = (f) => new URL(`web/admin/src/${f}`, root).pathname;
const out = await build({
  stdin: {
    contents: `export { mountComments } from ${JSON.stringify(src("comments/screen.ts"))};
      export { initI18n } from ${JSON.stringify(src("i18n.ts"))};`,
    resolveDir: new URL("tools/", root).pathname,
    loader: "ts",
  },
  bundle: true,
  write: false,
  format: "esm",
  logLevel: "silent",
  nodePaths: [new URL("tools/node_modules", root).pathname],
});
const m = await import(`data:text/javascript;base64,${Buffer.from(out.outputFiles[0].text).toString("base64")}`);

const tick = () => new Promise((r) => setTimeout(r, 0));
const settle = async () => {
  for (let i = 0; i < 8; i++) await tick();
};
const row = (id, name, html = "<p>hi</p>", status = "pending") => ({ id, post_id: 1, post_title: "Post", post_url: "/post/", post_status: "published", author_name: name, body_html: html, status, created_at: 1_700_000_000_000 + id });

/** `answer(method, path)` may return a result or a promise of one; the default is success. */
function setup({ rows = [row(1, "Mia"), row(2, "Noor")], threadRows = null, commenter = { ok: true, value: { id: 7, status: "new", created_at: 1, pending: 3, bulk_max: 500 } }, counts = null, offline = false, answer = () => ({ ok: true, value: undefined }) } = {}) {
  m.initI18n({ nonce: "", site: "S", lang: "en", langs: ["en", "vi"] }, { messages: en, fallback: en });
  document.querySelector(".toast")?.remove();
  history.replaceState(null, "", "/admin/comments");
  let off = offline;
  const calls = [];
  const state = { pending: rows.length, approved: 0 };
  let countCalls = 0;
  const api = {
    call: async (method, path, body) => {
      calls.push({ method, path, body });
      // Only the first count answers: after that the local move is what shows, so a wrong move cannot hide behind a refresh.
      if (method === "GET" && path === "/api/v1/comments/counts" && ++countCalls > 1) return new Promise(() => undefined);
      if (method === "GET" && path === "/api/v1/comments/counts") return { ok: true, value: counts ?? { pending: state.pending, approved: state.approved, spam: 0, trashed: 0, cap: 1000 } };
      if (method === "GET" && path.startsWith("/api/v1/commenters/")) return commenter;
      if (method === "GET" && path.includes("view=threads")) return { ok: true, value: { comments: threadRows ?? [], next_cursor: null } };
      if (method === "GET") return { ok: true, value: { comments: path.includes("status=pending") ? rows : [], next_cursor: null } };
      return answer(method, path, body);
    },
  };
  const box = document.createElement("div");
  document.body.append(box);
  m.mountComments(box, api, { offline: () => off });
  return {
    box,
    calls,
    writes: () => calls.filter((c) => c.method !== "GET"),
    go: (v) => {
      off = v;
      win.dispatchEvent(new win.Event(v ? "offline" : "online"));
    },
  };
}
const ready = async (o) => {
  const s = setup(o);
  await settle();
  return s;
};
const act = (root, name, kind) => [...root.querySelectorAll(".cmt")].find((r) => r.querySelector(".cmt-who").textContent === name).querySelector(`[data-act=${kind}]`);
const nodes = (root) => [...root.querySelectorAll(".cmt")];
const threadRow = (id, name, extra = {}) => ({ ...row(id, name, `<p>text ${name}</p>`, "approved"), parent_id: null, reply_to_id: null, author: false, edited: false, hidden: false, thread_more: false, ...extra });
const toast = () => document.querySelector(".toast")?.textContent;
const tabs = (root) => [...root.querySelectorAll(".seg:first-child button")].map((b) => b.textContent);

test("links in a comment open in a new tab, without opener or search credit", async () => {
  const s = await ready({ rows: [row(1, "Mia", '<p>See <a href="https://example.com/x">this</a></p>')] });
  const a = s.box.querySelector(".cmt-body a");
  assert.equal(a.getAttribute("target"), "_blank");
  assert.equal(a.getAttribute("rel"), "noopener noreferrer nofollow ugc");
  // The post link opens away from the admin too.
  assert.equal(s.box.querySelector(".cmt-post a").getAttribute("target"), "_blank");
});

test("a failed action says why, keeps the row and gives the keys back", async () => {
  for (const [error, text] of [
    [{ code: "network", status: 0 }, en["admin.state.network_title"]],
    [{ code: "auth.forbidden", status: 403 }, en["admin.comments.err_forbidden"]],
    [{ code: "internal", status: 500 }, en["admin.comments.err_action"]],
  ]) {
    const s = await ready({ answer: () => ({ ok: false, error }) });
    act(s.box, "Mia", "approved").click();
    await settle();
    assert.equal(toast(), text, error.code);
    assert.equal(s.box.querySelectorAll(".cmt").length, 2, "the row stays");
    assert.equal(act(s.box, "Mia", "approved").disabled, false, "keys are back");
    assert.equal(act(s.box, "Mia", "approved").getAttribute("aria-busy"), null);
  }
});

// The pending tab's three actions share one mapper; one test each names the one that broke.
for (const kind of ["approved", "spam", "trashed"]) {
  test(`${kind}: D1's daily limit says when it resets, not a failed action`, async () => {
    const resets = Date.UTC(2026, 11, 2);
    const s = await ready({ answer: () => ({ ok: false, error: { code: "store.daily_limit", status: 503, resets_at: resets } }) });
    act(s.box, "Mia", kind)?.click();
    await settle();
    const time = new Date(resets).toLocaleTimeString("en", { hour: "numeric", minute: "2-digit" });
    assert.equal(toast(), en["admin.state.daily_limit"].replace("{time}", time));
    assert.equal(s.box.querySelectorAll(".cmt").length, 2, "the row stays");
  });
}

test("a comment that is already gone leaves the list with its own message", async () => {
  const s = await ready({ answer: () => ({ ok: false, error: { code: "store.not_found", status: 404 } }) });
  act(s.box, "Mia", "spam").click();
  await settle();
  assert.equal(toast(), en["admin.comments.already_gone"]);
  assert.deepEqual([...s.box.querySelectorAll(".cmt-who")].map((x) => x.textContent), ["Noor"]);
});

test("offline: every key is off; the keys follow the connection both ways", async () => {
  const s = await ready({ offline: true });
  const keys = () => [...s.box.querySelectorAll(".cmt-act button")];
  assert.ok(keys().length > 0 && keys().every((b) => b.disabled));
  s.go(false);
  assert.ok(keys().every((b) => !b.disabled), "back online");
  s.go(true);
  assert.ok(keys().every((b) => b.disabled), "offline again");
  assert.equal(s.writes().length, 0);
});

test("one request per row: a second press while it runs does nothing, and the row's other keys are off", async () => {
  let release;
  const s = await ready({ answer: () => new Promise((r) => (release = r)) });
  const btn = act(s.box, "Mia", "approved");
  btn.click();
  btn.click();
  act(s.box, "Mia", "trashed").click();
  assert.equal(act(s.box, "Mia", "trashed").disabled, true);
  assert.equal(act(s.box, "Noor", "trashed").disabled, false, "another row is free");
  await settle();
  assert.equal(s.writes().length, 1);
  assert.deepEqual(s.writes()[0], { method: "PUT", path: "/api/v1/comments/1/status", body: { status: "approved" } });
  release({ ok: true, value: undefined });
  await settle();
  assert.equal(toast(), en["admin.comments.done.approved"]);
  assert.equal(s.box.querySelectorAll(".cmt").length, 1);
});

test("counts move from the tab the action started on, even if the reader switched tabs meanwhile", async () => {
  let release;
  const s = await ready({ answer: () => new Promise((r) => (release = r)) });
  assert.deepEqual(tabs(s.box), ["Pending2", "Approved0", "Spam0", "Trash0"]);
  act(s.box, "Mia", "approved").click();
  await settle();
  [...s.box.querySelectorAll(".seg:first-child button")][1].click(); // Approved tab
  await settle();
  release({ ok: true, value: undefined });
  await settle();
  const after = tabs(s.box);
  assert.equal(after[0], "Pending1", "one left Pending");
  assert.equal(after[1].startsWith("Approved"), true);
});

test("a count at the server's cap shows as 999+ in the tabs and the nav badge; below it, the number", async () => {
  const nav = document.createElement("span");
  nav.className = "count";
  nav.dataset.pending = "";
  document.body.append(nav);
  const s = await ready({ counts: { pending: 1000, approved: 240, spam: 1000, trashed: 0, cap: 1000 } });
  assert.deepEqual(tabs(s.box).map((x) => x.replace(/^\D+/, "")), ["999+", "240", "999+", "0"]);
  assert.equal(nav.textContent, "999+");
  nav.remove();
});

const threadsSetup = async (threadRows, o = {}) => {
  const s = setup({ threadRows, ...o });
  await settle();
  s.box.querySelectorAll(".seg")[1].querySelectorAll("button")[1].click();
  await settle();
  return s;
};

test("the threads view asks for threads, keeps its place in the address, and draws replies under their parent", async () => {
  const s = await threadsSetup([threadRow(1, "Mia"), threadRow(2, "Plum", { parent_id: 1, reply_to_id: 1, author: true, edited: true }), threadRow(3, "Kai", { parent_id: 1, status: "pending" })]);
  assert.ok(s.calls.some((c) => c.method === "GET" && c.path.includes("view=threads") && c.path.includes("status=pending")));
  assert.equal(location.search, "?view=threads");
  const [root, reply, late] = nodes(s.box);
  assert.equal(root.classList.contains("cmt-nested"), false);
  assert.equal(reply.classList.contains("cmt-nested"), true);
  assert.equal(reply.querySelector(".cmt-post"), null, "a reply does not repeat its post");
  assert.ok(root.querySelector(".cmt-post"));
  assert.equal(reply.querySelector(".st").textContent, en["admin.comments.author"]);
  assert.ok([...reply.querySelectorAll(".row-date")].some((x) => x.textContent === en["admin.comments.edited"]));
  assert.equal(root.querySelector(".st"), null);
  assert.equal(late.querySelector("[data-act=approved]") !== null, true, "a pending reply keeps its own actions");
  assert.equal(root.querySelector("[data-act=approved]"), null, "an approved row does not offer Approve");
});

test("a hidden parent is a muted stub with no text; its reply stays under it", async () => {
  const s = await threadsSetup([threadRow(1, "Gone", { status: "spam", hidden: true, body_html: "" }), threadRow(2, "Kai", { parent_id: 1 })]);
  const [stub, reply] = nodes(s.box);
  assert.ok(stub.classList.contains("cmt-stub"));
  assert.equal(stub.querySelector(".cmt-body"), null);
  assert.equal(stub.querySelector(".cmt-hidden").textContent, en["admin.comments.hidden_hint"]);
  assert.equal(stub.querySelector(".cmt-who").textContent, en["admin.comments.hidden_title"], "no name on a stub");
  assert.match(stub.querySelector("[data-act=approved]").getAttribute("aria-label"), /Hidden comment/);
  assert.equal(stub.querySelector("[data-act=reply]"), null, "no reply to a hidden comment");
  assert.ok(reply.classList.contains("cmt-nested") && reply.querySelector(".cmt-body"));
});

test("Reply opens one box, a second press only focuses it, Cancel closes it and gives focus back", async () => {
  const s = await threadsSetup([threadRow(1, "Mia")]);
  const btn = act(s.box, "Mia", "reply");
  assert.equal(btn.getAttribute("aria-label"), en["admin.comments.reply_named"].replace("{name}", "Mia"));
  btn.click();
  btn.click();
  assert.equal(s.box.querySelectorAll(".cmt-reply-box").length, 1);
  assert.equal(document.activeElement, s.box.querySelector(".cmt-reply-box textarea"));
  await new Promise((r) => setTimeout(r, 80));
  assert.equal(s.box.querySelector(".cmt-reply-box [role=status]").textContent, en["admin.comments.reply_opened"], "announced once the box exists");
  s.box.querySelector(".cmt-reply-box .btn-row .btn:not(.primary)").click();
  assert.equal(s.box.querySelector(".cmt-reply-box"), null);
  assert.equal(document.activeElement, btn);
  assert.equal(s.writes().length, 0);
});

test("sending a reply posts the text, adds the row under the thread and says so; an empty box sends nothing", async () => {
  const made = { ...threadRow(9, "Plum", { parent_id: 1, reply_to_id: 1, author: true }), body_html: "<p>Thanks</p>" };
  const s = await threadsSetup([threadRow(1, "Mia"), threadRow(2, "Kai", { parent_id: 1 }), threadRow(3, "Zed")], { answer: () => ({ ok: true, value: made }) });
  act(s.box, "Mia", "reply").click();
  const send = s.box.querySelector(".cmt-reply-box .btn.primary");
  send.click();
  await settle();
  assert.equal(s.writes().length, 0, "empty text is not sent");
  s.box.querySelector(".cmt-reply-box textarea").value = "Thanks";
  send.click();
  send.click();
  await settle();
  assert.deepEqual(s.writes(), [{ method: "POST", path: "/api/v1/comments/1/reply", body: { body: "Thanks" } }]);
  assert.equal(s.box.querySelector(".cmt-reply-box"), null);
  assert.equal(toast(), en["admin.comments.reply_done"]);
  assert.deepEqual(nodes(s.box).map((r) => r.querySelector(".cmt-who").textContent), ["Mia", "Kai", "Plum", "Zed"], "after the last row of its own thread");
});

test("a failed reply keeps the text, says why next to the box, and the box stays", async () => {
  for (const [error, text] of [
    [{ code: "network", status: 0 }, en["admin.state.network_title"]],
    [{ code: "auth.forbidden", status: 403 }, en["admin.comments.err_reply_forbidden"]],
    [{ code: "comments.form_invalid", status: 400 }, en["admin.comments.err_reply_target"]],
    [{ code: "internal", status: 500 }, en["admin.comments.err_reply"]],
  ]) {
    const s = await threadsSetup([threadRow(1, "Mia")], { answer: () => ({ ok: false, error }) });
    act(s.box, "Mia", "reply").click();
    const ta = s.box.querySelector(".cmt-reply-box textarea");
    ta.value = "Keep me";
    s.box.querySelector(".cmt-reply-box .btn.primary").click();
    await settle();
    const err = s.box.querySelector(".cmt-reply-err");
    assert.equal(err.textContent, text, error.code);
    assert.equal(err.hidden, false);
    assert.equal(ta.value, "Keep me");
    assert.equal(s.box.querySelector(".cmt-reply-box .btn.primary").disabled, false, "the send key is back");
  }
});

test("in the threads view approving a pending reply keeps the row in its thread, now with Reply", async () => {
  const s = await threadsSetup([threadRow(1, "Mia"), threadRow(2, "Kai", { parent_id: 1, status: "pending" })]);
  act(s.box, "Kai", "approved").click();
  await settle();
  assert.deepEqual(nodes(s.box).map((r) => r.querySelector(".cmt-who").textContent), ["Mia", "Kai"]);
  assert.ok(act(s.box, "Kai", "reply"), "an approved row can be answered");
  assert.equal(act(s.box, "Kai", "approved"), null);
});

test("approving a hidden stub asks the server again: the row comes back with its real text and name", async () => {
  const stub = threadRow(1, "", { status: "spam", hidden: true, body_html: "" });
  const rows = [stub];
  const s = setup({ threadRows: rows, answer: () => ({ ok: true, value: undefined }) });
  await settle();
  s.box.querySelectorAll(".seg")[1].querySelectorAll("button")[1].click();
  await settle();
  const before = s.calls.filter((c) => c.method === "GET" && c.path.includes("view=threads")).length;
  rows[0] = threadRow(1, "Bot Real", { status: "approved" });
  [...nodes(s.box)][0].querySelector("[data-act=approved]").click();
  await settle();
  assert.equal(s.calls.filter((c) => c.method === "GET" && c.path.includes("view=threads")).length, before + 1, "the queue is read again");
  const row = nodes(s.box)[0];
  assert.equal(row.querySelector(".cmt-who").textContent, "Bot Real");
  assert.equal(row.querySelector(".cmt-body").textContent, "text Bot Real");
  assert.equal(row.classList.contains("cmt-stub"), false);
});

const withBrowser = (id, name, extra = {}) => ({ ...row(id, name), commenter_id: 7, ...extra });
const pop = () => document.querySelector(".confirm");

test("the Browser key is only on rows that have a browser, and the question shows the server's count and state", async () => {
  const s = await ready({ rows: [withBrowser(1, "Mia"), row(2, "Old")] });
  assert.equal(act(s.box, "Old", "browser"), null, "an old comment has no browser");
  act(s.box, "Mia", "browser").click();
  await settle();
  assert.ok(pop(), "the question is open");
  assert.equal(pop().querySelector("strong").textContent, en["admin.comments.browser_title"]);
  assert.equal(pop().querySelector(".hint").textContent, en["admin.comments.browser_state.new"]);
  assert.equal(pop().querySelector("label.opt span").textContent, en["admin.comments.browser_bulk"].replace("{n}", "3"));
  assert.deepEqual([...pop().querySelectorAll("[data-to]")].map((b) => b.dataset.to), ["trusted", "blocked"]);
  assert.equal(s.writes().length, 0, "nothing is changed by opening it");
});

test("the Browser question: Escape closes it and Tab past its last key closes it, both give focus back to the Browser key", async () => {
  const s = await ready({ rows: [withBrowser(1, "Mia")] });
  const key = act(s.box, "Mia", "browser");
  const press = (k, o = {}) => document.dispatchEvent(new win.KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...o }));
  key.click();
  await settle();
  assert.ok(pop(), "open");
  press("Escape");
  assert.equal(pop(), null, "Escape closes it");
  assert.equal(document.activeElement, key, "focus is back on the Browser key");
  key.click();
  await settle();
  const last = [...pop().querySelectorAll("button, input")].filter((x) => x.tabIndex >= 0).at(-1);
  last.focus();
  press("Tab");
  assert.equal(pop(), null, "Tab past the last key closes it");
  assert.equal(document.activeElement, key, "focus is back on the Browser key");
});

test("a count past what one press moves reads 500+, and no waiting comments means no tick", async () => {
  let s = await ready({ rows: [withBrowser(1, "Mia")], commenter: { ok: true, value: { id: 7, status: "trusted", created_at: 1, pending: 501, bulk_max: 500 } } });
  act(s.box, "Mia", "browser").click();
  await settle();
  assert.match(pop().querySelector("label.opt span").textContent, /500\+/);
  assert.deepEqual([...pop().querySelectorAll("[data-to]")].map((b) => b.dataset.to), ["blocked", "new"]);
  pop().querySelector(".btn:not([data-to])").click();
  s = await ready({ rows: [withBrowser(1, "Mia")], commenter: { ok: true, value: { id: 7, status: "blocked", created_at: 1, pending: 0, bulk_max: 500 } } });
  act(s.box, "Mia", "browser").click();
  await settle();
  assert.equal(pop().querySelector("label.opt"), null, "nothing waits: no tick");
});

test("Block without the tick sends bulk false; with the tick bulk true; the queue is read again and the toast says how many moved", async () => {
  for (const [tick, bulk] of [[false, false], [true, true]]) {
    const s = await ready({ rows: [withBrowser(1, "Mia")], answer: () => ({ ok: true, value: { id: 7, status: "blocked", moved: tick ? 3 : 0, pending: 0, bulk_max: 500 } }) });
    act(s.box, "Mia", "browser").click();
    await settle();
    if (tick) pop().querySelector("input.cb").click();
    const before = s.calls.filter((c) => c.method === "GET" && c.path.includes("/queue")).length;
    pop().querySelector("[data-to=blocked]").click();
    await settle();
    assert.deepEqual(s.writes(), [{ method: "PUT", path: "/api/v1/commenters/7/status", body: { status: "blocked", bulk } }]);
    assert.equal(s.calls.filter((c) => c.method === "GET" && c.path.includes("/queue")).length, before + 1, "the queue is read again");
    assert.equal(document.querySelector(".toast").firstChild.textContent, tick ? `${en["admin.comments.browser_done.blocked"]} ${en["admin.comments.browser_moved"].replace("{n}", "3")}` : en["admin.comments.browser_done.blocked"]);
    assert.equal(pop(), null, "the question is closed");
  }
});

test("a failed change says why, keeps the question open and gives the keys back; an unreadable browser says so", async () => {
  const s = await ready({ rows: [withBrowser(1, "Mia")], answer: () => ({ ok: false, error: { code: "internal", status: 500 } }) });
  act(s.box, "Mia", "browser").click();
  await settle();
  pop().querySelector("[data-to=trusted]").click();
  await settle();
  assert.equal(toast(), en["admin.comments.err_browser"]);
  assert.ok(pop(), "still open");
  assert.equal(pop().querySelector("[data-to=trusted]").disabled, false);
  pop().querySelector(".btn:not([data-to])").click();
  const t = await ready({ rows: [withBrowser(1, "Mia")], commenter: { ok: false, error: { code: "store.not_found", status: 404 } } });
  act(t.box, "Mia", "browser").click();
  await settle();
  assert.equal(pop(), null);
  assert.equal(toast(), en["admin.comments.err_browser"]);
});

test("Undo after a block puts the browser's previous state back (status only, no bulk), and the queue is read again", async () => {
  const s = await ready({ rows: [withBrowser(1, "Mia")], commenter: { ok: true, value: { id: 7, status: "trusted", created_at: 1, pending: 2, bulk_max: 500 } }, answer: () => ({ ok: true, value: { id: 7, status: "blocked", moved: 2, pending: 0, bulk_max: 500 } }) });
  act(s.box, "Mia", "browser").click();
  await settle();
  pop().querySelector("input.cb").click();
  pop().querySelector("[data-to=blocked]").click();
  await settle();
  const undo = [...document.querySelectorAll(".toast button")].find((b) => b.textContent === en["admin.comments.undo"]);
  assert.ok(undo, "the toast offers Undo");
  const before = s.calls.filter((c) => c.method === "GET" && c.path.includes("/queue")).length;
  undo.click();
  await settle();
  assert.deepEqual(s.writes().at(-1), { method: "PUT", path: "/api/v1/commenters/7/status", body: { status: "trusted", bulk: false } });
  assert.equal(s.calls.filter((c) => c.method === "GET" && c.path.includes("/queue")).length, before + 1);
});

// The counts widen the tab keys when they land (a layout shift, Lighthouse CLS 0.0006): the row is laid out but hidden until they settle.
test("the tab keys stay hidden until the counts have answered", async () => {
  const s = setup({});
  assert.ok(s.box.querySelector(".filters.wait"), "hidden while the counts are unread");
  await settle();
  assert.equal(s.box.querySelector(".filters.wait"), null, "shown once they answered");
});
