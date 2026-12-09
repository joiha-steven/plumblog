/**
 * The Comments screen (a lazy chunk, like media and the system log): one tab per status, rows
 * with the reader's text and the actions that fit the tab, "Load more". Data: /api/v1/comments/*;
 * the pure parts are in logic.ts.
 */

import type { Api, ApiError } from "../api/client";
import type { CommentCounts } from "../api/model.gen";
import { h } from "../dom";
import { lang, t } from "../i18n";
import { closePop, empty, failed, limitText, loadingRows, openPop, toast } from "../ui";
import { lock } from "./load";
import { type Action, type QueueItem, type QueuePage, type Tab, TABS, actionsFor, mergePage, moveCount, queuePath, tabOf } from "./logic";
import { countLabel, refreshPending, setPending } from "./pending";

const when = (ms: number): string => new Intl.DateTimeFormat(lang(), { dateStyle: "medium", timeStyle: "short" }).format(ms);

const tabName = (tab: Tab): string =>
  // i18n: admin.comments.tab.pending admin.comments.tab.approved admin.comments.tab.spam admin.comments.tab.trashed
  t(`admin.comments.tab.${tab}`);

const actionName = (a: Action): string =>
  // i18n: admin.comments.act.approved admin.comments.act.spam admin.comments.act.trashed admin.comments.act.delete
  t(`admin.comments.act.${a}`);

const doneText = (a: Action): string =>
  // i18n: admin.comments.done.approved admin.comments.done.spam admin.comments.done.trashed admin.comments.done.delete
  t(`admin.comments.done.${a}`);

const postStatus = (s: string): string =>
  // i18n: admin.status.draft admin.status.scheduled admin.status.published admin.status.trashed
  t(`admin.status.${s}`);

export interface CommentsOptions {
  offline: () => boolean;
}

export function mountComments(box: HTMLElement, api: Api, o: CommentsOptions): void {
  let tab = tabOf(location.search);
  let rows: QueueItem[] = [];
  let cursor: string | null = null;
  let counts: CommentCounts | undefined;
  /** Bumped by every fresh load, so a late answer for an old tab is dropped. */
  let gen = 0;

  const rowsEl = h("div", { class: "rows" });
  const tail = h("div", { class: "more" });
  const body = h("div");
  const more = h("button", { class: "btn", type: "button", onclick: () => void load(true) }, t("admin.list.more"));
  const buttons = new Map<Tab, HTMLButtonElement>();
  // Long comments are clamped; the toggle appears only where text is really cut, and again if the width changes.
  const measure = new ResizeObserver(() => {
    for (const el of rowsEl.querySelectorAll<HTMLElement>(".cmt")) fit(el);
  });

  // ---- tabs -----------------------------------------------------------------------------
  const paintTabs = (): void => {
    for (const [k, b] of buttons) {
      b.setAttribute("aria-pressed", String(k === tab));
      const n = counts?.[k];
      b.replaceChildren(tabName(k), ...(n === undefined ? [] : [h("span", { class: k === "pending" ? "n" : "n n-opt" }, countLabel(n, counts?.cap ?? 0))]));
    }
  };
  const pick = (next: Tab): void => {
    if (next === tab) return;
    const url = new URL(location.href);
    if (next === "pending") url.searchParams.delete("status");
    else url.searchParams.set("status", next);
    const href = url.pathname + url.search;
    // A new history entry, so Back returns to the tab before (the router redraws on popstate).
    if (href !== location.pathname + location.search) history.pushState(null, "", href);
    tab = next;
    paintTabs();
    void load(false);
  };
  for (const k of TABS) buttons.set(k, h("button", { type: "button", "aria-pressed": "false", onclick: () => pick(k) }, tabName(k)));
  const filters = h("div", { class: "filters" }, h("div", { class: "seg snug", role: "group", "aria-label": t("admin.comments.filter") }, ...buttons.values()));
  paintTabs();
  box.replaceChildren(filters, body);

  const refreshCounts = async (): Promise<void> => {
    const r = await api.call<CommentCounts>("GET", "/api/v1/comments/counts");
    if (!r.ok) return;
    counts = r.value;
    setPending(counts.pending, counts.cap);
    paintTabs();
  };

  // ---- rows -----------------------------------------------------------------------------
  function fit(el: HTMLElement): void {
    const text = el.querySelector<HTMLElement>(".cmt-body");
    const toggle = el.querySelector<HTMLButtonElement>(".cmt-toggle");
    if (!text || !toggle) return;
    // Open text is never cut, so the toggle stays while it is open.
    toggle.hidden = !text.classList.contains("open") && text.scrollHeight <= text.clientHeight + 1;
  }

  function item(c: QueueItem): HTMLElement {
    const text = h("div", { class: "cmt-body", dir: "auto" });
    // The server sanitizes `body_html` (the reader site prints it as is); links still open away from the admin.
    text.innerHTML = c.body_html;
    for (const a of text.querySelectorAll("a")) a.setAttribute("target", "_blank"), a.setAttribute("rel", "noopener noreferrer nofollow ugc");
    const toggle = h(
      "button",
      {
        class: "cmt-toggle",
        type: "button",
        hidden: true,
        "aria-expanded": "false",
        onclick: () => {
          const open = text.classList.toggle("open");
          toggle.setAttribute("aria-expanded", String(open));
          toggle.textContent = open ? t("admin.comments.less") : t("admin.comments.more");
        },
      },
      t("admin.comments.more"),
    );
    const title = c.post_title || t("admin.posts.untitled");
    const post = h(
      "div",
      { class: "cmt-post" },
      h("span", { class: "cmt-on" }, t("admin.comments.on")),
      c.post_url !== null ? h("a", { href: c.post_url, target: "_blank", rel: "noopener" }, title) : h("span", { class: "cmt-title" }, title),
      c.post_url === null && c.post_status !== null ? h("span", { class: `st ${c.post_status}` }, postStatus(c.post_status)) : null,
    );
    const el = h(
      "div",
      { class: "cmt", "data-id": c.id },
      h(
        "div",
        { class: "cmt-main" },
        h("div", { class: "cmt-top" }, h("b", { class: "cmt-who", dir: "auto" }, c.author_name), h("span", { class: "row-date" }, when(c.created_at))),
        text,
        toggle,
        post,
      ),
      h("div", { class: "btn-row cmt-act" }, ...actionsFor(tab).map((a, i) => button(c, a, i === 0 && tab === "pending"))),
    );
    return el;
  }

  function button(c: QueueItem, a: Action, primary: boolean): HTMLButtonElement {
    const label = t("admin.comments.act_named", { action: actionName(a), name: c.author_name });
    const cls = a === "delete" ? "btn danger" : primary ? "btn primary" : "btn";
    const btn = h("button", { class: cls, type: "button", "data-act": a, "aria-label": label, disabled: o.offline() }, actionName(a));
    if (a !== "delete") {
      btn.onclick = () => void run(c, a, btn);
      return btn;
    }
    btn.setAttribute("aria-haspopup", "dialog");
    btn.setAttribute("aria-expanded", "false");
    btn.onclick = () => {
      const cancel = h("button", { type: "button", class: "btn", onclick: () => closePop() }, t("admin.common.cancel"));
      const yes = h("button", { type: "button", class: "btn danger", onclick: () => (closePop(false), void run(c, a, btn)) }, t("admin.comments.delete_yes"));
      openPop(btn, h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, t("admin.comments.delete_q")), h("p", { class: "hint" }, t("admin.comments.delete_hint"))), h("div", { class: "btn-row end" }, cancel, yes)), t("admin.comments.delete_q"));
    };
    return btn;
  }

  /** One request per row at a time; the row leaves the tab when the answer is yes, or when it is already gone. */
  async function run(c: QueueItem, a: Action, from: HTMLButtonElement): Promise<void> {
    // The tab the action started on: the reader may switch tabs while the request is out.
    const started = tab;
    const el = rowsEl.querySelector<HTMLElement>(`.cmt[data-id="${c.id}"]`);
    const all = [...(el?.querySelectorAll<HTMLButtonElement>(".cmt-act button") ?? [])];
    if (all.some((b) => b.getAttribute("aria-busy"))) return;
    for (const b of all) b.disabled = true;
    from.setAttribute("aria-busy", "true");
    const r = a === "delete" ? await api.call<undefined>("DELETE", `/api/v1/comments/${c.id}`) : await api.call<undefined>("PUT", `/api/v1/comments/${c.id}/status`, { status: a });
    from.removeAttribute("aria-busy");
    if (r.ok || r.error.code === "store.not_found") {
      const gone = !r.ok;
      leave(c);
      toast(gone ? t("admin.comments.already_gone") : doneText(a));
      if (gone) void refreshCounts();
      else if (counts) {
        counts = moveCount(counts, started, a === "delete" ? null : a);
        setPending(counts.pending, counts.cap);
        paintTabs();
        void refreshCounts();
      } else void refreshPending(api, true);
      return;
    }
    for (const b of all) b.disabled = o.offline();
    // The client sends the writer to sign in on a 401; nothing else to say then.
    if (r.error.code === "auth.unauthenticated") return;
    console.error(`admin comments: ${a} on comment ${c.id} failed: ${r.error.code} (${r.error.status})`);
    toast(r.error.code === "network" ? t("admin.state.network_title") : r.error.code === "auth.forbidden" ? t("admin.comments.err_forbidden") : (limitText(r.error) ?? t("admin.comments.err_action")), 6000);
  }

  /** A row that left the tab: focus moves to the next row's first button, or to the tabs when none is left. */
  function leave(c: QueueItem): void {
    const i = rows.findIndex((x) => x.id === c.id);
    if (i < 0) return;
    rows.splice(i, 1);
    rowsEl.children[i]?.remove();
    if (!rows.length) {
      if (cursor !== null) void load(false);
      else show(undefined);
      buttons.get(tab)?.focus();
      return;
    }
    (rowsEl.children[Math.min(i, rows.length - 1)]?.querySelector("button:not([hidden]):not(:disabled)") as HTMLElement | null)?.focus();
  }

  // ---- loading --------------------------------------------------------------------------
  /** `first`: the index of the first new row, which takes focus after "Load more". */
  function show(err: ApiError | undefined, first?: number): void {
    if (!rows.length) {
      body.replaceChildren(err ? failed(err, () => void load(false)) : emptyState());
      return;
    }
    if (!body.contains(rowsEl)) body.replaceChildren(rowsEl, tail);
    rowsEl.append(...rows.slice(rowsEl.childElementCount).map(item));
    for (const el of rowsEl.querySelectorAll<HTMLElement>(".cmt")) measure.observe(el);
    more.disabled = o.offline();
    more.removeAttribute("aria-busy");
    more.textContent = t("admin.list.more");
    tail.replaceChildren(...(err ? [failed(err, () => void load(true))] : cursor !== null ? [more] : []));
    if (first !== undefined && first < rows.length) rowsEl.children[first]?.querySelector<HTMLElement>("button:not([hidden]):not(:disabled)")?.focus();
    else if (err) tail.querySelector("button")?.focus();
  }

  function emptyState(): HTMLElement {
    return empty({
      icon: "comments",
      // i18n: admin.comments.empty.pending admin.comments.empty.approved admin.comments.empty.spam admin.comments.empty.trashed
      title: t(`admin.comments.empty.${tab}`),
      // i18n: admin.comments.empty_hint.pending admin.comments.empty_hint.approved admin.comments.empty_hint.spam admin.comments.empty_hint.trashed
      hint: t(`admin.comments.empty_hint.${tab}`),
    });
  }

  async function load(append: boolean): Promise<void> {
    const mine = append ? gen : ++gen;
    if (append) {
      more.disabled = true;
      more.setAttribute("aria-busy", "true");
      more.textContent = t("admin.list.loading_more");
      tail.replaceChildren(more);
    } else {
      measure.disconnect();
      rows = [];
      cursor = null;
      rowsEl.replaceChildren();
      body.replaceChildren(loadingRows());
    }
    const before = rows.length;
    const r = await api.call<QueuePage>("GET", queuePath(tab, cursor));
    if (mine !== gen) return;
    if (!r.ok) {
      if (r.error.code === "auth.forbidden") {
        // The server says no (the role lost the permission): the same lock as without it.
        box.replaceChildren(lock());
        return;
      }
      if (r.error.code !== "network") console.error(`admin comments: loading ${tab} failed: ${r.error.code} (${r.error.status})`);
      return show(r.error, append ? before : undefined);
    }
    rows = mergePage(rows, r.value);
    cursor = r.value.next_cursor;
    show(undefined, append ? before : undefined);
  }

  // The connection can drop or return while the screen is open: the keys follow; stop listening once it is gone.
  const onNetwork = (): void => {
    if (!box.isConnected) {
      removeEventListener("online", onNetwork);
      removeEventListener("offline", onNetwork);
      return;
    }
    const off = o.offline();
    for (const b of rowsEl.querySelectorAll<HTMLButtonElement>(".cmt-act button")) if (!b.getAttribute("aria-busy") && !b.closest(".cmt")?.querySelector(".cmt-act [aria-busy]")) b.disabled = off;
    more.disabled = off || more.getAttribute("aria-busy") === "true";
  };
  addEventListener("online", onNetwork);
  addEventListener("offline", onNetwork);
  void refreshCounts();
  void load(false);
}
