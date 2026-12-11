// plumblog comments: reply under a comment, preview, your own comments (waiting, edit, delete),
// forget, and the result line. It only improves the plain forms: with this script off, a comment
// is sent and a browser forgotten by the forms alone (edit, delete, preview and your waiting
// comment on the page need the script).
// Small functions in one block (strict mode keeps them local), each well under the length limit;
// `S` holds the page's elements, set once by `start`.
"use strict";
{
  const S = {};
  const find = (t, k) => [...t.content.children].find((e) => e.dataset.code === k);
  const L = (k) => (find(S.labels, k) || {}).textContent || "";
  const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; };
  const store = (fn) => { try { return fn(sessionStorage); } catch (e) { return null; } };

  async function post(params, path = "") {
    try {
      const r = await fetch(S.form.action + path, { method: "POST", headers: { accept: "application/json" }, body: params, credentials: "same-origin" });
      return await r.json();
    } catch (e) { console.error("comments: request failed", e); return { code: "error" }; }
  }

  // One status line in a region that is always on the page (so the first line is announced).
  function say(word, ok) {
    const t = find(S.notices, word) || find(S.notices, "error");
    S.live.className = "notice is-" + (ok ? word : "error");
    S.live.textContent = t.textContent;
  }
  const sayResult = (r) => (r.done ? say(r.done, true) : say(r.code && r.code.includes(".") ? r.code : "error", false));

  // The page redirects here with ?comment=<word> (or error and a code) when the form ran without script.
  function readResult() {
    const params = new URLSearchParams(location.search), result = params.get("comment");
    if (!result) return "";
    const code = params.get("code") || "";
    if (result === "error") say(code.includes(".") && find(S.notices, code) ? code : "error", false);
    else if (!result.includes(".") && find(S.notices, result)) say(result, true);
    params.delete("comment"); params.delete("code");
    const q = params.toString();
    try { history.replaceState(history.state, "", location.pathname + (q ? "?" + q : "") + location.hash); } catch (e) { /* the URL stays */ }
    return result;
  }

  // Draft: kept in sessionStorage so a failed send never loses the text.
  function keepDraft(result) {
    S.key = "draft:" + S.form.action;
    if (result === "pending" || result === "posted") store((s) => s.removeItem(S.key));
    else if (!S.body.value) S.body.value = store((s) => s.getItem(S.key)) || "";
    S.body.addEventListener("input", () => store((s) => s.setItem(S.key, S.body.value)));
  }

  // Reply: the form moves under the comment it answers; Cancel (or Esc) puts it back.
  // The whole block (result line, form, forget line) goes to the END of the thread it answers,
  // after the root's last reply, so no reply is cut off from its comment; one level only.
  function answer(id, name, li) {
    S.reply.value = id;
    S.bar.hidden = !id;
    const span = S.bar.querySelector("[data-label]");
    if (id) span.textContent = span.dataset.label.replace("@@", () => name);
    if (li) (li.parentNode.closest(".comment") || li).append(S.compose);
    else S.home.insertBefore(S.compose, S.homeNext);
    if (S.rearm) S.rearm(); // the widget's token was minted for the old place; ask for a fresh one
  }
  // The block goes home before the comment that holds it is removed, so it goes with nothing.
  function leave(...nodes) {
    if (nodes.some((n) => n.contains(S.compose))) answer("", "");
  }
  function closeReply() {
    answer("", "");
    if (S.opener) S.opener.focus();
    S.opener = null;
  }
  function startReply() {
    S.home = S.compose.parentNode; S.homeNext = S.compose.nextSibling; S.opener = null;
    S.section.addEventListener("click", (e) => {
      const a = e.target.closest("a.reply");
      if (!a) return;
      e.preventDefault();
      S.opener = a;
      answer(a.dataset.reply, a.dataset.author, a.closest(".comment"));
      S.body.focus();
    });
    S.bar.querySelector("button").addEventListener("click", closeReply);
    S.form.addEventListener("keydown", (e) => { if (e.key === "Escape" && S.reply.value) closeReply(); });
  }

  // Preview: the server's own Markdown, so it shows what will be posted.
  function startPreview() {
    const pv = S.form.querySelector(".comment-draft"), btn = S.form.querySelector("[data-act=preview]");
    if (!pv || !btn) return;
    S.pv = pv;
    btn.hidden = false;
    const hide = () => { pv.hidden = true; btn.textContent = L("preview"); };
    btn.addEventListener("click", async () => {
      if (!pv.hidden) return hide();
      const out = pv.querySelector(".comment-body");
      const r = await post(new URLSearchParams({ body: S.body.value }), "/preview");
      if (r.html) out.innerHTML = r.html;
      else out.textContent = r.code === "comments.body_invalid" ? L("preview_empty") : (find(S.notices, r.code) || find(S.notices, "error")).textContent;
      pv.hidden = false;
      btn.textContent = L("preview_hide");
    });
    S.body.addEventListener("input", hide);
  }

  // Turnstile loads on first focus, so reading costs no third-party bytes; it is reset after each send.
  function startTurnstile() {
    const sitekey = S.form.dataset.turnstile;
    let started = false;
    S.rearm = () => { try { if (S.widget !== undefined) window.turnstile.reset(S.widget); } catch (e) { /* a fresh token comes on the next try */ } };
    if (!sitekey) return;
    S.form.addEventListener("focusin", () => {
      if (started) return;
      started = true;
      const fail = (err) => { console.error("comments: Turnstile failed to load", err); say("comments.check_failed", false); };
      window.plumTurnstile = () => {
        try { S.widget = window.turnstile.render(S.form.querySelector(".turnstile"), { sitekey, size: "flexible" }); } catch (e) { fail(e); }
      };
      const s = document.createElement("script");
      s.src = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit&onload=plumTurnstile";
      s.async = true;
      s.onerror = fail;
      document.head.append(s);
    });
  }

  // The reply-mail box, when the page has one: a ticked box needs an address (the browser says
  // so before sending); after a sent comment both are cleared, so the next one asks again.
  function startSubscribe() {
    const box = S.form.querySelector('[name="subscribe"]'), mail = S.form.querySelector('[name="sub_email"]');
    if (!box || !mail) { S.clearSubscribe = () => {}; return; }
    const sync = () => { mail.required = box.checked; };
    box.addEventListener("change", sync);
    sync();
    S.clearSubscribe = () => { box.checked = false; mail.value = ""; sync(); };
  }

  // Send without leaving the page, then show the browser's own comments in place.
  function startSend() {
    const submit = S.form.querySelector("[type=submit]");
    S.form.addEventListener("submit", async (e) => {
      e.preventDefault();
      submit.disabled = true;
      const r = await post(new URLSearchParams(new FormData(S.form)));
      submit.disabled = false;
      sayResult(r);
      S.rearm();
      if (!r.done) return;
      S.body.value = "";
      S.clearSubscribe();
      store((s) => s.removeItem(S.key));
      if (S.pv) S.pv.hidden = true;
      closeReply();
      mine();
    });
  }

  // Your own comments (the browser holds a key): waiting ones appear, editable ones get Edit and Delete.
  const hasFlag = () => document.cookie.includes("__Host-pb_has=1");
  function listFor(parent) {
    let ol = parent ? parent.querySelector(":scope > .replies") : S.section.querySelector(":scope > .comment-list");
    if (ol) return ol;
    ol = el("ol", parent ? "comment-list replies" : "comment-list");
    if (!parent) S.section.querySelector("h2").after(ol);
    else if (parent.contains(S.compose)) parent.insertBefore(ol, S.compose); // never under the form
    else parent.append(ol);
    const none = S.section.querySelector(".comments-empty");
    if (!parent && none && none.nextElementSibling !== S.compose) none.hidden = true;
    return ol;
  }
  function build(c) {
    const li = el("li", "comment is-mine" + (c.parent_id ? " is-reply" : ""));
    li.id = "c" + c.id;
    li.tabIndex = -1;
    const meta = el("p", "meta"), who = el("b", "", c.author), box = el("div", "comment-body");
    who.dir = "auto";
    box.dir = "auto";
    meta.append(who);
    li.append(meta, box, el("p", "actions"));
    listFor(c.parent_id && document.getElementById("c" + c.parent_id)).append(li);
    return li;
  }
  function place(c, li, deadline) {
    const meta = li.querySelector(".meta"), acts = li.querySelector(".actions");
    li.querySelector(".comment-body").innerHTML = c.html;
    const waiting = meta.querySelector(".is-waiting");
    if (c.status === "pending" && !waiting) meta.append(el("span", "badge is-waiting", L("waiting")));
    else if (c.status !== "pending" && waiting) waiting.remove();
    if (c.edited && !meta.querySelector(".edited")) meta.append(el("span", "edited", L("edited")));
    acts.querySelectorAll(".own").forEach((n) => n.remove());
    clearTimeout(S.tools.get(c.id));
    if (!deadline || deadline <= Date.now()) return;
    for (const act of ["edit", "delete"]) {
      const b = el("button", "link own", L(act));
      b.type = "button";
      b.dataset.act = act;
      b.dataset.id = c.id;
      if (acts.lastChild) acts.append(" ");
      acts.append(b);
    }
    S.tools.set(c.id, setTimeout(() => acts.querySelectorAll(".own").forEach((n) => n.remove()), deadline - Date.now()));
    li.dataset.body = c.body;
  }
  async function mine() {
    if (!hasFlag()) return;
    let r;
    try {
      const res = await fetch(S.form.action + "/mine", { credentials: "same-origin", headers: { accept: "application/json" } });
      if (res.status !== 200) return;
      r = await res.json();
    } catch (e) { console.error("comments: own comments failed", e); return; }
    for (const c of r.comments) {
      place(c, document.getElementById("c" + c.id) || build(c), c.edit_until && Date.now() + (c.edit_until - r.now));
    }
  }

  // Delete: a second press confirms; the comment goes, its replies stay, focus goes to the heading.
  async function remove(b, li) {
    if (!b.dataset.armed) {
      b.dataset.armed = "1";
      b.textContent = L("delete_confirm");
      b.addEventListener("blur", () => { delete b.dataset.armed; b.textContent = L("delete"); }, { once: true });
      return;
    }
    const r = await post(new URLSearchParams({ action: "delete", id: b.dataset.id }));
    if (r.done) leave(li);
    sayResult(r);
    if (!r.done) return;
    const kids = li.querySelectorAll(":scope > .replies > .comment");
    if (kids.length) li.after(...kids);
    li.remove();
    const h = S.section.querySelector("h2");
    h.tabIndex = -1;
    h.focus();
  }

  // Edit: the text turns into a small form in place; one at a time per comment.
  function edit(b, li) {
    const open = li.querySelector(".comment-edit");
    if (open) { open.querySelector("textarea").focus(); return; }
    const id = b.dataset.id, box = li.querySelector(".comment-body"), f = el("form", "comment-edit"), t = el("textarea", "field");
    t.value = li.dataset.body || "";
    t.rows = 5;
    t.setAttribute("aria-label", L("body"));
    t.maxLength = S.body.maxLength;
    const save = el("button", "btn", L("save")), cancel = el("button", "link", L("cancel")), foot = el("p", "form-foot");
    save.type = "submit";
    cancel.type = "button";
    foot.append(save, " ", cancel);
    f.append(t, foot);
    box.hidden = true;
    box.after(f);
    t.focus();
    const close = () => { f.remove(); box.hidden = false; };
    cancel.addEventListener("click", () => { close(); b.focus(); });
    f.addEventListener("keydown", (k) => { if (k.key === "Escape") { close(); b.focus(); } });
    f.addEventListener("submit", async (s) => {
      s.preventDefault();
      save.disabled = true;
      const r = await post(new URLSearchParams({ action: "edit", id, body: t.value }));
      save.disabled = false;
      sayResult(r);
      if (!r.done && r.code !== "comments.closed") return;
      close();
      // mine() rebuilds the buttons (an expired edit loses its Edit), so focus goes to the new
      // Edit, or to the comment itself when there is none.
      await mine();
      li.tabIndex = -1;
      (li.querySelector("button.own[data-act=edit]") || li).focus();
    });
  }
  function startOwnTools() {
    S.tools = new Map();
    S.section.addEventListener("click", (e) => {
      const b = e.target.closest("button.own");
      if (!b) return;
      if (b.dataset.act === "delete") remove(b, b.closest(".comment"));
      else edit(b, b.closest(".comment"));
    });
  }

  // Forget this browser: the cookie goes, so its waiting comments and tools go from view.
  function startForget() {
    const forget = S.section.querySelector(".forget");
    if (!forget) return;
    forget.addEventListener("submit", async (e) => {
      e.preventDefault();
      const r = await post(new URLSearchParams({ action: "forget" }));
      const gone = [...S.section.querySelectorAll(".own, .comment.is-mine")];
      if (r.done) leave(...gone);
      sayResult(r);
      if (r.done) gone.forEach((n) => n.remove());
    });
  }

  function start() {
    S.section = document.getElementById("comments");
    S.form = S.section && S.section.querySelector(".comment-form");
    S.labels = document.getElementById("comment_labels");
    S.notices = document.getElementById("comment_notices");
    S.live = document.getElementById("comment_live");
    S.compose = document.getElementById("comment_compose");
    if (!S.form || !S.labels || !S.notices || !S.live || !S.compose || !window.fetch) return;
    S.body = S.form.querySelector("textarea");
    S.reply = S.form.querySelector('[name="reply_to"]');
    S.bar = S.form.querySelector(".replying");
    keepDraft(readResult());
    startReply();
    startPreview();
    startTurnstile();
    startSubscribe();
    startSend();
    startOwnTools();
    startForget();
    mine();
  }
  start();
}
