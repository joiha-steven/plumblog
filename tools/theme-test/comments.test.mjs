// The core comments script (crates/render/core-js/comments.js, issue #621 C3b), run in happy-dom
// against markup mirroring core/comments.html (English labels) with a fake `fetch`: the result
// line, reply under a comment, send without leaving, the browser's own comments (waiting, edit,
// delete), preview and forget. crates/render/tests/spring.rs pins that the partial really holds
// every hook used here.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, test } from "node:test";
import { Window } from "happy-dom";

const SRC = readFileSync(new URL("../../crates/render/core-js/comments.js", import.meta.url), "utf8");
const BASE = "https://blog.test/post";
const windows = [];
// The edit tools expire on a timer: closing every window ends them, so the file can exit.
after(() => Promise.all(windows.map((w) => w.happyDOM.close())));

const SECTION = `<section class="comments" id="comments"><h2 id="comments_title">Comments</h2>
  <ol class="comment-list"><li class="comment" id="c7"><p class="meta"><b>Ann</b></p><div class="comment-body"><p>old</p></div><p class="actions"><a class="reply" href="#comment_form" data-reply="7" data-author="Ann">Reply</a></p>
    <ol class="comment-list replies"><li class="comment is-reply" id="c8"><p class="actions"><a class="reply" href="#comment_form" data-reply="8" data-author="Bo">Reply</a></p></li><li class="comment is-reply" id="c9"><p class="actions"><a class="reply" href="#comment_form" data-reply="9" data-author="Cy">Reply</a></p></li></ol></li>
    <li class="comment" id="c10"><p class="actions"><a class="reply" href="#comment_form" data-reply="10" data-author="Di">Reply</a></p></li></ol>
  <template id="comment_notices">
    <p data-code="pending">Thanks. Pending.</p><p data-code="posted">Posted.</p><p data-code="edited">Edited.</p>
    <p data-code="pending_nosub">Pending, no emails.</p><p data-code="posted_nosub">Posted, no emails.</p>
    <p data-code="deleted">Deleted.</p><p data-code="forgotten">Forgotten.</p>
    <p data-code="auth.forbidden">Not yours.</p><p data-code="error">Generic error.</p>
    <p data-code="comments.too_many_links">Too many links.</p><p data-code="comments.rate_limited">Too many comments.</p>
    <p data-code="comments.check_failed">Spam check failed.</p><p data-code="comments.closed">Edit window over.</p>
  </template>
  <template id="comment_labels">
    <p data-code="waiting">Waiting for approval</p><p data-code="edited">edited</p><p data-code="edit">Edit</p>
    <p data-code="delete">Delete</p><p data-code="delete_confirm">Delete? Press again</p><p data-code="save">Save</p>
    <p data-code="cancel">Cancel</p><p data-code="preview">Preview</p><p data-code="preview_hide">Hide preview</p>
    <p data-code="preview_empty">Nothing to preview yet.</p><p data-code="body">Comment</p>
  </template>
  <div class="comment-compose" id="comment_compose">
  <div class="comment-live" id="comment_live" role="status" aria-live="polite"></div>
  <form class="comment-form" action="${BASE}/comments" method="post" data-turnstile="" id="comment_form">
    <input type="hidden" name="reply_to" value="">
    <p class="replying" hidden><span data-label="Replying to @@"></span> <button class="link" type="button">Cancel reply</button></p>
    <input name="name" value="Zed"><textarea name="body" maxlength="5000"></textarea>
    <div class="comment-draft" hidden aria-live="polite"><div class="comment-body"></div></div>
    <div class="turnstile"></div>
    <p class="form-foot"><button class="btn" type="submit">Send comment</button> <button class="link" type="button" data-act="preview" hidden>Preview</button></p>
  </form>
  <form class="forget" action="${BASE}/comments" method="post"><input type="hidden" name="action" value="forget"><p><button class="link" type="submit">Forget this browser</button></p></form>
  </div>
</section>`;

// The reply-mail box of core/comments.html, when the owner's switch is on.
const SUBSCRIBE = `<p class="form-row subscribe"><input type="checkbox" id="c_subscribe" name="subscribe" value="1"><label for="c_subscribe">Email me</label></p>
  <p class="form-row sub-email"><label for="c_sub_email">Address</label><input class="field" id="c_sub_email" name="sub_email" type="email"></p>`;

/** Runs the script on the page; `answers` maps "METHOD path" to a response ({status, json}); every call is recorded. */
function page({ search = "", cookie = false, answers = {}, draft, subscribe = false } = {}) {
  const window = new Window({ url: `${BASE}${search}#comments` });
  windows.push(window);
  const { document } = window;
  if (draft) window.sessionStorage.setItem(`draft:${BASE}/comments`, draft);
  document.body.innerHTML = subscribe ? SECTION.replace('<div class="turnstile">', `${SUBSCRIBE}<div class="turnstile">`) : SECTION;
  if (cookie) document.cookie = "__Host-pb_has=1; Path=/; Secure";
  const calls = [];
  const fetch = async (url, init = {}) => {
    const path = new URL(url).pathname.replace("/post", "") || "/";
    const method = init.method || "GET";
    calls.push({ method, path, body: init.body ? Object.fromEntries(new URLSearchParams(init.body)) : null, accept: init.headers?.accept });
    const a = answers[`${method} ${path}`] ?? { status: 204 };
    const next = typeof a === "function" ? a(calls.at(-1)) : a;
    return { status: next.status ?? 200, json: async () => next.json };
  };
  new Function("document", "window", "location", "history", "sessionStorage", "fetch", "URLSearchParams", "FormData", "setTimeout", "clearTimeout", "console", SRC)(
    document, { fetch }, window.location, window.history, window.sessionStorage, fetch, window.URLSearchParams, window.FormData, window.setTimeout.bind(window), window.clearTimeout.bind(window), console,
  );
  const $ = (q) => document.querySelector(q);
  return { window, document, calls, $, live: () => $("#comment_live"), tick: () => new Promise((r) => setTimeout(r, 0)) };
}
const settle = async (p) => { for (let i = 0; i < 6; i++) await p.tick(); };
const MINE = (over = {}) => ({ json: { now: Date.now(), comments: [{ id: 50, status: "pending", parent_id: null, reply_to_id: null, author: "Zed", body: "my *draft*", html: "<p>my <em>draft</em></p>", created_at: Date.now(), edited: false, edit_until: Date.now() + 600000, ...over }] } });

test("a result word shows one announced line and cleans the URL; the draft goes on success", () => {
  const p = page({ search: "?comment=pending&x=1", draft: "old draft" });
  assert.equal(p.live().textContent, "Thanks. Pending.");
  assert.equal(p.live().className, "notice is-pending");
  assert.equal(p.live().getAttribute("role"), "status", "the region keeps one fixed role");
  assert.equal(p.window.location.href, `${BASE}?x=1#comments`);
  assert.equal(p.window.sessionStorage.getItem(`draft:${BASE}/comments`), null);
});

test("a stored comment whose reply emails could not be kept says so, and the draft still goes", () => {
  for (const [word, line] of [["pending_nosub", "Pending, no emails."], ["posted_nosub", "Posted, no emails."]]) {
    const p = page({ search: `?comment=${word}`, draft: "old draft" });
    assert.equal(p.live().textContent, line);
    assert.equal(p.window.sessionStorage.getItem(`draft:${BASE}/comments`), null, word);
  }
});

test("a known code shows its line as an alert and keeps the draft; crafted codes get the generic error as text", () => {
  const p = page({ search: "?comment=error&code=comments.too_many_links", draft: "keep" });
  assert.equal(p.live().textContent, "Too many links.");
  assert.equal(p.live().className, "notice is-error");
  assert.equal(p.$("textarea").value, "keep");
  for (const code of ["nope", "pending", "comments.nope", "<img src=x onerror=alert(1)>", ""]) {
    const q = page({ search: `?comment=error&code=${encodeURIComponent(code)}` });
    assert.equal(q.live().textContent, "Generic error.", code);
    assert.equal(q.$("#comments img"), null);
  }
  assert.equal(page({ search: "?comment=%3Cb%3Ex" }).live().textContent, "", "an unknown word shows nothing");
});

test("Reply moves the whole block to the end of its thread: after the last reply, notice and forget line with it; Cancel and Esc put it back", () => {
  const p = page();
  const compose = p.$("#comment_compose"), home = compose.parentNode, homeNext = compose.nextSibling;
  // Replying to the root: after its last reply (c9), inside the root, not between c7 and c8.
  p.$("#c7 > .actions a.reply").click();
  assert.equal(compose.parentNode, p.$("#c7"));
  assert.equal(compose.previousElementSibling, p.$("#c7 > .replies"), "after the replies list");
  assert.equal(p.$("#c7 > .replies").nextElementSibling, compose);
  assert.equal(p.$("#c7 > .actions").nextElementSibling, p.$("#c7 > .replies"), "the replies stay with their comment");
  assert.ok(compose.contains(p.$("#comment_live")), "the result line moved with the form");
  assert.ok(compose.contains(p.$("form.forget")), "so did the forget line");
  assert.equal(compose.firstElementChild, p.$("#comment_live"), "the notice is at the top");
  assert.equal(p.$("[name=reply_to]").value, "7");
  assert.equal(p.$(".replying").hidden, false);
  assert.equal(p.$(".replying span").textContent, "Replying to Ann");
  assert.equal(p.document.activeElement, p.$("textarea"));
  // Replying to a reply: the same place, the end of that one thread, one level only.
  p.$("#c8 a.reply").click();
  assert.equal(compose.parentNode, p.$("#c7"));
  assert.equal(p.$("#c7 > .replies").nextElementSibling, compose);
  assert.equal(p.$("[name=reply_to]").value, "8");
  // A comment with no replies: inside it, after its actions.
  p.$("#c10 a.reply").click();
  assert.equal(compose.parentNode, p.$("#c10"));
  assert.equal(compose.previousElementSibling, p.$("#c10 > .actions"));
  p.$(".replying button").click();
  assert.equal(compose.parentNode, home);
  assert.equal(compose.nextSibling, homeNext);
  assert.equal(p.$("[name=reply_to]").value, "");
  assert.equal(p.document.activeElement, p.$("#c10 a.reply"), "focus returns to the link that opened it");
  p.$("#c7 > .actions a.reply").click();
  p.$("textarea").dispatchEvent(new p.window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(compose.parentNode, home);
});

test("sending asks for JSON, keeps the page, shows the word, clears the text and asks for your comments", async () => {
  const p = page({ cookie: true, answers: { "POST /comments": { json: { done: "pending" } }, "GET /comments/mine": MINE() } });
  p.$("[name=name]").value = "Zed";
  p.$("textarea").value = "hello";
  p.$("form.comment-form").dispatchEvent(new p.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(p);
  const post = p.calls.find((c) => c.method === "POST");
  assert.equal(post.accept, "application/json");
  assert.equal(post.body.body, "hello");
  assert.equal(p.live().textContent, "Thanks. Pending.");
  assert.equal(p.$("textarea").value, "");
  assert.ok(p.calls.some((c) => c.path === "/comments/mine"));
  const mine = p.$("#c50");
  assert.ok(mine, "your waiting comment is on the page");
  assert.equal(mine.querySelector(".is-waiting").textContent, "Waiting for approval");
  assert.equal(mine.querySelector(".comment-body").innerHTML, "<p>my <em>draft</em></p>");
  assert.deepEqual([...mine.querySelectorAll("button.own")].map((b) => b.textContent), ["Edit", "Delete"]);
  assert.ok(!p.$("#comment_form").disabled);
});

test("a ticked reply-mail box makes the address required, sends both, and a sent comment clears them", async () => {
  const p = page({ subscribe: true, answers: { "POST /comments": { json: { done: "pending" } } } });
  const box = p.$("#c_subscribe"), mail = p.$("#c_sub_email");
  assert.equal(mail.required, false, "optional while unticked");
  box.checked = true;
  box.dispatchEvent(new p.window.Event("change", { bubbles: true }));
  assert.equal(mail.required, true);
  mail.value = "r@example.com";
  p.$("textarea").value = "hello";
  p.$("form.comment-form").dispatchEvent(new p.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(p);
  const post = p.calls.find((c) => c.method === "POST");
  assert.equal(post.body.subscribe, "1");
  assert.equal(post.body.sub_email, "r@example.com");
  assert.deepEqual([box.checked, mail.value, mail.required], [false, "", false], "cleared for the next comment");
});

test("a refused send shows the code's line, keeps the text and the form", async () => {
  const p = page({ answers: { "POST /comments": { status: 429, json: { code: "comments.rate_limited" } } } });
  p.$("textarea").value = "keep me";
  p.$("form.comment-form").dispatchEvent(new p.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(p);
  assert.equal(p.live().textContent, "Too many comments.");
  assert.equal(p.live().className, "notice is-error");
  assert.equal(p.$("textarea").value, "keep me");
  assert.equal(p.$("button[type=submit]").disabled, false);
});

test("a network failure is the generic error, not a crash", async () => {
  const q = page({ answers: { "POST /comments": () => { throw new Error("offline"); } } });
  q.$("form.comment-form").dispatchEvent(new q.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(q);
  assert.equal(q.live().textContent, "Generic error.");
});

test("without the flag cookie nothing is asked; a 204 shows nothing", async () => {
  const none = page({ answers: { "GET /comments/mine": MINE() } });
  await settle(none);
  assert.equal(none.calls.length, 0);
  const empty = page({ cookie: true });
  await settle(empty);
  assert.equal(empty.calls.length, 1);
  assert.equal(empty.$(".is-mine"), null);
});

test("an approved comment already on the page gets Edit and Delete in place; a reply goes under its root", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": { json: { now: Date.now(), comments: [
    { id: 7, status: "approved", parent_id: null, author: "Ann", body: "old", html: "<p>old</p>", edited: true, edit_until: Date.now() + 60000 },
    { id: 51, status: "pending", parent_id: 7, author: "Zed", body: "r", html: "<p>r</p>", edited: false, edit_until: null },
  ] } } } });
  await settle(p);
  assert.deepEqual([...p.$("#c7 > .actions").querySelectorAll("button.own")].map((b) => b.textContent), ["Edit", "Delete"]);
  assert.equal(p.$("#c7 .edited").textContent, "edited");
  assert.ok(p.$("#c7 > .replies > #c51"), "a reply is nested under its root");
  assert.equal(p.$("#c51 button.own"), null, "no tools after the window");
});

test("Edit turns the text into a form in place; Save sends the edit and shows the new text; Esc and Cancel put focus back", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": MINE(), "POST /comments": { json: { done: "edited" } } } });
  await settle(p);
  const edit = p.$("#c50 button.own");
  edit.click();
  const t = p.$("#c50 .comment-edit textarea");
  assert.equal(t.value, "my *draft*");
  assert.equal(p.document.activeElement, t);
  assert.equal(p.$("#c50 .comment-body").hidden, true);
  p.$("#c50 .comment-edit").dispatchEvent(new p.window.KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
  assert.equal(p.$("#c50 .comment-edit"), null);
  assert.equal(p.$("#c50 .comment-body").hidden, false);
  assert.equal(p.document.activeElement, p.$("#c50 button.own"));
  p.$("#c50 button.own").click();
  p.$("#c50 .comment-edit textarea").value = "changed";
  p.$("#c50 .comment-edit").dispatchEvent(new p.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(p);
  const sent = p.calls.filter((c) => c.method === "POST").at(-1);
  assert.deepEqual(sent.body, { action: "edit", id: "50", body: "changed" });
  assert.equal(p.live().textContent, "Edited.");
  assert.equal(p.$("#c50 .comment-edit"), null);
});

test("Delete needs a second press; then the comment goes, its replies stay, focus goes to the heading", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": { json: { now: Date.now(), comments: [{ id: 7, status: "approved", parent_id: null, author: "Ann", body: "old", html: "<p>old</p>", edited: false, edit_until: Date.now() + 60000 }] } }, "POST /comments": { json: { done: "deleted" } } } });
  p.$("#c7").insertAdjacentHTML("beforeend", '<ol class="comment-list replies"><li class="comment is-reply" id="c8">kid</li></ol>');
  await settle(p);
  const del = p.$("#c7 button.own[data-act=delete]");
  del.click();
  assert.equal(del.textContent, "Delete? Press again");
  assert.equal(p.calls.filter((c) => c.method === "POST").length, 0, "one press sends nothing");
  del.click();
  await settle(p);
  assert.deepEqual(p.calls.filter((c) => c.method === "POST").at(-1).body, { action: "delete", id: "7" });
  assert.equal(p.$("#c7"), null);
  assert.ok(p.$("#c8"), "the reply stays");
  assert.equal(p.live().textContent, "Deleted.");
  assert.equal(p.document.activeElement, p.$("#comments_title"));
});

test("an edit refused past the window drops the stale Edit, focuses the comment and says why", async () => {
  let mines = 0;
  const p = page({ cookie: true, answers: {
    "GET /comments/mine": () => (++mines === 1 ? MINE() : MINE({ edit_until: null })),
    "POST /comments": { status: 400, json: { code: "comments.closed" } },
  } });
  await settle(p);
  p.$("#c50 button.own").click();
  p.$("#c50 .comment-edit").dispatchEvent(new p.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(p);
  assert.equal(p.live().textContent, "Edit window over.");
  assert.equal(p.$("#c50 .comment-edit"), null);
  assert.equal(p.$("#c50 button.own"), null, "the stale Edit and Delete are gone");
  assert.equal(p.document.activeElement, p.$("#c50"));
});

test("every action row starts flush: the first thing in it is a control, never a space", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": MINE() } });
  await settle(p);
  const acts = p.$("#c50 .actions");
  assert.equal(acts.firstChild.nodeType, 1, "no leading text node");
  assert.equal(acts.firstElementChild.dataset.act, "edit");
  assert.equal(acts.textContent.trim(), acts.textContent.replace(/^\s+/, ""));
});

test("Preview shows the server's HTML, says so when there is nothing, and hides when the text changes", async () => {
  const p = page({ answers: { "POST /comments/preview": (c) => (c.body.body ? { json: { html: "<p>hi <strong>x</strong></p>" } } : { status: 400, json: { code: "comments.body_invalid" } }) } });
  const b = p.$("[data-act=preview]");
  assert.equal(b.hidden, false, "the button shows only with script");
  b.click();
  await settle(p);
  assert.equal(p.$(".comment-draft .comment-body").textContent, "Nothing to preview yet.");
  b.click(); // closes it
  assert.equal(p.$(".comment-draft").hidden, true);
  p.$("textarea").value = "hi **x**";
  b.click();
  await settle(p);
  assert.equal(p.$(".comment-draft").hidden, false);
  assert.equal(p.$(".comment-draft .comment-body").innerHTML, "<p>hi <strong>x</strong></p>");
  assert.equal(b.textContent, "Hide preview");
  p.$("textarea").dispatchEvent(new p.window.Event("input", { bubbles: true }));
  assert.equal(p.$(".comment-draft").hidden, true);
  assert.equal(b.textContent, "Preview");
  assert.equal(p.calls.at(-1).accept, "application/json");
});

test("Forget sends the action, says so and removes your waiting comments and tools", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": MINE(), "POST /comments": { json: { done: "forgotten" } } } });
  await settle(p);
  assert.ok(p.$("#c50"));
  p.$("form.forget").dispatchEvent(new p.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(p);
  assert.deepEqual(p.calls.filter((c) => c.method === "POST").at(-1).body, { action: "forget" });
  assert.equal(p.live().textContent, "Forgotten.");
  assert.equal(p.$("#c50"), null);
  assert.equal(p.$("button.own"), null);
});

test("the script is inert without the form or without fetch", () => {
  const w = new Window({ url: `${BASE}` });
  windows.push(w);
  w.document.body.innerHTML = '<section id="comments"><p class="comments-empty">Closed.</p></section>';
  new Function("document", "window", "location", "history", "sessionStorage", "fetch", "URLSearchParams", "FormData", "setTimeout", "clearTimeout", "console", SRC)(
    w.document, { fetch: () => {} }, w.location, w.history, w.sessionStorage, () => {}, w.URLSearchParams, w.FormData, w.setTimeout.bind(w), w.clearTimeout.bind(w), console,
  );
  assert.equal(w.document.querySelector("#comment_live"), null);
});

test("the live region is in the tree from the start, empty, with a fixed role (so the first line is announced)", () => {
  const p = page();
  assert.equal(p.live().hidden, false);
  assert.equal(p.live().textContent, "");
  assert.equal(p.live().getAttribute("role"), "status");
  assert.equal(p.live().getAttribute("aria-live"), "polite");
});

test("after Save, focus goes to the new Edit button, not to the page", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": MINE(), "POST /comments": { json: { done: "edited" } } } });
  await settle(p);
  p.$("#c50 button.own").click();
  p.$("#c50 .comment-edit textarea").value = "changed";
  p.$("#c50 .comment-edit").dispatchEvent(new p.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(p);
  const now = p.$("#c50 button.own[data-act=edit]");
  assert.ok(now);
  assert.equal(p.document.activeElement, now);
});

test("pressing Edit twice opens one form and focuses it", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": MINE() } });
  await settle(p);
  const edit = p.$("#c50 button.own[data-act=edit]");
  edit.click();
  p.$("#c50 .comment-edit textarea").value = "half typed";
  p.$("#c50 .comment-body").focus();
  edit.click();
  assert.equal(p.document.querySelectorAll("#c50 .comment-edit").length, 1);
  assert.equal(p.$("#c50 .comment-edit textarea").value, "half typed", "the typed text stays");
  assert.equal(p.document.activeElement, p.$("#c50 .comment-edit textarea"));
});

test("a reply that arrives late goes before the open form, never under it", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": { json: { now: Date.now(), comments: [{ id: 60, status: "pending", parent_id: 10, author: "Zed", body: "r", html: "<p>r</p>", edited: false, edit_until: null }] } } } });
  p.$("#c10 a.reply").click(); // before mine() has answered
  await settle(p);
  const compose = p.$("#comment_compose");
  assert.equal(compose.parentNode, p.$("#c10"));
  assert.ok(p.$("#c10 > .replies #c60"));
  assert.equal(p.$("#c10 > .replies").nextElementSibling, compose, "the new list is before the form");
});

test("deleting the comment that holds the form sends the form home first and announces", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": { json: { now: Date.now(), comments: [{ id: 7, status: "approved", parent_id: null, author: "Ann", body: "old", html: "<p>old</p>", edited: false, edit_until: Date.now() + 60000 }] } }, "POST /comments": { json: { done: "deleted" } } } });
  await settle(p);
  const compose = p.$("#comment_compose"), home = compose.parentNode;
  p.$("#c7 > .actions a.reply").click();
  assert.equal(compose.parentNode, p.$("#c7"));
  const del = p.$("#c7 > .actions button.own[data-act=delete]");
  del.click(); del.click();
  await settle(p);
  assert.equal(p.$("#c7"), null);
  assert.equal(compose.parentNode, home, "the form was not removed with the comment");
  assert.ok(p.document.contains(p.$("textarea")));
  assert.equal(p.$("[name=reply_to]").value, "");
  assert.equal(p.live().textContent, "Deleted.");
});

test("forgetting while the form sits under your own comment keeps the form and announces", async () => {
  const p = page({ cookie: true, answers: { "GET /comments/mine": MINE(), "POST /comments": { json: { done: "forgotten" } } } });
  await settle(p);
  const compose = p.$("#comment_compose"), home = compose.parentNode;
  // the form under your own waiting comment (it has no Reply link, so open it from the one on c7)
  p.$("#c7 > .actions a.reply").click();
  p.$("#c50").append(compose); // as if replying to a comment of yours
  p.$("form.forget").dispatchEvent(new p.window.Event("submit", { cancelable: true, bubbles: true }));
  await settle(p);
  assert.equal(p.$("#c50"), null);
  assert.equal(compose.parentNode, home);
  assert.equal(p.live().textContent, "Forgotten.");
});
