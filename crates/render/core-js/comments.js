// plumblog comments: reply under a comment, preview, your own comments (waiting, edit, delete),
// forget, and the result line. Everything also works through the plain forms with this script off.
(() => {
  const d = document, section = d.getElementById("comments"), form = section && section.querySelector(".comment-form");
  const labels = d.getElementById("comment_labels"), notices = d.getElementById("comment_notices"), live = d.getElementById("comment_live");
  if (!form || !labels || !notices || !live || !window.fetch) return;
  const find = (t, k) => [...t.content.children].find((e) => e.dataset.code === k);
  const L = (k) => (find(labels, k) || {}).textContent || "";
  const el = (tag, cls, text) => { const e = d.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; };
  const body = form.querySelector("textarea"), reply = form.querySelector('[name="reply_to"]'), bar = form.querySelector(".replying");
  const send = async (params, path = "") => {
    try {
      const r = await fetch(form.action + path, { method: "POST", headers: { accept: "application/json" }, body: params, credentials: "same-origin" });
      return await r.json();
    } catch (e) { console.error("comments: request failed", e); return { code: "error" }; }
  };
  // One status line, announced to screen readers; a success word has no dot, an error code has one.
  const say = (word, ok) => {
    const t = find(notices, word) || find(notices, "error");
    live.hidden = false;
    live.className = "notice is-" + (ok ? word : "error");
    live.setAttribute("role", ok ? "status" : "alert");
    live.textContent = t.textContent;
  };
  const say2 = (r) => (r.done ? say(r.done, true) : say(r.code && r.code.includes(".") ? r.code : "error", false));

  // The page redirects here with ?comment=<word> (or error and a code) when the form ran without script.
  const params = new URLSearchParams(location.search), result = params.get("comment");
  if (result) {
    const code = params.get("code") || "";
    if (result === "error") say(code.includes(".") && find(notices, code) ? code : "error", false);
    else if (!result.includes(".") && find(notices, result)) say(result, true);
    params.delete("comment"); params.delete("code");
    const q = params.toString();
    try { history.replaceState(history.state, "", location.pathname + (q ? "?" + q : "") + location.hash); } catch (e) { /* the URL stays */ }
  }

  // Draft: kept in sessionStorage so a failed send never loses the text.
  const key = "draft:" + form.action, store = (fn) => { try { return fn(sessionStorage); } catch (e) { return null; } };
  if (result === "pending" || result === "posted") store((s) => s.removeItem(key));
  else if (!body.value) body.value = store((s) => s.getItem(key)) || "";
  body.addEventListener("input", () => store((s) => s.setItem(key, body.value)));

  // Reply: the form moves under the comment it answers; Cancel (or Esc) puts it back.
  const home = form.parentNode, homeNext = form.nextSibling;
  let opener = null;
  const answer = (id, name, anchor) => {
    reply.value = id;
    bar.hidden = !id;
    const span = bar.querySelector("[data-label]");
    if (id) span.textContent = span.dataset.label.replace("@@", () => name);
    if (anchor) anchor.after(form); else home.insertBefore(form, homeNext);
  };
  const close = () => { answer("", ""); if (opener) opener.focus(); opener = null; };
  section.addEventListener("click", (e) => {
    const a = e.target.closest("a.reply");
    if (!a) return;
    e.preventDefault();
    opener = a;
    answer(a.dataset.reply, a.dataset.author, a.closest(".actions"));
    body.focus();
  });
  bar.querySelector("button").addEventListener("click", close);
  form.addEventListener("keydown", (e) => { if (e.key === "Escape" && reply.value) close(); });

  // Preview: the server's own Markdown, so it shows what will be posted.
  const pv = form.querySelector(".comment-draft"), pvBtn = form.querySelector("[data-act=preview]");
  if (pv && pvBtn) {
    pvBtn.hidden = false;
    pvBtn.addEventListener("click", async () => {
      if (!pv.hidden) { pv.hidden = true; pvBtn.textContent = L("preview"); return; }
      const out = pv.querySelector(".comment-body");
      const r = await send(new URLSearchParams({ body: body.value }), "/preview");
      if (r.html) { out.innerHTML = r.html; } else out.textContent = r.code === "comments.body_invalid" ? L("preview_empty") : find(notices, r.code) ? find(notices, r.code).textContent : find(notices, "error").textContent;
      pv.hidden = false;
      pvBtn.textContent = L("preview_hide");
    });
    body.addEventListener("input", () => { pv.hidden = true; pvBtn.textContent = L("preview"); });
  }

  // Turnstile loads on first focus, so reading costs no third-party bytes; it is reset after each send.
  const sitekey = form.dataset.turnstile;
  let widget, started = false;
  const rearm = () => { try { if (widget !== undefined) window.turnstile.reset(widget); } catch (e) { /* a fresh token comes on the next try */ } };
  if (sitekey) form.addEventListener("focusin", () => {
    if (started) return;
    started = true;
    const fail = (err) => { console.error("comments: Turnstile failed to load", err); say("comments.check_failed", false); };
    window.plumTurnstile = () => {
      try { widget = window.turnstile.render(form.querySelector(".turnstile"), { sitekey, size: "flexible" }); } catch (e) { fail(e); }
    };
    const s = d.createElement("script");
    s.src = "https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit&onload=plumTurnstile";
    s.async = true;
    s.onerror = fail;
    d.head.append(s);
  });

  // Send without leaving the page, then show the browser's own comments in place.
  const submit = form.querySelector("[type=submit]");
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    submit.disabled = true;
    const r = await send(new URLSearchParams(new FormData(form)));
    submit.disabled = false;
    say2(r);
    rearm();
    if (!r.done) return;
    body.value = "";
    store((s) => s.removeItem(key));
    if (pv) pv.hidden = true;
    const to = opener;
    close();
    if (to) to.focus();
    mine();
  });

  // Your own comments (the browser holds a key): waiting ones appear, editable ones get Edit and Delete.
  const tools = new Map();
  const cookie = () => d.cookie.includes("__Host-pb_has=1");
  const listFor = (parent) => {
    let ol = parent ? parent.querySelector(":scope > .replies") : section.querySelector(":scope > .comment-list");
    if (!ol) {
      ol = el("ol", parent ? "comment-list replies" : "comment-list");
      if (parent) parent.append(ol); else section.querySelector("h2").after(ol);
      const none = section.querySelector(".comments-empty");
      if (!parent && none && none.nextElementSibling !== form) none.hidden = true;
    }
    return ol;
  };
  const build = (c) => {
    const li = el("li", "comment is-mine" + (c.parent_id ? " is-reply" : ""));
    li.id = "c" + c.id;
    const meta = el("p", "meta"), who = el("b", "", c.author);
    who.dir = "auto";
    meta.append(who);
    li.append(meta, el("div", "comment-body"), el("p", "actions"));
    li.querySelector(".comment-body").dir = "auto";
    const root = c.parent_id && d.getElementById("c" + c.parent_id);
    listFor(root).append(li);
    return li;
  };
  const place = (c, li, deadline) => {
    const meta = li.querySelector(".meta"), box = li.querySelector(".comment-body"), acts = li.querySelector(".actions");
    box.innerHTML = c.html;
    let w = meta.querySelector(".is-waiting");
    if (c.status === "pending" && !w) meta.append(el("span", "badge is-waiting", L("waiting")));
    else if (c.status !== "pending" && w) w.remove();
    if (c.edited && !meta.querySelector(".edited")) meta.append(el("span", "edited", L("edited")));
    acts.querySelectorAll(".own").forEach((n) => n.remove());
    clearTimeout(tools.get(c.id));
    if (!deadline || deadline <= Date.now()) return;
    for (const act of ["edit", "delete"]) {
      const b = el("button", "link own", L(act));
      b.type = "button";
      b.dataset.act = act;
      b.dataset.id = c.id;
      acts.append(" ", b);
    }
    tools.set(c.id, setTimeout(() => acts.querySelectorAll(".own").forEach((n) => n.remove()), deadline - Date.now()));
    li.dataset.body = c.body;
  };
  async function mine() {
    if (!cookie()) return;
    let r;
    try { const res = await fetch(form.action + "/mine", { credentials: "same-origin", headers: { accept: "application/json" } }); if (res.status !== 200) return; r = await res.json(); } catch (e) { console.error("comments: own comments failed", e); return; }
    for (const c of r.comments) {
      const li = d.getElementById("c" + c.id) || build(c);
      place(c, li, c.edit_until && Date.now() + (c.edit_until - r.now));
    }
  }
  const settle = (li) => { // a deleted comment leaves its replies standing
    const kids = li.querySelectorAll(":scope > .replies > .comment");
    if (kids.length) li.after(...kids);
    li.remove();
    const h = section.querySelector("h2");
    h.tabIndex = -1;
    h.focus();
  };
  section.addEventListener("click", async (e) => {
    const b = e.target.closest("button.own");
    if (!b) return;
    const li = b.closest(".comment"), id = b.dataset.id;
    if (b.dataset.act === "delete") {
      if (!b.dataset.armed) { b.dataset.armed = "1"; b.textContent = L("delete_confirm"); b.addEventListener("blur", () => { delete b.dataset.armed; b.textContent = L("delete"); }, { once: true }); return; }
      const r = await send(new URLSearchParams({ action: "delete", id }));
      say2(r);
      if (r.done) settle(li);
      return;
    }
    // Edit: the text turns into a small form in place.
    const box = li.querySelector(".comment-body"), f = el("form", "comment-edit"), t = el("textarea", "field");
    t.value = li.dataset.body || "";
    t.rows = 5;
    t.setAttribute("aria-label", L("body"));
    t.maxLength = body.maxLength;
    const save = el("button", "btn", L("save")), cancel = el("button", "link", L("cancel"));
    save.type = "submit";
    cancel.type = "button";
    f.append(t, el("p", "form-foot")); f.lastChild.append(save, " ", cancel);
    box.hidden = true;
    box.after(f);
    t.focus();
    const done = () => { f.remove(); box.hidden = false; b.focus(); };
    cancel.addEventListener("click", done);
    f.addEventListener("keydown", (k) => { if (k.key === "Escape") done(); });
    f.addEventListener("submit", async (s) => {
      s.preventDefault();
      save.disabled = true;
      const r = await send(new URLSearchParams({ action: "edit", id, body: t.value }));
      save.disabled = false;
      say2(r);
      if (!r.done) { if (r.code === "comments.closed") done(); return; }
      done();
      await mine();
    });
  });

  // Forget this browser: the cookie goes, so its waiting comments and tools go from view.
  const forget = section.querySelector(".forget");
  if (forget) forget.addEventListener("submit", async (e) => {
    e.preventDefault();
    const r = await send(new URLSearchParams({ action: "forget" }));
    say2(r);
    if (!r.done) return;
    section.querySelectorAll(".own").forEach((n) => n.remove());
    section.querySelectorAll(".comment.is-mine").forEach((n) => n.remove());
  });

  mine();
})();
