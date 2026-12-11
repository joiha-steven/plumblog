/**
 * Settings > Webhooks: the owner's list of addresses that hear about posts (create, switch on/off,
 * delete, new secret). Over `/api/v1/webhooks` (issues #180, #210). Its own chunk, loaded by
 * settings.ts. The signing secret comes back once, in the create or rotate answer; it lives in this
 * module's DOM until the owner is done with it or leaves, and nowhere else.
 */

import type { Api, ApiError } from "../api/client";
import type { Webhook, WebhookCreated, WebhookDelivery, WebhookEvent, WebhookItem, WebhookList } from "../api/model.gen";
import { h } from "../dom";
import { helpPair, labelRow } from "../help";
import { getOnce } from "../early";
import { t } from "../i18n";
import { icon } from "../icons";
import { closePop, empty, failed, limitText, loadingRows, openPop, toast } from "../ui";
import { EVENTS, type Fault, classify, cleanUrl, fieldOf, hostOf, lastKind, newestFirst, pickEvents, refusedPort, withoutPort } from "./logic";

export interface WebhooksOptions {
  /** Read at each use: a page that goes offline keeps its list but cannot change anything. */
  offline: () => boolean;
  /** The page header: "Add webhook" sits there, where every screen keeps its main create action. */
  head: HTMLElement;
}

const dateOf = (ms: number): string => new Intl.DateTimeFormat(document.documentElement.lang, { dateStyle: "medium" }).format(ms);

const whenOf = (ms: number): string => new Intl.DateTimeFormat(document.documentElement.lang, { dateStyle: "medium", timeStyle: "short" }).format(ms);

/** The stored code of a delivery may be one this admin does not know yet: show it as it is. */
const eventLabel = (code: string): string => ((EVENTS as readonly string[]).includes(code) ? eventName(code as WebhookEvent) : code);

/** Why a delivery failed, in words; a code this admin has no words for is shown as it is. */
function reason(code: string): string {
  switch (code) {
    case "redirect":
      return t("admin.webhooks.fail_redirect");
    case "status":
      return t("admin.webhooks.fail_status");
    case "timeout":
      return t("admin.webhooks.fail_timeout");
    case "network":
      return t("admin.webhooks.fail_network");
    case "url_blocked":
      return t("admin.webhooks.fail_url_blocked");
    case "key_invalid":
      return t("admin.webhooks.fail_key_invalid");
    case "secret_unreadable":
      return t("admin.webhooks.fail_secret_unreadable");
    case "disabled":
      return t("admin.webhooks.fail_disabled");
    case "abandoned":
      return t("admin.webhooks.fail_abandoned");
    case "crypto":
      return t("admin.webhooks.fail_crypto");
    default:
      return code;
  }
}

/** The last delivery as one plain sentence; only locale text, codes and numbers go in, never a payload. */
function lastText(d: WebhookDelivery | null): string {
  const kind = lastKind(d);
  if (d === null || kind === "none") return t("admin.webhooks.last_none");
  const args = { event: eventLabel(d.event), when: whenOf(d.created_at), status: String(d.status ?? ""), attempts: String(d.attempts) };
  const why = [d.error === null ? "" : reason(d.error), d.status === null ? "" : t("admin.webhooks.http", { status: args.status })].filter(Boolean).join(", ");
  switch (kind) {
    case "waiting":
      return t("admin.webhooks.last_waiting", args);
    case "sending":
      return t("admin.webhooks.last_sending", args);
    case "delivered":
      return t("admin.webhooks.last_delivered", args);
    case "delivered_status":
      return t("admin.webhooks.last_delivered_status", args);
    case "retrying":
      return t("admin.webhooks.last_retrying", { ...args, reason: why });
    case "failed":
      return t("admin.webhooks.last_failed", { ...args, reason: why });
  }
}

function eventName(e: WebhookEvent): string {
  switch (e) {
    case "post.published":
      return t("admin.webhooks.event_published");
    case "post.updated":
      return t("admin.webhooks.event_updated");
    case "post.deleted":
      return t("admin.webhooks.event_deleted");
    case "comment.pending":
      return t("admin.webhooks.event_comment_pending");
    case "comment.approved":
      return t("admin.webhooks.event_comment_approved");
    case "comment.replied":
      return t("admin.webhooks.event_comment_replied");
  }
}

/** The one plain message for a failure. */
function say(f: Fault, e: ApiError): string {
  switch (f) {
    case "url":
      return t("admin.webhooks.err_url");
    case "events":
      return t("admin.webhooks.err_events");
    case "key":
      return t("admin.webhooks.err_key");
    case "limit":
      return t("admin.webhooks.err_limit");
    case "network":
      return t("admin.webhooks.err_network");
    case "forbidden":
      return t("admin.webhooks.err_forbidden");
    case "gone":
      return t("admin.webhooks.gone_toast");
    case "input":
      return t("admin.webhooks.err_input");
    case "other":
      return limitText(e) ?? t("admin.webhooks.err_other", { code: e.code });
  }
}

/** Failures are never silent: the screen says it plainly, the console keeps the code for whoever debugs it. */
function logFailure(what: string, e: ApiError): void {
  console.error(`admin webhooks: ${what} failed: ${e.code} (${e.status})`);
}

export function mountWebhooks(box: HTMLElement, api: Api, o: WebhooksOptions): void {
  let items: WebhookItem[] = [];
  let busy = false;

  const note = h("p", { class: "hint", hidden: true }, t("admin.webhooks.offline"));
  const alert = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
  const secretBox = h("div", { class: "wh-secret" });
  const list = h("div", {});
  const addBox = h("div", { class: "wh-add" });
  // The label folds away on phones like "New post"'s, so the name is on the button too.
  const addBtn = h("button", { class: "btn primary", type: "button", "aria-expanded": "false", "aria-label": t("admin.webhooks.add"), onclick: () => openAdd() }, icon("plus"), h("span", {}, t("admin.webhooks.add")));
  /** Shown once the list has loaded: a failed list offers Try again, not a form. */
  let listed = false;

  /** Everything that writes follows `busy` and the network; one place, so a new control cannot forget. */
  function sync(): void {
    const off = o.offline();
    note.hidden = !off;
    for (const b of section.querySelectorAll<HTMLButtonElement | HTMLInputElement>(".wh-add button[type=submit], .item .sw, .item [data-act]")) b.disabled = off || busy;
    addBtn.disabled = off || busy;
    addBtn.hidden = !listed;
  }

  async function load(): Promise<void> {
    list.replaceChildren(loadingRows(2));
    listed = false;
    sync();
    const r = await getOnce<WebhookList>(api, "/api/v1/webhooks");
    if (!r.ok) {
      logFailure("loading the list", r.error);
      list.replaceChildren(failed(r.error, () => void load()));
      return;
    }
    items = newestFirst(r.value.webhooks);
    listed = true;
    draw();
  }

  function draw(): void {
    list.replaceChildren(
      items.length ? h("div", { class: "wh-list" }, ...items.map(row)) : empty({ icon: "link", title: t("admin.webhooks.empty"), hint: t("admin.webhooks.empty_hint") }),
    );
    sync();
  }

  /** A change that found the webhook gone: the row goes, the owner is told, the list is read again. */
  function gone(id: number): void {
    items = items.filter((x) => x.id !== id);
    draw();
    toast(t("admin.webhooks.gone_toast"));
    void load();
  }

  function row(w: WebhookItem): HTMLElement {
    const urlId = `wh-url-${w.id}`;
    const port = refusedPort(w.url);
    const sw = h("input", { class: "sw", type: "checkbox", role: "switch", checked: w.enabled, "aria-label": t("admin.webhooks.enabled_label", { url: w.url }) });
    sw.checked = w.enabled;
    sw.addEventListener("change", () => void toggle(w, sw));
    const del = h("button", { class: "btn danger", type: "button", "data-act": "delete", "aria-describedby": urlId }, t("admin.webhooks.delete"));
    del.addEventListener("click", () => confirmDelete(w, del));
    const rot = h("button", { class: "btn", type: "button", "data-act": "rotate", "aria-describedby": urlId }, t("admin.webhooks.rotate"));
    rot.addEventListener("click", () => confirmRotate(w, rot));
    const fix = port !== null && w.enabled ? h("button", { class: "btn", type: "button", "data-act": "fix-port", "aria-describedby": urlId }, t("admin.webhooks.port_fix")) : null;
    const fixBox = h("span", { class: "wh-fix" }, fix);
    fix?.addEventListener("click", () => confirmFixPort(w, fix));
    return h(
      "div",
      { class: "item", "data-id": String(w.id) },
      h(
        "div",
        { class: "pk-main" },
        h("span", { class: "pk-name wh-url", id: urlId, title: w.url }, w.url),
        // One muted line of facts that wraps as text: a no-break space each side of the dot, so a dot never starts or ends a line.
        h(
          "span",
          { class: "pk-meta" },
          h("span", {}, [w.events.map(eventName).join(", "), w.enabled ? t("admin.webhooks.state_on") : t("admin.webhooks.state_off"), t("admin.webhooks.created", { date: dateOf(w.created_at) })].join("\u00a0\u00b7\u00a0")),
        ),
        // The last delivery is its own line, in its state's colour.
        h("span", { class: "pk-meta wh-last", "data-state": w.last_delivery?.state ?? "none" }, lastText(w.last_delivery)),
        // A port the server no longer sends to: why nothing arrives and the fix, in words.
        port === null ? null : h("span", { class: "pk-meta wh-port", "data-state": "failed" }, w.enabled ? t("admin.webhooks.port_refused", { port }) : t("admin.webhooks.port_refused_off", { port })),
        // The one action that fixes it sits under the sentence that explains it.
        fix === null ? null : fixBox,
      ),
      h("div", { class: "wh-act" }, h("label", { class: "sw-hit" }, sw), rot, del),
    );
  }

  async function toggle(w: WebhookItem, sw: HTMLInputElement): Promise<void> {
    if (busy || o.offline()) {
      sw.checked = w.enabled;
      return;
    }
    const want = sw.checked;
    busy = true;
    alert.textContent = "";
    sync();
    const r = await api.call<Webhook>("PATCH", `/api/v1/webhooks/${w.id}`, { enabled: want });
    busy = false;
    if (!r.ok) {
      sw.checked = w.enabled;
      sync();
      logFailure(`switching webhook ${w.id}`, r.error);
      if (classify(r.error) === "gone") return gone(w.id);
      alert.textContent = say(classify(r.error), r.error);
      alert.focus();
      return;
    }
    // The switch answer is the bare webhook; its last delivery has not changed.
    const now: WebhookItem = { ...r.value, last_delivery: w.last_delivery };
    items = items.map((x) => (x.id === w.id ? now : x));
    toast(want ? t("admin.webhooks.on_toast") : t("admin.webhooks.off_toast"));
    const fresh = row(now);
    list.querySelector(`.item[data-id="${w.id}"]`)?.replaceWith(fresh);
    sync();
    fresh.querySelector<HTMLElement>(".sw")?.focus();
  }

  function confirmDelete(w: WebhookItem, anchor: HTMLElement): void {
    const msg = h("div", { class: "auth-alert", role: "alert" });
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    const go = h("button", { class: "btn danger", type: "button" }, t("admin.webhooks.delete_submit"));
    go.addEventListener("click", () => {
      if (busy || o.offline()) return;
      busy = true;
      msg.textContent = "";
      cancel.disabled = true;
      go.disabled = true;
      go.textContent = t("admin.webhooks.delete_busy");
      void api.call("DELETE", `/api/v1/webhooks/${w.id}`).then((r) => {
        busy = false;
        cancel.disabled = false;
        go.disabled = false;
        go.textContent = t("admin.webhooks.delete_submit");
        if (!r.ok) {
          logFailure(`deleting webhook ${w.id}`, r.error);
          const f = classify(r.error);
          if (f === "gone") {
            closePop(false);
            return gone(w.id);
          }
          msg.textContent = say(f, r.error);
          return;
        }
        closePop(false);
        items = items.filter((x) => x.id !== w.id);
        draw();
        toast(t("admin.webhooks.delete_toast"));
        addBtn.focus();
      });
    });
    openPop(
      anchor,
      h("div", { class: "confirm" }, h("div", { class: "confirm-q" }, h("strong", {}, t("admin.webhooks.delete_title")), h("p", { class: "hint" }, t("admin.webhooks.delete_hint", { url: w.url }))), msg, h("div", { class: "btn-row end" }, cancel, go)),
      t("admin.webhooks.delete"),
    );
  }

  /** No overlap (docs/ARCHITECTURE.md): the old secret stops at once, so the owner confirms first. */
  function confirmRotate(w: WebhookItem, anchor: HTMLElement): void {
    const msg = h("div", { class: "auth-alert", role: "alert" });
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    const go = h("button", { class: "btn danger", type: "button" }, t("admin.webhooks.rotate_submit"));
    go.addEventListener("click", () => {
      if (busy || o.offline()) return;
      busy = true;
      msg.textContent = "";
      cancel.disabled = true;
      go.disabled = true;
      go.textContent = t("admin.webhooks.rotate_busy");
      void api.call<WebhookCreated>("POST", `/api/v1/webhooks/${w.id}/secret`).then((r) => {
        busy = false;
        cancel.disabled = false;
        go.disabled = false;
        go.textContent = t("admin.webhooks.rotate_submit");
        if (!r.ok) {
          logFailure(`rotating the secret of webhook ${w.id}`, r.error);
          const f = classify(r.error);
          if (f === "gone") {
            closePop(false);
            return gone(w.id);
          }
          msg.textContent = say(f, r.error);
          return;
        }
        closePop(false);
        // The answer is the webhook as written; its last delivery has not changed.
        const { secret, ...hook } = r.value;
        items = items.map((x) => (x.id === w.id ? { ...hook, last_delivery: w.last_delivery } : x));
        draw();
        showSecret(hook.url, secret);
      });
    });
    openPop(
      anchor,
      h(
        "div",
        { class: "confirm" },
        h("div", { class: "confirm-q" }, h("strong", {}, t("admin.webhooks.rotate_title")), h("p", { class: "hint" }, t("admin.webhooks.rotate_hint", { url: w.url }))),
        msg,
        h("div", { class: "btn-row end" }, cancel, go),
      ),
      t("admin.webhooks.rotate"),
    );
  }

  /**
   * A webhook saved on a refused port: the API cannot change an address, so this makes the same one
   * without the port, then removes the old. Create first: if it fails nothing has changed; if the
   * removal fails the old row only sends nothing, so the new one stays and the owner is told.
   */
  function confirmFixPort(w: WebhookItem, button: HTMLElement): void {
    const address = withoutPort(w.url);
    if (address === null) return;
    const msg = h("div", { class: "auth-alert", role: "alert" });
    const cancel = h("button", { class: "btn", type: "button", onclick: () => closePop() }, t("admin.common.cancel"));
    const go = h("button", { class: "btn primary", type: "button" }, t("admin.webhooks.port_fix_submit"));
    go.addEventListener("click", () => {
      if (busy || o.offline()) return;
      busy = true;
      msg.textContent = "";
      cancel.disabled = true;
      go.disabled = true;
      go.textContent = t("admin.webhooks.port_fix_busy");
      void (async () => {
        const made = await api.call<WebhookCreated>("POST", "/api/v1/webhooks", { url: address, events: w.events });
        if (!made.ok) {
          busy = false;
          cancel.disabled = false;
          go.disabled = false;
          go.textContent = t("admin.webhooks.port_fix_submit");
          logFailure(`making webhook ${w.id} again without its port`, made.error);
          msg.textContent = `${say(classify(made.error), made.error)} ${t("admin.webhooks.port_fix_none")}`;
          return;
        }
        const { secret, ...hook } = made.value;
        items = newestFirst([{ ...hook, last_delivery: null }, ...items]);
        const removed = await api.call("DELETE", `/api/v1/webhooks/${w.id}`);
        busy = false;
        closePop(false);
        // A 404 means it is already gone, which is what was wanted.
        const left = !removed.ok && classify(removed.error) !== "gone";
        if (!removed.ok) logFailure(`removing webhook ${w.id} after its port was fixed`, removed.error);
        if (!left) items = items.filter((x) => x.id !== w.id);
        draw();
        alert.textContent = left ? t("admin.webhooks.port_fix_old_left") : "";
        toast(t("admin.webhooks.port_fix_toast"));
        showSecret(hook.url, secret);
      })();
    });
    openPop(
      button,
      h(
        "div",
        { class: "confirm" },
        h("div", { class: "confirm-q" }, h("strong", {}, t("admin.webhooks.port_fix_title")), h("p", { class: "hint" }, t("admin.webhooks.port_fix_hint", { url: address }))),
        msg,
        h("div", { class: "btn-row end" }, cancel, go),
      ),
      t("admin.webhooks.port_fix_title"),
    );
  }

  function showSecret(url: string, secret: string): void {
    const status = h("p", { class: "hint", role: "status" });
    const input = h("input", { class: "input mono", type: "text", readonly: true, "aria-labelledby": "wh-secret-h", value: secret });
    input.value = secret;
    const copy = h("button", { class: "btn", type: "button" }, t("admin.webhooks.copy"));
    copy.addEventListener("click", () => {
      void (async () => {
        try {
          await navigator.clipboard.writeText(secret);
          status.textContent = t("admin.webhooks.copied");
        } catch (e) {
          console.error("admin webhooks: the clipboard refused the secret", e);
          status.textContent = t("admin.webhooks.copy_failed");
          input.focus();
          input.select();
        }
      })();
    });
    const done = h("button", { class: "btn primary", type: "button", onclick: () => (secretBox.replaceChildren(), addBtn.focus()) }, t("admin.webhooks.done"));
    secretBox.replaceChildren(
      h(
        "div",
        { class: "acct-panel", role: "group", "aria-labelledby": "wh-secret-h" },
        h("strong", { id: "wh-secret-h" }, t("admin.webhooks.secret_title", { host: hostOf(url) })),
        h("p", { class: "hint" }, t("admin.webhooks.secret_once")),
        h("div", { class: "copyrow" }, input, copy),
        status,
        h("p", { class: "hint" }, t("admin.webhooks.secret_verify")),
        h("div", { class: "btn-row end" }, done),
      ),
    );
    input.focus();
    input.select();
  }

  function closeAdd(): void {
    addBox.replaceChildren();
    addBtn.setAttribute("aria-expanded", "false");
    addBtn.focus();
    sync();
  }

  function openAdd(): void {
    // Already open: the header button takes you back to it.
    if (addBox.firstElementChild) return addBox.querySelector<HTMLElement>("#wh-new-url")?.focus();
    secretBox.replaceChildren();
    alert.textContent = "";
    const urlErr = h("span", { class: "err", id: "wh-url-err", hidden: true });
    const url = h("input", { class: "input mono", type: "url", id: "wh-new-url", autocomplete: "off", inputmode: "url", placeholder: t("admin.webhooks.url_placeholder"), "aria-describedby": "wh-new-url-hint wh-new-url-help" });
    const evErr = h("span", { class: "err", id: "wh-ev-err", hidden: true });
    const chosen = new Set<WebhookEvent>();
    const boxes = EVENTS.map((e) => {
      const cb = h("input", { class: "cb", type: "checkbox", value: e });
      cb.addEventListener("change", () => {
        if (cb.checked) chosen.add(e);
        else chosen.delete(e);
        evErr.hidden = true;
      });
      return h("label", { class: "opt" }, cb, h("span", {}, eventName(e)));
    });
    const msg = h("div", { class: "auth-alert", role: "alert", tabindex: "-1" });
    const cancel = h("button", { class: "btn", type: "button", onclick: closeAdd }, t("admin.common.cancel"));
    const submit = h("button", { class: "btn primary", type: "submit" }, t("admin.webhooks.add_submit"));

    const setErr = (which: "url" | "events", text: string): void => {
      const el = which === "url" ? urlErr : evErr;
      el.textContent = text;
      el.hidden = false;
      if (which === "url") {
        url.setAttribute("aria-invalid", "true");
        url.setAttribute("aria-describedby", "wh-new-url-hint wh-new-url-help wh-url-err");
        url.focus();
      } else boxes[0]?.querySelector("input")?.focus();
    };

    async function go(): Promise<void> {
      if (busy || o.offline()) return;
      urlErr.hidden = true;
      evErr.hidden = true;
      msg.textContent = "";
      url.removeAttribute("aria-invalid");
      url.setAttribute("aria-describedby", "wh-new-url-hint wh-new-url-help");
      const address = cleanUrl(url.value);
      if (address === "") return setErr("url", t("admin.webhooks.err_url_empty"));
      const events = pickEvents(chosen);
      if (events.length === 0) return setErr("events", t("admin.webhooks.err_events"));
      busy = true;
      form.setAttribute("aria-busy", "true");
      submit.textContent = t("admin.webhooks.add_busy");
      sync();
      cancel.disabled = true;
      const r = await api.call<WebhookCreated>("POST", "/api/v1/webhooks", { url: address, events });
      busy = false;
      form.setAttribute("aria-busy", "false");
      submit.textContent = t("admin.webhooks.add_submit");
      cancel.disabled = false;
      sync();
      if (!r.ok) {
        logFailure("creating a webhook", r.error);
        const f = classify(r.error);
        const at = fieldOf(f);
        if (at) setErr(at, say(f, r.error));
        else {
          msg.textContent = say(f, r.error);
          msg.focus();
        }
        return;
      }
      const { secret, ...hook } = r.value;
      items = newestFirst([{ ...hook, last_delivery: null }, ...items]);
      addBox.replaceChildren();
      addBtn.setAttribute("aria-expanded", "false");
      draw();
      showSecret(hook.url, secret);
    }

    const urlHelp = helpPair("wh-new-url", t("admin.webhooks.url"), { text: t("admin.webhooks.help_url") });
    const evHelp = helpPair("wh-ev", t("admin.webhooks.events"), { text: t("admin.webhooks.help_events") });
    const form = h(
      "form",
      {
        class: "acct-panel",
        novalidate: true,
        onsubmit: (ev: Event) => {
          ev.preventDefault();
          void go();
        },
      },
      h("div", { class: "field" }, labelRow(h("label", { for: "wh-new-url" }, t("admin.webhooks.url")), urlHelp.btn), url, h("span", { class: "hint", id: "wh-new-url-hint" }, t("admin.webhooks.url_hint")), urlHelp.panel, urlErr),
      h("div", { class: "field", role: "group", "aria-labelledby": "wh-ev-l", "aria-describedby": "wh-ev-help" }, labelRow(h("div", { class: "label", id: "wh-ev-l" }, t("admin.webhooks.events")), evHelp.btn), ...boxes, evHelp.panel, evErr),
      msg,
      h("div", { class: "btn-row end" }, cancel, submit),
    );
    addBtn.setAttribute("aria-expanded", "true");
    addBox.replaceChildren(form);
    sync();
    url.focus();
  }

  o.head.append(addBtn);
  // The form opens under the heading, next to the button that asked, above the list it adds to.
  const section = h("section", { class: "sec cols", "aria-labelledby": "wh-h" }, h("h2", { id: "wh-h" }, t("admin.webhooks.title")), h("p", { class: "hint" }, t("admin.webhooks.intro")), note, alert, addBox, secretBox, list);
  box.replaceChildren(section);

  // The connection can drop or return while the page is open; stop listening once the section is gone.
  const onNetwork = (): void => {
    if (!section.isConnected) {
      removeEventListener("online", onNetwork);
      removeEventListener("offline", onNetwork);
      return;
    }
    sync();
  };
  addEventListener("online", onNetwork);
  addEventListener("offline", onNetwork);
  void load();
}
